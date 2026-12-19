//! Syscalls cruas (`syscall`, convencao do kernel: RAX = numero; RDI, RSI, RDX, R10, R8, R9).
use crate::abi::*;
use core::arch::asm;

#[inline(always)]
pub unsafe fn syscall6(nr: u64, a: [u64; 6]) -> i64 {
    let ret: i64;
    asm!("syscall", inlateout("rax") nr as i64 => ret,
        in("rdi") a[0], in("rsi") a[1], in("rdx") a[2], in("r10") a[3], in("r8") a[4], in("r9") a[5],
        lateout("rcx") _, lateout("r11") _, options(nostack));
    ret
}

pub fn exit(code: u8) -> ! {
    unsafe { syscall6(SYS_EXIT, [code as u64, 0, 0, 0, 0, 0]); }
    loop { unsafe { asm!("ud2", options(noreturn)); } }
}

/// Escreve no console do kernel (serial). Devolve bytes escritos ou `-errno`.
pub fn write(fd: u64, buf: &[u8]) -> i64 { unsafe { syscall6(SYS_WRITE, [fd, buf.as_ptr() as u64, buf.len() as u64, 0, 0, 0]) } }

pub fn time_ms() -> u64 { unsafe { syscall6(SYS_TIME_MS, [0; 6]) as u64 } }
/// Segundos Unix segundo o RTC (tratado como UTC), se disponivel.
pub fn wall_time() -> Option<u64> { let r = unsafe { syscall6(SYS_WALL_TIME, [0; 6]) }; if r >= 0 { Some(r as u64) } else { None } }
pub fn sleep_ms(ms: u64) { unsafe { syscall6(SYS_SLEEP_MS, [ms, 0, 0, 0, 0, 0]); } }

/// C3.134: nova thread neste processo comecando em `rip` com a pilha `rsp` (alinhada em 16) e `rdi = arg`. Devolve o tid
/// ou `-errno` (-11 = tabela do escalonador cheia). Prefira `fer_rt::thread::spawn`.
pub unsafe fn thread_spawn(rip: u64, rsp: u64, arg: u64) -> i64 { unsafe { syscall6(SYS_THREAD_SPAWN, [rip, rsp, arg, 0, 0, 0]) } }
/// C3.134: termina so a thread chamadora (na principal, termina o processo).
pub fn thread_exit(code: i64) -> ! {
    unsafe { syscall6(SYS_THREAD_EXIT, [code as u64, 0, 0, 0, 0, 0]); }
    loop { unsafe { asm!("ud2", options(noreturn)); } }
}
/// C3.134: codigo de saida da thread `tid`; `Err(-11)` se ainda roda, `Err(-3)` se nao existe (ou ja foi recolhida).
pub fn thread_join(tid: u32) -> Result<i64, i64> {
    let r = unsafe { syscall6(SYS_THREAD_JOIN, [tid as u64, 0, 0, 0, 0, 0]) };
    match r { -11 | -3 | -35 => Err(r), c => Ok(c) }
}

/// Entrada do mapa Multiboot2 capturada no boot (somente leitura; exige CAP_BOOTMAP).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootMmapEntry { pub base: u64, pub len: u64, pub kind: u32 }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootMmapAudit { pub tags: u32, pub entry_size: u32, pub version: u32, pub entries: u32, pub trailing_bytes: u32, pub unknown_entries: u32, pub unknown_bytes: u64 }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootEfiMmapAudit { pub tags: u32, pub boot_services_tags: u32, pub descriptor_size: u32, pub descriptor_version: u32, pub descriptors: u32, pub trailing_bytes: u32, pub malformed_tags: u32, pub intersecting: u32, pub first_intersection_type: u32, pub first_intersection_start: u64, pub first_intersection_end: u64, pub first_intersection_attributes: u64 }
pub fn boot_efi_mmap_audit(out: &mut BootEfiMmapAudit) -> i64 {
    let mut wire = [0u8; 64];
    let r = unsafe { syscall6(SYS_BOOT_EFI_MMAP_AUDIT, [wire.as_mut_ptr() as u64, 0, 0, 0, 0, 0]) };
    if r == 0 {
        let mut v = [0u32; 9];
        for i in 0..9 { v[i] = u32::from_le_bytes(wire[i*4..i*4+4].try_into().unwrap()); }
        out.tags=v[0]; out.boot_services_tags=v[1]; out.descriptor_size=v[2]; out.descriptor_version=v[3]; out.descriptors=v[4]; out.trailing_bytes=v[5]; out.malformed_tags=v[6]; out.intersecting=v[7]; out.first_intersection_type=v[8];
        out.first_intersection_start=u64::from_le_bytes(wire[40..48].try_into().unwrap());
        out.first_intersection_end=u64::from_le_bytes(wire[48..56].try_into().unwrap());
        out.first_intersection_attributes=u64::from_le_bytes(wire[56..64].try_into().unwrap());
    }
    r
}

