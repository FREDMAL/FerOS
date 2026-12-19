//! Driver de disco do Fer em Ring 3: ATA PIO (canal primario: mestre e escravo, LBA28), IRQ14-driven; C19: SSD NVMe e
//! eMMC/SD (controlador SDHCI), os discos internos do Surface Go, por sondagem (sem interrupcao).
//!
//! Dispositivos (`op >> 8`): 0 ATA mestre, 1 ATA escravo, 2 NVMe (primeiro namespace do primeiro controlador),
//! 3 eMMC ou cartao SD (o primeiro eMMC achado; senao o primeiro cartao SD). A logica dos controladores fica em
//! `blkcore` (testada no host com simuladores); aqui so o acesso ao hardware: `mmio_map`, `dma_alloc`, `pci_*`.
//!
//! C17: o pedido leva o dispositivo (`op >> 8`: 0 mestre, 1 escravo) e ganhou gravacao sem FLUSH (o Instalador grava
//! dezenas de MB e descarrega uma vez no fim), FLUSH avulso e INFO (setores + modelo do IDENTIFY).
//!
//! Este processo NAO tem acesso direto ao hardware: `CAP_IO` deixa o kernel executar `in`/`out` nas portas 0x1F0-0x1F7
//! e 0x3F6 (nada mais); C19: `CAP_PCI | CAP_DMA` liberam so os dispositivos da lista do kernel (os discos entram pela
//! CLASSE PCI: NVMe 01:08:02 e SD Host 08:05). O kernel o chama como servico persistente: entrega o resultado
//! anterior em `drv_wait`; durante uma operacao, `drv_irq_wait` suspende e retoma seu contexto na IRQ14.
//! O pedido recebido esta no buffer `REQ`
//! (`op u32 | lba u32 | setor[512]`, ver `kernel/src/storage.rs::wire`).
#![no_std]
#![no_main]

use blkcore::{nvme::Nvme, nvme::NvmeHw, sdhci::{CardKind, Sdhci, SdhciHw}, BlkError};
use fer_rt::{println, sys};

fer_rt::entry!(main);

// ------------------------------------------------------------------ C19: acesso ao hardware para o blkcore
/// Registradores mapeados por `mmio_map` (sem cache). Fora do limite: le 0xFFFFFFFF e ignora a escrita (nunca falha).
struct Regs { base: *mut u8, len: usize }
impl Regs {
    fn ok(&self, off: usize, w: usize) -> bool { off % w == 0 && off + w <= self.len }
    fn r<T: Copy>(&self, off: usize, ones: T) -> T {
        if !self.ok(off, core::mem::size_of::<T>()) { return ones; }
        // SEGURANCA: dentro da BAR mapeada, alinhado
        unsafe { core::ptr::read_volatile(self.base.add(off) as *const T) }
    }
    fn w<T: Copy>(&mut self, off: usize, v: T) {
        if !self.ok(off, core::mem::size_of::<T>()) { return; }
        unsafe { core::ptr::write_volatile(self.base.add(off) as *mut T, v) }
    }
}

struct NvmeIo { regs: Regs, mem: *mut u8, pa: u64 }
impl NvmeHw for NvmeIo {
    fn r32(&mut self, off: usize) -> u32 { self.regs.r(off, u32::MAX) }
    fn w32(&mut self, off: usize, v: u32) { self.regs.w(off, v) }
    fn mem_r32(&mut self, off: usize) -> u32 {
        if off % 4 != 0 || off + 4 > blkcore::nvme::DMA_BYTES { return 0; }
        unsafe { core::ptr::read_volatile(self.mem.add(off) as *const u32) }
    }
    fn mem_w32(&mut self, off: usize, v: u32) {
        if off % 4 != 0 || off + 4 > blkcore::nvme::DMA_BYTES { return; }
        unsafe { core::ptr::write_volatile(self.mem.add(off) as *mut u32, v) }
    }
    // SEGURANCA: `mem` aponta para DMA_BYTES contiguos e mapeados so neste processo (dma_alloc)
    fn mem(&mut self) -> &mut [u8] { unsafe { core::slice::from_raw_parts_mut(self.mem, blkcore::nvme::DMA_BYTES) } }
    fn mem_pa(&self) -> u64 { self.pa }
    fn now_ms(&mut self) -> u64 { sys::time_ms() }
    fn barrier(&mut self) { core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst); }
}