pub fn boot_mmap_count() -> i64 { unsafe { syscall6(SYS_BOOT_MMAP_COUNT, [0; 6]) } }
pub fn boot_mmap_audit(out: &mut BootMmapAudit) -> i64 {
    let mut wire = [0u8; 32];
    let r = unsafe { syscall6(SYS_BOOT_MMAP_AUDIT, [wire.as_mut_ptr() as u64, 0, 0, 0, 0, 0]) };
    if r == 0 {
        out.tags = u32::from_le_bytes(wire[0..4].try_into().unwrap());
        out.entry_size = u32::from_le_bytes(wire[4..8].try_into().unwrap());
        out.version = u32::from_le_bytes(wire[8..12].try_into().unwrap());
        out.entries = u32::from_le_bytes(wire[12..16].try_into().unwrap());
        out.trailing_bytes = u32::from_le_bytes(wire[16..20].try_into().unwrap());
        out.unknown_entries = u32::from_le_bytes(wire[20..24].try_into().unwrap());
        out.unknown_bytes = u64::from_le_bytes(wire[24..32].try_into().unwrap());
    }
    r
}
pub fn boot_mmap_entry(index: u32, out: &mut BootMmapEntry) -> i64 {
    let mut wire = [0u8; 24];
    let r = unsafe { syscall6(SYS_BOOT_MMAP_ENTRY, [index as u64, wire.as_mut_ptr() as u64, 0, 0, 0, 0]) };
    if r == 0 {
        out.base = u64::from_le_bytes(wire[0..8].try_into().unwrap());
        out.len = u64::from_le_bytes(wire[8..16].try_into().unwrap());
        out.kind = u32::from_le_bytes(wire[16..20].try_into().unwrap());
    }
    r
}

pub fn fb_info() -> Result<FbDesc, i64> {
    let mut d = FbDesc::default();
    let r = unsafe { syscall6(SYS_FB_INFO, [&mut d as *mut FbDesc as u64, 0, 0, 0, 0, 0]) };
    if r == 0 { Ok(d) } else { Err(r) }
}

/// Le ate `out.len()` eventos (nao bloqueia). Devolve quantos foram preenchidos.
pub fn input_poll(out: &mut [Event]) -> usize {
    let mut raw = [[0u8; EVENT_SIZE]; 32];
    let max = out.len().min(raw.len());
    if max == 0 { return 0; }
    let n = unsafe { syscall6(SYS_INPUT_POLL, [raw.as_mut_ptr() as u64, max as u64, 0, 0, 0, 0]) };
    if n <= 0 { return 0; }
    let mut k = 0;
    for r in raw.iter().take(n as usize) {
        if let Some(e) = Event::from_wire(r) { out[k] = e; k += 1; }
    }
    k
}

/// `send(dest, kind, payload<=64)`.
/// C3.163: reserva uma superfície XRGB8888 compartilhada com a GUI-pai. O retorno é endereço virtual
/// válido nos dois processos; nenhum endereço físico é retornado. Exige CAP_APP_SURFACE, não CAP_DMA.
pub fn app_surface_alloc(width: u32, height: u32) -> Result<(*mut u32, usize), i64> {
    let r = unsafe { syscall6(SYS_APP_SURFACE_ALLOC, [width as u64, height as u64, 0, 0, 0, 0]) };
    if r < 0 { return Err(r); }
    let pixels = (width as usize).checked_mul(height as usize).ok_or(-22)?;
    if pixels == 0 || r == 0 { return Err(-22); }
    Ok((r as *mut u32, pixels))
}

/// Confere no kernel se o buffer pertence exatamente ao filho indicado e ao processo GUI atual.
/// C3.188: o pai deixa de ser dono da superficie em `va` (de um filho que acabou ou vai acabar): desmapeia daqui e o
/// kernel devolve a memoria quando o filho tambem tiver saido. Depois disto, nao leia mais esse endereco.
pub fn app_surface_release(va: u64) -> i64 { unsafe { syscall6(SYS_APP_SURFACE_RELEASE, [va, 0, 0, 0, 0, 0]) } }
/// Muda a posicao de leitura/escrita de um arquivo aberto (`whence`: 0 = do comeco, 1 = da posicao atual, 2 = do fim).
/// Devolve a posicao nova ou -errno. Com isto um arquivo grande do sistema e lido aos pedacos, sem passar inteiro pela RAM.
pub fn lseek(fd: u64, off: i64, whence: u64) -> i64 { unsafe { syscall6(SYS_LSEEK, [fd, off as u64, whence, 0, 0, 0]) } }
pub fn app_surface_validate(child_pid: u32, va: u64, bytes: usize) -> Result<(), i64> {
    let r = unsafe { syscall6(SYS_APP_SURFACE_VALIDATE, [child_pid as u64, va, bytes as u64, 0, 0, 0]) };
    if r == 0 { Ok(()) } else { Err(r) }
}

pub fn send(dest: u32, kind: u16, payload: &[u8]) -> i64 {
    unsafe { syscall6(SYS_SEND, [dest as u64, kind as u64, payload.as_ptr() as u64, payload.len() as u64, 0, 0]) }
}

/// `recv` sem bloquear (flag 1). Devolve o tamanho do payload e a mensagem de 72 bytes, ou `-errno` (-11 = vazia).
pub fn recv_nowait(msg: &mut [u8; 72]) -> i64 { unsafe { syscall6(SYS_RECV, [msg.as_mut_ptr() as u64, 1, 0, 0, 0, 0]) } }

/// Desliga (`POWER_OFF`) ou reinicia (`POWER_REBOOT`). Exige `CAP_POWER`; so volta em caso de erro (`-errno`).
pub fn power(op: u64) -> i64 { unsafe { syscall6(SYS_POWER, [op, 0, 0, 0, 0, 0]) } }
/// C3.125: como `power`, com o tipo de sono S5 avaliado pelo AML (`SLP_TYPa`, `SLP_TYPb`) para o kernel desligar pela ACPI.
pub fn power_s5(op: u64, s5: Option<(u8, u8)>) -> i64 {
    let hint = s5.map_or(0u64, |(a, b)| 0x8000 | (a as u64 & 7) | ((b as u64 & 7) << 4));
    unsafe { syscall6(SYS_POWER, [op, hint, 0, 0, 0, 0]) }
}