struct SdIo { regs: Regs }
impl SdhciHw for SdIo {
    fn r8(&mut self, off: usize) -> u8 { self.regs.r(off, 0xFF) }
    fn r16(&mut self, off: usize) -> u16 { self.regs.r(off, 0xFFFF) }
    fn r32(&mut self, off: usize) -> u32 { self.regs.r(off, u32::MAX) }
    fn w8(&mut self, off: usize, v: u8) { self.regs.w(off, v) }
    fn w16(&mut self, off: usize, v: u16) { self.regs.w(off, v) }
    fn w32(&mut self, off: usize, v: u32) { self.regs.w(off, v) }
    fn now_ms(&mut self) -> u64 { sys::time_ms() }
}

/// Os discos que nao sao ATA.
struct Flash { nvme: Option<(Nvme, NvmeIo)>, mmc: Option<(Sdhci, SdIo)> }

fn spin_ms(ms: u64) { let t0 = sys::time_ms(); while sys::time_ms().wrapping_sub(t0) < ms { core::hint::spin_loop(); } }

fn why(e: BlkError) -> &'static str {
    match e { BlkError::Timeout(w) | BlkError::Fatal(w) => w, BlkError::Device(_) => "erro do dispositivo", BlkError::Range => "fora do disco" }
}

/// Os dispositivos PCI presentes como `(bdf, classe 24 bits)`, na ordem do barramento.
fn pci_each(mut f: impl FnMut(u16, u32) -> bool) {
    for i in 0..256u32 {
        let v = sys::pci_enum(i);
        if v < 0 { return; }
        let bdf = (v as u64 >> 48) as u16;
        let class16 = (v as u64 >> 32) as u32 & 0xFFFF;
        // prog-if so dos que interessam (pci_cfg so responde para os liberados)
        let class = if class16 == 0x0108 || class16 == 0x0805 { (sys::pci_cfg(bdf, 0x08) as u32) >> 8 } else { class16 << 8 };
        if !f(bdf, class) { return; }
    }
}

/// Liga um controlador da lista: tira de D3, liga memoria + bus-master (INTx desligado pelo kernel), mapeia a BAR0.
fn pci_up(bdf: u16, len: usize) -> Option<Regs> {
    let _ = sys::pci_wake(bdf);
    spin_ms(10);
    let _ = sys::pci_aspm_off(bdf); // enlace sem L1 durante a E/S sondada (como o Wi-Fi)
    if sys::pci_busmaster(bdf, true) < 0 { return None; }
    let va = sys::mmio_map(bdf, 0);
    if va <= 0 { println!("[disk-svc] {:04x}: BAR0 nao mapeou ({})", bdf, va); return None; }
    Some(Regs { base: va as *mut u8, len })
}

fn probe_nvme() -> Option<(Nvme, NvmeIo)> {
    let mut found = None;
    pci_each(|bdf, class| { if class == 0x01_08_02 { found = Some(bdf); false } else { true } });
    let bdf = found?;
    let regs = pci_up(bdf, 0x2000)?;
    let (va, pa) = match sys::dma_alloc((blkcore::nvme::DMA_BYTES / 4096) as u32) { Ok(x) => x, Err(e) => { println!("[disk-svc] NVMe: sem memoria de DMA ({})", e); return None; } };
    let mut io = NvmeIo { regs, mem: va as *mut u8, pa };
    match Nvme::init(&mut io) {
        Ok(n) => {
            println!("[disk-svc] NVMe {:04x}: '{}' ns {} blocos de {} B, {} setores", bdf, text(&n.model), n.nsid, 1u32 << n.lba_shift, n.sectors());
            Some((n, io))
        }
        Err(e) => { println!("[disk-svc] NVMe {:04x}: {}", bdf, why(e)); let _ = sys::pci_busmaster(bdf, false); None }
    }
}

/// eMMC primeiro (o disco interno); um cartao SD so se nao houver eMMC.
fn probe_mmc() -> Option<(Sdhci, SdIo)> {
    let mut list = [0u16; 4];
    let mut n = 0;
    pci_each(|bdf, class| { if class >> 8 == 0x0805 && n < list.len() { list[n] = bdf; n += 1; } true });
    let mut sd: Option<(Sdhci, SdIo)> = None;
    for &bdf in &list[..n] {
        let Some(regs) = pci_up(bdf, 0x100) else { continue };
        let mut io = SdIo { regs };
        match Sdhci::init(&mut io) {
            Ok(c) => {
                println!("[disk-svc] SDHCI {:04x}: '{}' {} setores, {} bit(s), {} kHz, {} mV", bdf, text(&c.model), c.sectors, c.bus_width, c.clock_khz, c.millivolts);
                if c.kind == CardKind::Emmc { return Some((c, io)); }
                if sd.is_none() { sd = Some((c, io)); }
            }
            Err(e) => { println!("[disk-svc] SDHCI {:04x}: sem cartao ({})", bdf, why(e)); let _ = sys::pci_busmaster(bdf, false); }
        }
    }
    sd
}

fn text(b: &[u8]) -> &str { core::str::from_utf8(b).unwrap_or("?").trim_matches(|c: char| c == ' ' || c == '\0') }

const DEV_NVME: u8 = 2;
const DEV_MMC: u8 = 3;

/// Um pedido para o NVMe ou o eMMC/SD.
fn flash_op(f: &mut Flash, dev: u8, op: u32, lba: u32, data: &mut [u8; 512]) -> i64 {
    let r = match dev {
        DEV_NVME => {
            let Some((n, io)) = f.nvme.as_mut() else { return if op == OP_INFO { 0 } else { S_NOT_READY } };
            match op {
                OP_INFO => { model40(data, &n.model); return n.sectors() as i64; }
                OP_FLUSH => n.flush(io),
                _ if lba as u64 >= n.sectors() => return S_RANGE,
                OP_READ => n.read512(io, lba as u64, data),
                OP_WRITE | OP_WRITE_NOFLUSH => { let d = *data; n.write512(io, lba as u64, &d, op == OP_WRITE) }
                _ => return S_IO,
            }
        }
        _ => {
            let Some((c, io)) = f.mmc.as_mut() else { return if op == OP_INFO { 0 } else { S_NOT_READY } };
            match op {
                OP_INFO => { model40(data, &c.model); return c.sectors.min(u32::MAX as u64) as i64; }
                OP_FLUSH => Ok(()), // gravacao PIO de um bloco: o cartao ja confirmou (sem cache ligado)
                _ if lba as u64 >= c.sectors => return S_RANGE,
                OP_READ => c.read512(io, lba as u64, data),
                OP_WRITE | OP_WRITE_NOFLUSH => { let d = *data; c.write512(io, lba as u64, &d) }
                _ => return S_IO,
            }
        }
    };
    match r { Ok(()) => S_OK, Err(e) => e.wire_status() as i64 }
}

fn model40(out: &mut [u8; 512], m: &[u8; 40]) { out[..40].copy_from_slice(m); }

const DATA: u16 = 0x1F0;
const ERROR: u16 = 0x1F1;
const SECTOR_COUNT: u16 = 0x1F2;
const LBA0: u16 = 0x1F3;
const LBA1: u16 = 0x1F4;
const LBA2: u16 = 0x1F5;
const DRIVE: u16 = 0x1F6;
const STATUS: u16 = 0x1F7;
const CONTROL: u16 = 0x3F6;
const COMMAND: u16 = 0x1F7;
const BSY: u8 = 0x80;
const DRQ: u8 = 0x08;
const ERR: u8 = 0x01;
const DF: u8 = 0x20;
/// Espera maxima por um estado do disco: por TEMPO (o flush do QEMU pode demorar), nao por contagem de polls.
const POLL_TIMEOUT_MS: u64 = 3_000;
const POLL_MIN: u32 = 2_000;