/// Le uma porta de E/S (so as do ATA primario; exige `CAP_IO`). Devolve o valor ou `-errno`.
pub fn io_in(port: u16, width: u8) -> i64 { unsafe { syscall6(SYS_IO_IN, [port as u64, width as u64, 0, 0, 0, 0]) } }
pub fn io_out(port: u16, width: u8, value: u32) -> i64 { unsafe { syscall6(SYS_IO_OUT, [port as u64, width as u64, value as u64, 0, 0, 0]) } }
/// `insw`: le `buf.len()/2` palavras (<= 256) da porta de dados 0x1F0 para `buf`.
pub fn io_ins(port: u16, buf: &mut [u8]) -> i64 { unsafe { syscall6(SYS_IO_INS, [port as u64, buf.as_mut_ptr() as u64, (buf.len() / 2) as u64, 0, 0, 0]) } }
/// `outsw`: escreve `buf.len()/2` palavras (<= 256) de `buf` na porta de dados 0x1F0.
pub fn io_outs(port: u16, buf: &[u8]) -> i64 { unsafe { syscall6(SYS_IO_OUTS, [port as u64, buf.as_ptr() as u64, (buf.len() / 2) as u64, 0, 0, 0]) } }
/// Entrega o resultado do pedido anterior (`status`) e dorme ate o kernel escrever o proximo em `req`.
pub fn drv_wait(status: i64, req: *mut u8) -> i64 { unsafe { syscall6(SYS_DRV_WAIT, [status as u64, req as u64, 0, 0, 0, 0]) } }
/// C3.148: suspende o disk-svc ate a IRQ14 da requisicao ATA atual; retorna 1 apos a IRQ ou -110 no timeout.
pub fn drv_irq_wait() -> i64 { unsafe { syscall6(SYS_DRV_IRQ_WAIT, [0; 6]) } }