const OP_READ: u32 = 1;
/// Grava e descarrega o cache do disco (o NextFS e write-through).
const OP_WRITE: u32 = 2;
/// Grava sem FLUSH (quem pede descarrega depois com OP_FLUSH).
const OP_WRITE_NOFLUSH: u32 = 3;
const OP_FLUSH: u32 = 4;
/// status = setores (> 0); `data[0..40]` = modelo (ASCII).
const OP_INFO: u32 = 5;
/// C21: só o kernel manda, e só no teste de auto-recuperação.
const OP_CRASH: u32 = 0xEE;
// Codigos de status devolvidos ao kernel (ver `storage::wire::status_to_result`).
const S_OK: i64 = 0;
const S_NOT_READY: i64 = 1;
const S_TIMEOUT: i64 = 2;
const S_FAULT: i64 = 3;
const S_RANGE: i64 = 4;
const S_IO: i64 = 5;

/// C22: setores por pedido (o kernel manda ate 16 de uma vez: `(op >> 16) & 0xFF`, 0 = 1).
/// C22.8: igual ao `MAX_BATCH` do kernel (128 setores = 64 KiB por pedido).
const MAX_BATCH: usize = 128;

/// Buffer do pedido, compartilhado so com o kernel (que o escreve/le por copia, com o driver parado).
#[repr(C, align(16))]
struct Req { op: u32, lba: u32, data: [u8; 512 * MAX_BATCH] }
static mut REQ: Req = Req { op: 0, lba: 0, data: [0; 512 * MAX_BATCH] };

/// O setor `k` do pedido.
fn sector(data: &mut [u8; 512 * MAX_BATCH], k: usize) -> &mut [u8; 512] {
    (&mut data[k * 512..(k + 1) * 512]).try_into().expect("setor dentro do buffer")
}

fn inb(port: u16) -> u8 { sys::io_in(port, 1) as u8 }
fn outb(port: u16, v: u8) { sys::io_out(port, 1, v as u32); }

/// Verdadeiro enquanto ainda vale continuar esperando (`n` tentativas ate agora, desde `t0`).
fn keep_polling(n: u32, t0: u64) -> bool { n < POLL_MIN || sys::time_ms().wrapping_sub(t0) < POLL_TIMEOUT_MS }

fn wait_not_busy() -> Result<(), i64> {
    let (t0, mut n) = (sys::time_ms(), 0u32);
    while keep_polling(n, t0) {
        n += 1;
        let s = inb(STATUS);
        if s == 0xFF || s == 0 { return Err(S_NOT_READY); }
        if s & BSY == 0 {
            if s & DF != 0 { return Err(S_FAULT); }
            if s & ERR != 0 { let _ = inb(ERROR); return Err(S_IO); }
            return Ok(());
        }
    }
    Err(S_TIMEOUT)
}

fn wait_drq() -> Result<(), i64> {
    let (t0, mut n) = (sys::time_ms(), 0u32);
    while keep_polling(n, t0) {
        n += 1;
        let s = inb(STATUS);
        if s == 0xFF || s == 0 { return Err(S_NOT_READY); }
        if s & BSY == 0 {
            if s & (DF | ERR) != 0 { let _ = inb(ERROR); return Err(S_IO); }
            if s & DRQ != 0 { return Ok(()); }
        }
    }
    Err(S_TIMEOUT)
}

/// Suspende o contexto Ring 3; o kernel so o retoma depois da IRQ14 correspondente.
fn wait_irq() -> Result<(), i64> {
    match sys::drv_irq_wait() { 1 => Ok(()), -110 => Err(S_TIMEOUT), _ => Err(S_IO) }
}

/// Valida o status depois da IRQ, quando o dispositivo deve ter liberado BSY e
/// apresentado DRQ (leitura/escrita) ou concluido o comando (flush).
fn check_irq_status(expect_drq: bool) -> Result<(), i64> {
    let s = inb(STATUS);
    if s == 0xFF || s == 0 { return Err(S_NOT_READY); }
    if s & BSY != 0 { return Err(S_TIMEOUT); }
    if s & DF != 0 { return Err(S_FAULT); }
    if s & ERR != 0 { let _ = inb(ERROR); return Err(S_IO); }
    if expect_drq && s & DRQ == 0 { return Err(S_IO); }
    Ok(())
}

fn delay_400ns() { for _ in 0..4 { let _ = inb(CONTROL); } }

/// IDENTIFY DEVICE do dispositivo `dev` (0 mestre, 1 escravo): setores LBA28 e o modelo (40 bytes ASCII).
fn identify(dev: u8) -> Result<(u32, [u8; 40]), i64> {
    outb(DRIVE, 0xA0 | (dev & 1) << 4);
    delay_400ns();
    let s = inb(STATUS);
    if s == 0 || s == 0xFF { return Err(S_NOT_READY); }
    outb(SECTOR_COUNT, 0);
    outb(LBA0, 0); outb(LBA1, 0); outb(LBA2, 0);
    outb(COMMAND, 0xEC);
    if inb(STATUS) == 0 { return Err(S_NOT_READY); }
    wait_not_busy()?;
    if inb(STATUS) & ERR != 0 { let _ = inb(ERROR); return Err(S_NOT_READY); }
    wait_drq()?;
    let mut raw = [0u8; 512];
    if sys::io_ins(DATA, &mut raw) != 0 { return Err(S_IO); }
    let word = |i: usize| u16::from_le_bytes([raw[2 * i], raw[2 * i + 1]]);
    if word(49) & (1 << 9) == 0 { return Err(S_NOT_READY); } // sem LBA
    let sectors = word(60) as u32 | ((word(61) as u32) << 16);
    if sectors == 0 { return Err(S_NOT_READY); }
    let mut model = [0u8; 40];
    for i in 0..20 { let w = word(27 + i); model[2 * i] = (w >> 8) as u8; model[2 * i + 1] = w as u8; }
    // C17: escravo ausente em alguns controladores (o PIIX do QEMU com firmware UEFI) responde com o IDENTIFY de um
    // "disco" de 1 setor sem modelo; um disco de verdade tem modelo e pelo menos 1 MiB.
    if word(0) & 0x8000 != 0 || sectors < 2048 || model.iter().all(|&c| c == b' ' || c == 0) { return Err(S_NOT_READY); }
    Ok((sectors.min(0x1000_0000), model))
}

fn select_lba(dev: u8, lba: u32) { select_lba_n(dev, lba, 1) }

/// C22: seleciona `n` setores (1..=255) a partir de `lba`: um comando ATA para o lote todo.
fn select_lba_n(dev: u8, lba: u32, n: u8) {
    outb(DRIVE, 0xE0 | (dev & 1) << 4 | ((lba >> 24) as u8 & 0x0F));
    delay_400ns();
    outb(SECTOR_COUNT, n);
    outb(LBA0, lba as u8);
    outb(LBA1, (lba >> 8) as u8);
    outb(LBA2, (lba >> 16) as u8);
}

fn read_sector(dev: u8, lba: u32, out: &mut [u8; 512]) -> Result<(), i64> {
    select_lba(dev, lba);
    wait_not_busy()?; // somente antes do comando; depois, a IRQ substitui o polling
    outb(COMMAND, 0x20);
    wait_irq()?;
    check_irq_status(true)?;
    if sys::io_ins(DATA, out) != 0 { return Err(S_IO); }
    Ok(())
}

/// C22: READ SECTORS de `n` setores num comando so (uma IRQ por setor, como manda o PIO data-in).
fn read_many(dev: u8, lba: u32, n: usize, data: &mut [u8; 512 * MAX_BATCH]) -> Result<(), i64> {
    select_lba_n(dev, lba, n as u8);
    wait_not_busy()?;
    outb(COMMAND, 0x20);
    for k in 0..n {
        wait_irq()?;
        check_irq_status(true)?;
        if sys::io_ins(DATA, sector(data, k)) != 0 { return Err(S_IO); }
    }
    Ok(())
}