/// Acha o `index`-esimo dispositivo PCI `vendor:device` (so os da lista do kernel; exige `CAP_PCI`). Devolve o bdf ou `-errno`.
pub fn pci_find(vendor: u16, device: u16, index: u32) -> i64 { unsafe { syscall6(SYS_PCI_FIND, [vendor as u64, device as u64, index as u64, 0, 0, 0]) } }
/// Le um dword da configuracao PCI (`off` < 256, multiplo de 4). Somente leitura.
pub fn pci_cfg(bdf: u16, off: u16) -> i64 { unsafe { syscall6(SYS_PCI_CFG, [bdf as u64, off as u64, 0, 0, 0, 0]) } }
/// Diagnostico: o `index`-esimo dispositivo PCI presente como `bdf<<48 | classe<<32 | device<<16 | vendor`, ou `-errno` ao fim da lista.
pub fn pci_enum(index: u32) -> i64 { unsafe { syscall6(SYS_PCI_ENUM, [index as u64, 0, 0, 0, 0, 0]) } }
/// Lê somente o registrador COMMAND (16 bits) de uma função PCI presente; não libera offsets genéricos nem escrita.
pub fn pci_command_audit(bdf: u16) -> i64 { unsafe { syscall6(SYS_PCI_COMMAND_AUDIT, [bdf as u64, 0, 0, 0, 0, 0]) } }
/// ACPI (so leitura, `CAP_PCI`): a `index`-esima tabela como `assinatura(32 bits, ASCII LE) | tamanho<<32`, ou `-errno` ao fim da lista.
pub fn acpi_list(index: u32) -> i64 { unsafe { syscall6(SYS_ACPI_LIST, [index as u64, 0, 0, 0, 0, 0]) } }
/// Copia bytes da tabela ACPI `index` a partir de `off` para `buf` (ate 4096). Devolve quantos ou `-errno`.
/// Le memoria fisica dentro de uma regiao ACPI mapeada (so leitura). < 0 se a faixa nao estiver inteira numa regiao ACPI.
/// Porta ACPI (EC / blocos PM1 e GPE da FADT). Negativo = o kernel recusou.
pub fn acpi_io(port: u16, width: u8, write: Option<u32>) -> i64 { unsafe { syscall6(SYS_ACPI_IO, [port as u64, width as u64 | (write.is_some() as u64) << 8, write.unwrap_or(0) as u64, 0, 0, 0]) } }
/// MMIO dos GPIO (32 bits). Negativo = recusado/nao mapeado.
/// Leitura de 1/2/4 bytes da janela EMEM do EC (`0xFE708000..0xFE709000`, so leitura).
pub fn acpi_mmio_read(addr: u64, width: u8) -> i64 { unsafe { syscall6(SYS_ACPI_MMIO, [addr, (width as u64) << 8, 0, 0, 0, 0]) } }
/// Le um registrador VT-d por seletor whitelist (0..7); o kernel valida DMAR e faz o MMIO RO em Ring 0.
pub fn vtd_register_read(selector: u64) -> Result<u64, i64> {
    let mut value = 0u64;
    let r = unsafe { syscall6(SYS_VTD_READ, [selector, &mut value as *mut u64 as u64, 0, 0, 0, 0]) };
    if r == 0 { Ok(value) } else { Err(r) }
}
/// Le registrador whitelist de uma unidade DRHD segment 0 por indice ACPI (0..15), sem escrita.
pub fn vtd_unit_register_read(unit: u64, selector: u64) -> Result<u64, i64> {
    let mut value = 0u64;
    let r = unsafe { syscall6(SYS_VTD_UNIT_READ, [unit, selector, &mut value as *mut u64 as u64, 0, 0, 0]) };
    if r == 0 { Ok(value) } else { Err(r) }
}
pub fn acpi_mmio(addr: u64, write: Option<u32>) -> i64 { unsafe { syscall6(SYS_ACPI_MMIO, [addr, write.is_some() as u64, write.unwrap_or(0) as u64, 0, 0, 0]) } }
pub fn acpi_mem(addr: u64, buf: &mut [u8]) -> i64 { unsafe { syscall6(SYS_ACPI_MEM, [addr, buf.as_mut_ptr() as u64, buf.len().min(4096) as u64, 0, 0, 0]) } }
pub fn acpi_read(index: u32, off: u32, buf: &mut [u8]) -> i64 { unsafe { syscall6(SYS_ACPI_READ, [index as u64, off as u64, buf.as_mut_ptr() as u64, buf.len().min(4096) as u64, 0, 0]) } }
/// Acorda um controlador I2C da lista (sai de D3, liga memoria). Devolve o estado de energia anterior (0..3, ou 0x100|e sem PM) ou `-errno`. Espere ~10 ms depois.
/// Desliga o ASPM (L0s/L1) do enlace PCIe de um dispositivo da lista com DMA; devolve o Link Control anterior ou -errno (CAP_PCI).
/// C22.9: HD Audio Intel: TCSEL 2:0 e "no snoop" zerados (som sem chiado). Devolve `tcsel | devc << 8` antigos.
pub fn pci_hda_snoop(bdf: u16) -> i64 { unsafe { syscall6(SYS_PCI_HDA_SNOOP, [bdf as u64, 0, 0, 0, 0, 0]) } }
pub fn pci_aspm_off(bdf: u16) -> i64 { unsafe { syscall6(SYS_PCI_ASPM_OFF, [bdf as u64, 0, 0, 0, 0, 0]) } }
// ---- C17: discos inteiros, boot e modulos (Instalador; exigem CAP_BLOCK, menos boot_info) ----
/// Setores do disco `dev` (0 ATA mestre, 1 ATA escravo, 2 NVMe, 3 eMMC/SD); `out` recebe o modelo (40 bytes) e as flags (bit 0: raiz montada aqui).
pub fn blk_info(dev: u32, out: &mut [u8; 41]) -> i64 { unsafe { syscall6(SYS_BLK_INFO, [dev as u64, out.as_mut_ptr() as u64, 41, 0, 0, 0]) } }
/// Le `buf.len() / 512` setores (ate 128) a partir de `lba`.
pub fn blk_read(dev: u32, lba: u64, buf: &mut [u8]) -> i64 { unsafe { syscall6(SYS_BLK_IO, [0, dev as u64, lba, buf.as_mut_ptr() as u64, (buf.len() / 512) as u64, 0]) } }
/// Grava `buf.len() / 512` setores (ate 128) a partir de `lba`, sem FLUSH CACHE (use `blk_flush` no fim).
pub fn blk_write(dev: u32, lba: u64, buf: &[u8]) -> i64 { unsafe { syscall6(SYS_BLK_IO, [1, dev as u64, lba, buf.as_ptr() as u64, (buf.len() / 512) as u64, 0]) } }
pub fn blk_flush(dev: u32) -> i64 { unsafe { syscall6(SYS_BLK_IO, [2, dev as u64, 0, 0, 0, 0]) } }
/// Texto `chave=valor` sobre o boot (live, slot, trial, root, cmdline); devolve os bytes escritos.
pub fn boot_info(buf: &mut [u8]) -> i64 { unsafe { syscall6(SYS_BOOT_INFO, [buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0, 0, 0]) } }
/// Tamanho do modulo `i` do GRUB (o nome vai em `name`); -ENOENT depois do ultimo.
pub fn module_info(i: u32, name: &mut [u8]) -> i64 { unsafe { syscall6(SYS_MODULE_INFO, [i as u64, name.as_mut_ptr() as u64, name.len() as u64, 0, 0, 0]) } }
/// Copia bytes do modulo `i` a partir de `off`.
/// C18: linhas de latencia do kernel de numero maior que `since` (`numero<TAB>texto\n`).
pub fn lat_read(buf: &mut [u8], since: u64) -> i64 { unsafe { syscall6(SYS_LAT_READ, [buf.as_mut_ptr() as u64, buf.len() as u64, since, 0, 0, 0]) } }
pub fn module_read(i: u32, off: u64, buf: &mut [u8]) -> i64 { unsafe { syscall6(SYS_MODULE_READ, [i as u64, off, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0]) } }
pub fn pci_wake(bdf: u16) -> i64 { unsafe { syscall6(SYS_PCI_WAKE, [bdf as u64, 0, 0, 0, 0, 0]) } }
/// Mapeia uma BAR de memoria do dispositivo (sem cache) e devolve o endereco virtual ou `-errno`.
pub fn mmio_map(bdf: u16, bar: u8) -> i64 { unsafe { syscall6(SYS_MMIO_MAP, [bdf as u64, bar as u64, 0, 0, 0, 0]) } }

/// Regiao MMIO mapeada por `mmio_map`: leituras e escritas volateis de 32 bits com limite.
pub struct MmioRegion { base: *mut u8, len: usize }
impl MmioRegion {
    /// # Safety
    /// `base..base+len` deve ser uma regiao devolvida por `mmio_map`.
    pub unsafe fn new(base: u64, len: usize) -> MmioRegion { MmioRegion { base: base as *mut u8, len } }
    pub fn read32(&self, off: usize) -> Option<u32> {
        if off % 4 != 0 || off.checked_add(4)? > self.len { return None; }
        Some(unsafe { core::ptr::read_volatile(self.base.add(off) as *const u32) })
    }
    /// Leitura volatil de 8 bits.
    pub fn read8(&self, off: usize) -> Option<u8> {
        if off.checked_add(1)? > self.len { return None; }
        Some(unsafe { core::ptr::read_volatile(self.base.add(off)) })
    }
    /// Leitura volatil de 16 bits (alinhada).
    pub fn read16(&self, off: usize) -> Option<u16> {
        if off % 2 != 0 || off.checked_add(2)? > self.len { return None; }
        Some(unsafe { core::ptr::read_volatile(self.base.add(off) as *const u16) })
    }
    pub fn write8(&mut self, off: usize, v: u8) -> bool {
        if off.checked_add(1).is_none_or(|e| e > self.len) { return false; }
        unsafe { core::ptr::write_volatile(self.base.add(off), v) };
        true
    }
    pub fn write16(&mut self, off: usize, v: u16) -> bool {
        if off % 2 != 0 || off.checked_add(2).is_none_or(|e| e > self.len) { return false; }
        unsafe { core::ptr::write_volatile(self.base.add(off) as *mut u16, v) };
        true
    }
    pub fn write32(&mut self, off: usize, v: u32) -> bool {
        if off % 4 != 0 || off.checked_add(4).is_none_or(|e| e > self.len) { return false; }
        unsafe { core::ptr::write_volatile(self.base.add(off) as *mut u32, v) };
        true
    }
}