/// C22: WRITE SECTORS de `n` setores num comando so (DRQ antes de cada setor, IRQ depois de cada um).
fn write_many(dev: u8, lba: u32, n: usize, data: &mut [u8; 512 * MAX_BATCH]) -> Result<(), i64> {
    select_lba_n(dev, lba, n as u8);
    wait_not_busy()?;
    outb(COMMAND, 0x30);
    delay_400ns();
    for k in 0..n {
        wait_drq()?;
        if sys::io_outs(DATA, sector(data, k)) != 0 { return Err(S_IO); }
        wait_irq()?;
        check_irq_status(false)?;
    }
    Ok(())
}

fn write_sector(dev: u8, lba: u32, data: &mut [u8; 512], flush: bool) -> Result<(), i64> {
    select_lba(dev, lba);
    wait_not_busy()?;
    outb(COMMAND, 0x30);
    // ATA PIO data-out: o dispositivo NAO gera INTRQ antes do primeiro bloco; ele so levanta DRQ
    // (ATA/ATAPI-6, protocolo PIO data-out). Esperar uma IRQ aqui deixava o driver parado ate o prazo
    // de 3 s e o kernel o encerrava (no QEMU, NextFS nunca formatava e a raiz caia para RamFs).
    // A IRQ vem depois de cada setor transferido (abaixo) e depois do FLUSH CACHE.
    delay_400ns();
    wait_drq()?;
    if sys::io_outs(DATA, data) != 0 { return Err(S_IO); }
    wait_irq()?;                 // conclusao da transferencia do setor
    check_irq_status(false)?;
    if flush { flush_cache(dev)?; } // o NextFS e write-through
    Ok(())
}

/// FLUSH CACHE do dispositivo `dev` (a IRQ vem quando o disco terminou de gravar o cache).
fn flush_cache(dev: u8) -> Result<(), i64> {
    outb(DRIVE, 0xE0 | (dev & 1) << 4);
    delay_400ns();
    wait_not_busy()?;
    outb(COMMAND, 0xE7);
    wait_irq()?;
    check_irq_status(false)
}