/// Mascara de capabilities do proprio processo (syscall `caps`).
pub fn caps() -> u64 { unsafe { syscall6(SYS_CAPS, [0; 6]) as u64 } }
/// Numero do processo (pid) que chamou.
pub fn getpid() -> u64 { unsafe { syscall6(SYS_GETPID, [0; 6]) as u64 } }

/// Le ate `out.len()` entradas de diretorio (64 bytes cada, layout de `DirEntry`) a partir de `start`. Devolve quantas ou `-errno`. (CAP_FS)
pub fn readdir(path: &str, out: &mut [[u8; 64]], start: u64) -> i64 {
    let max = out.len().min(64) as u64;
    unsafe { syscall6(SYS_READDIR, [path.as_ptr() as u64, path.len() as u64, out.as_mut_ptr() as u64, start, max, 0]) }
}
/// `(tipo, tamanho)` de um caminho (tipo 2 = diretorio) ou `-errno`. (CAP_FS)
pub fn stat(path: &str) -> Result<(u32, u64), i64> {
    let mut b = [0u8; 16];
    let r = unsafe { syscall6(SYS_STAT, [path.as_ptr() as u64, path.len() as u64, b.as_mut_ptr() as u64, 0, 0, 0]) };
    if r < 0 { return Err(r); }
    Ok((u32::from_le_bytes([b[4], b[5], b[6], b[7]]), u64::from_le_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]])))
}

/// `recv` bloqueante. Devolve o tamanho do payload ou `-errno`.
pub fn recv(msg: &mut [u8; 72]) -> i64 { unsafe { syscall6(SYS_RECV, [msg.as_mut_ptr() as u64, 0, 0, 0, 0, 0]) } }

/// Aloca `pages` paginas fisicamente contiguas para DMA. Devolve `(vaddr, fisico)` (CAP_DMA).
pub fn dma_alloc(pages: u32) -> Result<(u64, u64), i64> {
    let mut phys = 0u64;
    let r = unsafe { syscall6(SYS_DMA_ALLOC, [pages as u64, &mut phys as *mut u64 as u64, 0, 0, 0, 0]) };
    if r < 0 { Err(r) } else { Ok((r as u64, phys)) }
}
/// C3.126: `pages` paginas FISICAMENTE contiguas, mapeadas aqui e no processo pai no MESMO endereco (CAP_DMA).
/// Devolve `(endereco virtual, endereco fisico)`. Vivem ate o ultimo dos dois terminar.
pub fn shm_alloc(pages: u32) -> Result<(u64, u64), i64> {
    let mut phys = 0u64;
    let r = unsafe { syscall6(SYS_SHM_ALLOC, [pages as u64, &mut phys as *mut u64 as u64, 0, 0, 0, 0]) };
    if r < 0 { Err(r) } else { Ok((r as u64, phys)) }
}
/// C3.130: liga a interrupcao (MSI) do dispositivo `bdf` (placa de video Intel) para este processo. 0 = ligada.
pub fn irq_attach(bdf: u16) -> i64 { unsafe { syscall6(SYS_IRQ_ATTACH, [bdf as u64, 0, 0, 0, 0, 0]) } }
/// C3.130: dorme ate a interrupcao do dispositivo (1) ou ate `ms` (0). Negativo = sem interrupcao ligada.
pub fn irq_wait(ms: u64) -> i64 { unsafe { syscall6(SYS_IRQ_WAIT, [ms, 0, 0, 0, 0, 0]) } }
/// Liga/desliga o bus-master de um dispositivo permitido (CAP_DMA).
pub fn pci_busmaster(bdf: u16, on: bool) -> i64 { unsafe { syscall6(SYS_PCI_BUSMASTER, [bdf as u64, on as u64, 0, 0, 0, 0]) } }

/// Arquivos (CAP_FS).
pub fn open(path: &str, flags: u32) -> i64 { unsafe { syscall6(SYS_OPEN, [path.as_ptr() as u64, path.len() as u64, flags as u64, 0, 0, 0]) } }
pub fn read(fd: u64, buf: &mut [u8]) -> i64 { unsafe { syscall6(SYS_READ, [fd, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0, 0]) } }
pub fn close(fd: u64) -> i64 { unsafe { syscall6(SYS_CLOSE, [fd, 0, 0, 0, 0, 0]) } }
pub fn mkdir(path: &str) -> i64 { unsafe { syscall6(SYS_MKDIR, [path.as_ptr() as u64, path.len() as u64, 0, 0, 0, 0]) } }
pub fn rmdir(path: &str) -> i64 { unsafe { syscall6(SYS_RMDIR, [path.as_ptr() as u64, path.len() as u64, 0, 0, 0, 0]) } }
pub fn unlink(path: &str) -> i64 { unsafe { syscall6(SYS_UNLINK, [path.as_ptr() as u64, path.len() as u64, 0, 0, 0, 0]) } }
/// Cria um processo filho (CAP_SPAWN). Devolve `(endpoint, pid)` ou `-errno`.
pub fn spawn(prog: u32, caps: u32, dest_mask: u32) -> Result<(u32, u32), i64> {
    let r = unsafe { syscall6(SYS_SPAWN, [prog as u64, caps as u64, dest_mask as u64, 0, 0, 0]) };
    if r < 0 { Err(r) } else { Ok(((r as u64 >> 32) as u32, r as u32)) }
}

/// C3.158: cria processo a partir de um pacote FERAPP1 ja lido do VFS pelo processo-pai.
pub fn spawn_image(bytes: &[u8], caps: u32, dest_mask: u32) -> Result<(u32, u32), i64> {
    let r = unsafe { syscall6(SYS_SPAWN_IMAGE, [bytes.as_ptr() as u64, bytes.len() as u64, caps as u64, dest_mask as u64, 0, 0]) };
    if r < 0 { Err(r) } else { Ok(((r as u64 >> 32) as u32, r as u32)) }
}

/// C21: o processo `pid` (criado por este, ou descendente) ainda está vivo? `false` = caiu ou saiu (pids não se repetem).
/// C22.9: retrato do processador (frequência, temperatura, tempo ocioso por núcleo) para o Monitor.
#[derive(Clone, Copy, Debug, Default)]
pub struct CpuStats { pub flags: u32, pub base_mhz: u32, pub max_mhz: u32, pub cur_mhz: u32, pub therm: u64, pub pkg_therm: u64, pub tsc: u64, pub cpus: u32, pub mode: u32, pub idle: [u64; 8], pub request: u64, pub smp: u32,
    /// C22.9: notas da APIC local (ver `smp_hw::LAPIC_NOTES`) e os bits 8..23 do IA32_APIC_BASE lido no boot.
    pub lapic_notes: u16, pub lapic_base: u16 }
/// C22.9: tempo de processador acumulado (µs) de cada processo vivo: `(pid, nome, µs)`.
pub fn proc_cpu() -> alloc::vec::Vec<(u32, alloc::string::String, u64)> {
    let mut buf = alloc::vec![0u8; 32 * 64];
    let n = unsafe { syscall6(SYS_PROC_CPU, [buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0, 0, 0]) };
    if n <= 0 { return alloc::vec::Vec::new(); }
    (0..n as usize).map(|i| {
        let e = &buf[i * 32..(i + 1) * 32];
        let pid = u32::from_le_bytes([e[0], e[1], e[2], e[3]]);
        let mut b = [0u8; 8]; b.copy_from_slice(&e[8..16]);
        let end = e[16..32].iter().position(|&c| c == 0).unwrap_or(16);
        (pid, alloc::string::String::from_utf8_lossy(&e[16..16 + end]).into_owned(), u64::from_le_bytes(b))
    }).collect()
}
/// Bits de `CpuStats::flags` (ver `kernel/src/runtime/cpufreq.rs`) e de IA32_THERM_STATUS.
pub const CPU_F_INTEL: u32 = 1;
pub const CPU_F_OFF: u32 = 1 << 8;
pub const THERM_NOW: u64 = 1;
pub const THERM_POWER_LIMIT_NOW: u64 = 1 << 10;
pub const THERM_READING_VALID: u64 = 1 << 31;
/// C22.9: a partida dos outros processadores, em palavras (`CpuStats::smp`; ver `smp_hw::SMP_STATUS`).
/// C22.9: o que aconteceu com a APIC local, em palavras (vazio = nada de especial).
pub fn lapic_text(notes: u16, base: u16) -> alloc::string::String {
    let mut v: alloc::vec::Vec<alloc::string::String> = alloc::vec::Vec::new();
    if notes & 1 != 0 { v.push("APIC desligada pelo firmware, religada".into()); }
    if notes & 2 != 0 { v.push("pagina da APIC refeita sem cache".into()); }
    if notes & 4 != 0 { v.push("CPUID ainda diz sem APIC".into()); }
    match (notes >> 8) & 0xFF {
        0 => {}
        1 => v.push("desligada pelo firmware e o processador nao deixou religar".into()),
        2 => v.push("endereco fora da janela".into()),
        3 => v.push("sem tabela para mapear".into()),
        4 => v.push("dentro de uma pagina de 1 GiB".into()),
        k => v.push(alloc::format!("falha {}", k)),
    }
    // bits 8..23 do IA32_APIC_BASE: 8 = processador de boot, 10 = x2APIC, 11 = ligada, 12..23 = parte do endereco
    let b = (base as u32) << 8;
    if !v.is_empty() || notes != 0 {
        v.push(alloc::format!("IA32_APIC_BASE ...{:05x}{}{}{}", b & 0xFF_F000 | 0, if b & (1 << 11) != 0 { " ligada" } else { " desligada" }, if b & (1 << 10) != 0 { " x2APIC" } else { "" }, if b & (1 << 8) != 0 { " BSP" } else { "" }));
    }
    v.join(", ")
}
pub fn smp_text(smp: u32, online: u32) -> alloc::string::String {
    let (code, madt, apic) = (smp & 0xFF, (smp >> 8) & 0xFF, smp >> 24);
    let why = match code {
        0 => "a partida nem foi tentada".into(),
        1 => return alloc::format!("{} de {} processadores ligados", online, madt.max(online)),
        2 => "desligado pela linha do kernel (fer.smp)".into(),
        3 => "sem informacao de boot".into(),
        4 => "sem tabela MADT no ACPI".into(),
        5 => alloc::format!("a MADT lista so {} processador", madt),
        6 => "sem pagina livre abaixo de 1 MiB para o trampolim".into(),
        7 => "sem APIC local".into(),
        8 => "o timer da APIC nao calibrou".into(),
        9 => "trampolim invalido".into(),
        10 => alloc::format!("o processador de APIC id {} nao respondeu ao SIPI", apic),
        11 => alloc::format!("o processador de APIC id {} nao terminou de iniciar", apic),
        _ => alloc::format!("motivo {}", code),
    };
    alloc::format!("{} de {} processadores ligados: {}", online, madt.max(online), why)
}
/// C25: a dica de energia (tela apagada, bateria, modo). Os serviços leem a cada volta para dormir mais com a tela
/// apagada; 0 se o kernel não tem a syscall.
pub fn power_hint() -> u32 { let r = unsafe { syscall6(SYS_POWER_HINT, [u64::MAX, 0, 0, 0, 0, 0]) }; if r < 0 { 0 } else { r as u32 } }
/// C25: a tela está apagada (atalho para os serviços).
pub fn screen_off() -> bool { fer_abi::energia::screen_off(power_hint()) }
/// C26: o ritmo de um laço de serviço pela dica (uma leitura só): `on` com a tela acesa, `off` apagada, `deep` no sono
/// profundo (tela bloqueada e apagada, nada tocando).
pub fn pace(on: u64, off: u64, deep: u64) -> u64 {
    let h = power_hint();
    if fer_abi::energia::deep_sleep(h) { deep } else if fer_abi::energia::screen_off(h) { off } else { on }
}
/// C26: sono profundo (tela bloqueada e apagada, nada tocando): os serviços dormem ~1 s por volta.
pub fn deep_sleep() -> bool { fer_abi::energia::deep_sleep(power_hint()) }
/// C25: troca a dica (só a interface, CAP_POWER). Devolve a anterior ou `-errno`.
pub fn set_power_hint(h: u32) -> i64 { unsafe { syscall6(SYS_POWER_HINT, [h as u64, 0, 0, 0, 0, 0]) } }