fn main() -> u8 {
    let req = core::ptr::addr_of_mut!(REQ);
    // IDENTIFY permanece no caminho legado de boot: mascara IRQ do dispositivo
    // enquanto a inicializacao ainda nao tem uma requisicao ATA ativa no kernel.
    outb(CONTROL, 0x02); // nIEN=1
    let master = identify(0);
    let slave = if master.is_ok() { identify(1) } else { Err(S_NOT_READY) };
    outb(DRIVE, 0xA0);   // volta ao mestre
    delay_400ns();
    outb(CONTROL, 0x00); // nIEN=0: IRQ14 habilitada para I/O normal
    if let Err(code) = master { println!("[disk-svc] sem disco ATA (codigo {})", code); }
    let devs: [Option<(u32, [u8; 40])>; 2] = [master.ok(), slave.ok()];
    if let Some((n, _)) = devs[1] { println!("[disk-svc] escravo ATA presente: {} setores", n); }
    // C19: os discos de memoria flash (Surface Go: NVMe nos de 128/256 GB, eMMC no de 64 GB)
    let mut flash = Flash { nvme: probe_nvme(), mmc: probe_mmc() };
    // C19: primeira entrega = mapa dos discos presentes (bit 0 ATA mestre, 1 escravo, 2 NVMe, 3 eMMC/SD), 1 << 8 marcando
    // o formato novo (o kernel antigo lia "setores do mestre"). Depois, um resultado por pedido.
    let map = devs[0].is_some() as i64 | (devs[1].is_some() as i64) << 1 | (flash.nvme.is_some() as i64) << 2 | (flash.mmc.is_some() as i64) << 3;
    if map == 0 { println!("[disk-svc] nenhum disco (ATA, NVMe ou eMMC/SD)"); sys::drv_wait(-S_NOT_READY, req as *mut u8); return 1; }
    let mut status = map | 1 << 8;
    loop {
        if sys::drv_wait(status, req as *mut u8) != 0 { return 2; } // o kernel recusou (nao somos o driver)
        // SEGURANCA: o kernel so escreve em REQ com este processo parado dentro de drv_wait.
        let (raw_op, lba) = unsafe { ((*req).op, (*req).lba) };
        let (op, dev) = (raw_op & 0xFF, ((raw_op >> 8) & 0xFF) as u8);
        // C21: teste de auto-recuperação do kernel (`fer.test.disk_crash=N`): cai de propósito (escrita em endereço nulo)
        if op == OP_CRASH { unsafe { core::ptr::write_volatile(core::ptr::null_mut::<u32>(), 0xDEAD); } }
        let count = match (raw_op >> 16) & 0xFF { 0 => 1, n => (n as usize).min(MAX_BATCH) };
        // SEGURANCA: o kernel so escreve em REQ com este processo parado dentro de drv_wait
        let data = unsafe { &mut (*req).data };
        // C22.8: NVMe: o lote inteiro num comando (e o flush de OP_WRITE uma vez só, no fim)
        if dev == DEV_NVME && (op == OP_READ || op == OP_WRITE || op == OP_WRITE_NOFLUSH) {
            status = match flash.nvme.as_mut() {
                None => S_NOT_READY,
                Some((n, _)) if lba as u64 + count as u64 > n.sectors() => S_RANGE,
                Some((n, io)) => {
                    let buf = &mut data[..count * 512];
                    let r = if op == OP_READ { n.read_run(io, lba as u64, buf) } else { n.write_run(io, lba as u64, buf, op == OP_WRITE) };
                    match r { Ok(()) => S_OK, Err(e) => e.wire_status() as i64 }
                }
            };
            continue;
        }
        // C22.8: eMMC/SD: o lote inteiro em comandos de vários blocos (CMD18/CMD25)
        if dev == DEV_MMC && (op == OP_READ || op == OP_WRITE || op == OP_WRITE_NOFLUSH) {
            status = match flash.mmc.as_mut() {
                None => S_NOT_READY,
                Some((c, _)) if lba as u64 + count as u64 > c.sectors => S_RANGE,
                Some((c, io)) => {
                    let buf = &mut data[..count * 512];
                    let r = if op == OP_READ { c.read_run(io, lba as u64, buf) } else { c.write_run(io, lba as u64, buf) };
                    match r { Ok(()) => S_OK, Err(e) => e.wire_status() as i64 }
                }
            };
            continue;
        }
        if dev == DEV_NVME || dev == DEV_MMC {
            status = S_OK;
            for k in 0..if op == OP_INFO || op == OP_FLUSH { 1 } else { count } {
                status = flash_op(&mut flash, dev, op, lba.wrapping_add(k as u32), sector(data, k));
                if op == OP_INFO || status != S_OK { break; }
            }
            continue;
        }
        // C17: INFO de um disco ausente responde 0 setores; S_NOT_READY (= 1) era lido pelo kernel como "1 setor"
        let Some((dev_sectors, dev_model)) = devs.get(dev as usize).copied().flatten() else { status = if op == OP_INFO { 0 } else { S_NOT_READY }; continue };
        status = match op {
            OP_INFO => { data[..40].copy_from_slice(&dev_model); dev_sectors as i64 }
            OP_FLUSH => match flush_cache(dev) { Ok(()) => S_OK, Err(c) => c },
            _ if lba as u64 + count as u64 > dev_sectors as u64 => S_RANGE,
            OP_READ if count == 1 => read_sector(dev, lba, sector(data, 0)).map_or_else(|c| c, |_| S_OK),
            OP_READ => read_many(dev, lba, count, data).map_or_else(|c| c, |_| S_OK),
            OP_WRITE | OP_WRITE_NOFLUSH => {
                // C22: o lote vai num comando so, sem FLUSH; OP_WRITE descarrega uma vez no fim
                let r = if count == 1 { write_sector(dev, lba, sector(data, 0), false) } else { write_many(dev, lba, count, data) };
                match r { Ok(()) if op == OP_WRITE => flush_cache(dev).map_or_else(|c| c, |_| S_OK), Ok(()) => S_OK, Err(c) => c }
            }
            _ => S_IO,
        };
    }
}