/// C25: energia para o Monitor (`SYS_ENERGY`): acordadas dos processadores e os contadores RAPL.
#[derive(Clone, Copy, Default, Debug)]
pub struct Energy { pub hint: u32, pub rapl: bool, pub ps2: bool, pub wakes: u64, pub tsc: u64, pub unit: u32, pub epp: u32, pub pkg: u64, pub cores: u64, pub gfx: u64, pub hint_changes: u32 }
pub fn energy() -> Option<Energy> {
    let mut w = [0u8; 64];
    if unsafe { syscall6(SYS_ENERGY, [w.as_mut_ptr() as u64, 0, 0, 0, 0, 0]) } != 0 { return None; }
    let u32_at = |o: usize| u32::from_le_bytes([w[o], w[o + 1], w[o + 2], w[o + 3]]);
    let u64_at = |o: usize| { let mut b = [0u8; 8]; b.copy_from_slice(&w[o..o + 8]); u64::from_le_bytes(b) };
    let f = u32_at(4);
    Some(Energy { hint: u32_at(0), rapl: f & 1 != 0, ps2: f & 2 != 0, wakes: u64_at(8), tsc: u64_at(16), unit: u32_at(24), epp: u32_at(28), pkg: u64_at(32), cores: u64_at(40), gfx: u64_at(48), hint_changes: u32_at(56) })
}
/// C25: potência média (mW) entre duas leituras: (pacote, núcleos, gráficos) e as acordadas por segundo. `tsc_khz`:
/// ciclos do TSC por ms. Os contadores do RAPL têm 32 bits e dão a volta (a diferença é feita módulo 2^32).
pub fn energy_rates(a: &Energy, b: &Energy, tsc_khz: u64) -> Option<(u32, u32, u32, f32)> {
    let dt_ms = b.tsc.wrapping_sub(a.tsc) as f64 / tsc_khz.max(1) as f64;
    if dt_ms < 50.0 { return None; }
    let wakes = b.wakes.wrapping_sub(a.wakes) as f64 * 1000.0 / dt_ms;
    if !b.rapl || b.unit == 0 { return Some((0, 0, 0, wakes as f32)); }
    // unidade de energia = 1/2^unit J; mW = (delta / 2^unit) J / (dt_ms / 1000) s * 1000
    let mw = |x: u64, y: u64| { let d = (y.wrapping_sub(x)) & 0xFFFF_FFFF; (d as f64 / (1u64 << b.unit.min(31)) as f64 * 1e6 / dt_ms) as u32 };
    Some((mw(a.pkg, b.pkg), mw(a.cores, b.cores), mw(a.gfx, b.gfx), wakes as f32))
}

/// C22.9: o repouso dos processadores (`SYS_CPU_IDLE`): MWAIT ou hlt, a dica e a residência do pacote.
#[derive(Clone, Copy, Default, Debug)]
pub struct CpuIdle { pub mwait: bool, pub hint: u32, pub flags: u32, pub leaf5: u32, pub tsc: u64, pub pkg: [u64; 7] }
pub const CIDLE_F_RES: u32 = 1 << 2;
pub const CIDLE_F_RES_LOW: u32 = 1 << 3;
pub const CIDLE_F_OFF: u32 = 1 << 4;
pub fn cpu_idle() -> Option<CpuIdle> {
    let mut w = [0u8; 80];
    if unsafe { syscall6(SYS_CPU_IDLE, [w.as_mut_ptr() as u64, 0, 0, 0, 0, 0]) } != 0 { return None; }
    let u32_at = |o: usize| u32::from_le_bytes([w[o], w[o + 1], w[o + 2], w[o + 3]]);
    let u64_at = |o: usize| { let mut b = [0u8; 8]; b.copy_from_slice(&w[o..o + 8]); u64::from_le_bytes(b) };
    let mut pkg = [0u64; 7];
    for (i, v) in pkg.iter_mut().enumerate() { *v = u64_at(24 + i * 8); }
    Some(CpuIdle { mwait: u32_at(0) != 0, hint: u32_at(4), flags: u32_at(8), leaf5: u32_at(12), tsc: u64_at(16), pkg })
}
/// C22.9: linha do Monitor sobre o repouso, comparando duas leituras.
pub fn cpu_idle_text(a: &CpuIdle, b: &CpuIdle) -> alloc::string::String {
    let mode = if b.mwait { alloc::format!("MWAIT C{}", match b.hint { 0x10 => 3, 0x20 => 6, 0x33 => 7, 0x40 => 8, 0x50 => 9, 0x60 => 10, _ => 1 }) }
        else if b.flags & CIDLE_F_OFF != 0 { "hlt (fer.cstate=1)".into() } else { "hlt".into() };
    if b.flags & CIDLE_F_RES == 0 { return alloc::format!("Repouso dos núcleos: {}", mode); }
    let dt = b.tsc.wrapping_sub(a.tsc).max(1) as f64;
    let pct = |i: usize| 100.0 * b.pkg[i].wrapping_sub(a.pkg[i]) as f64 / dt;
    let low = if b.flags & CIDLE_F_RES_LOW != 0 { pct(4) + pct(5) + pct(6) } else { 0.0 };
    alloc::format!("Repouso dos núcleos: {} · pacote em C2 {:.0}% · C3 {:.0}% · C6 {:.0}% · C7 {:.0}% · C8-C10 {:.0}%", mode, pct(0), pct(1), pct(2), pct(3), low)
}
pub fn cpu_stats() -> Option<CpuStats> {
    let mut w = [0u8; 128];
    if unsafe { syscall6(SYS_CPU_STATS, [w.as_mut_ptr() as u64, 0, 0, 0, 0, 0]) } != 0 { return None; }
    let u32_at = |o: usize| u32::from_le_bytes([w[o], w[o + 1], w[o + 2], w[o + 3]]);
    let u64_at = |o: usize| { let mut b = [0u8; 8]; b.copy_from_slice(&w[o..o + 8]); u64::from_le_bytes(b) };
    let mut idle = [0u64; 8];
    for (i, v) in idle.iter_mut().enumerate() { *v = u64_at(48 + i * 8); }
    Some(CpuStats { flags: u32_at(0), base_mhz: u32_at(4), max_mhz: u32_at(8), cur_mhz: u32_at(12), therm: u64_at(16), pkg_therm: u64_at(24), tsc: u64_at(32), cpus: u32_at(40), mode: u32_at(44), idle, request: u64_at(112), smp: u32_at(120),
        lapic_notes: u16::from_le_bytes([w[124], w[125]]), lapic_base: u16::from_le_bytes([w[126], w[127]]) })
}
pub fn proc_alive(pid: u32) -> bool { unsafe { syscall6(SYS_PROC_STATUS, [pid as u64, 0, 0, 0, 0, 0]) == 0 } }

/// C22.3: `proc_alive` no máximo a cada 100 ms por pid (a pergunta sai do processo e volta pelo escalonador: feita a
/// cada quadro pelas vigias dos drivers, custava trocas de contexto à toa). Uma queda é vista em até 100 ms.
pub fn proc_alive_cached(pid: u32) -> bool {
    static mut CACHE: [(u32, u64, bool); 8] = [(0, 0, false); 8];
    let now = time_ms();
    // SEGURANCA: chamada só pelo fio principal de quem vigia (a interface)
    unsafe {
        let c = &mut *core::ptr::addr_of_mut!(CACHE);
        let i = c.iter().position(|e| e.0 == pid).unwrap_or_else(|| c.iter().enumerate().min_by_key(|e| e.1 .1).map_or(0, |e| e.0));
        if c[i].0 != pid || now.saturating_sub(c[i].1) >= 100 { c[i] = (pid, now, proc_alive(pid)); }
        c[i].2
    }
}

/// C3.158: solicita encerramento gracioso de um processo descendente.
pub fn terminate(pid: u32, exit_code: u8) -> Result<(), i64> {
    let r = unsafe { syscall6(SYS_TERMINATE, [pid as u64, exit_code as u64, 0, 0, 0, 0]) };
    if r == 0 { Ok(()) } else { Err(r) }
}

/// Entrada desconhecida do mapa Multiboot2, preservada para diagnóstico (somente leitura).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootMmapUnknown { pub index: u32, pub kind: u32, pub base: u64, pub len: u64, pub reserved: u32, pub entry_size: u32 }
pub fn boot_mmap_unknown(ordinal: u32, out: &mut BootMmapUnknown) -> i64 {
    let mut wire = [0u8; 32];
    let r = unsafe { syscall6(SYS_BOOT_MMAP_UNKNOWN, [ordinal as u64, wire.as_mut_ptr() as u64, 0, 0, 0, 0]) };
    if r == 0 {
        out.index = u32::from_le_bytes(wire[0..4].try_into().unwrap());
        out.kind = u32::from_le_bytes(wire[4..8].try_into().unwrap());
        out.base = u64::from_le_bytes(wire[8..16].try_into().unwrap());
        out.len = u64::from_le_bytes(wire[16..24].try_into().unwrap());
        out.reserved = u32::from_le_bytes(wire[24..28].try_into().unwrap());
        out.entry_size = u32::from_le_bytes(wire[28..32].try_into().unwrap());
    }
    r
}
