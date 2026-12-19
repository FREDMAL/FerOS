//! ABI de syscalls do Fer (v1) e despacho independente de hardware.
//!
//! Convencao (instrucao `SYSCALL`, estilo Linux x86_64):
//!   RAX = numero; argumentos em RDI, RSI, RDX, R10, R8, R9; retorno em RAX.
//!   RCX e R11 sao destruidos pela instrucao; todos os demais registradores sao preservados.
//! Retorno: `>= 0` sucesso; `-errno` em erro (ver `VfsError`). Ponteiros de usuario sao
//! sempre pares (ponteiro, tamanho) — nao existem strings terminadas em NUL.

// Programas de usuário embutidos (autotestes de Ring 3 e o Root Manager), seção `.usertext`.
#[cfg(target_os = "none")]
core::arch::global_asm!(include_str!("user.S"), options(att_syntax));

// C15: números e capabilities vêm do catálogo único em `sdk/fer-abi`.
pub use fer_abi::syscall::*;

use crate::io::input::{Event, EVENT_SIZE};
use crate::ipc::messages::{may_send, Ipc, IpcError, Message, MAX_PAYLOAD};
use crate::mem::uaccess::UserMem;
use crate::fs::vfs::{DirEntry, FdTable, OpenFlags, Stat, Vfs, VfsError, PATH_MAX};


pub const MAX_IRQ_WAIT_MS: u64 = 1000;
pub const EAGAIN_THREAD: i64 = -11;

// ───── C3.174: Kernel Kit (BeOS/Haiku). Executadas em `Ke/kernel.rs::kkit_syscall` sobre `Ke/kkit` ─────

/// C3.174: chamadas do Kernel Kit (estado global do kernel + escalonador; nao passam pelo `dispatch` puro).
pub fn is_kit_call(nr: u64) -> bool { (SYS_CREATE_SEM..=SYS_TIME_SOURCE).contains(&nr) }
pub const ESRCH: i64 = -3;

/// `recv`: nao bloqueia; fila vazia => -EAGAIN.
pub const RECV_NOWAIT: u64 = 1;

/// C27: o que fazer com um `SYS_RODOVIA_RECEBER` que achou as pistas vazias.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecvWait {
    /// esperar até uma mensagem ou até o instante (ms; 0 = sem prazo)
    Block(u64),
    /// o prazo já venceu: devolve `-ETIMEDOUT`
    TimedOut,
}

/// C27: prazo de uma espera por mensagem. A syscall é REPETIDA a cada despertar (mensagem, prazo), então o prazo da
/// primeira tentativa fica guardado (`stored`, 0 = primeira) e vale para as repetições: um despertar sem nada para a
/// thread não estica a espera.
pub fn recv_wait(stored: u64, now_ms: u64, timeout_us: u64) -> RecvWait {
    if timeout_us == 0 { return RecvWait::Block(0); }
    let dl = if stored != 0 { stored } else { now_ms.saturating_add(timeout_us.div_ceil(1000).max(1)) };
    if now_ms >= dl { RecvWait::TimedOut } else { RecvWait::Block(dl) }
}

pub const MAX_SLEEP_MS: u64 = 60_000;
pub const INPUT_POLL_MAX: u64 = 32;
pub const ENODEV: i64 = -19;

/// Descritor do framebuffer devolvido por `SYS_FB_INFO` (32 bytes, little-endian):
/// addr u64 (virtual no processo), width u32, height u32, pitch u32, bpp u8,
/// red_pos u8, green_pos u8, blue_pos u8, flags u64 (bit 0 = animacao de boot ja mostrada pelo kernel; bits 12..51 = endereco fisico do framebuffer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FbDesc {
    pub addr: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub bpp: u8,
    pub red_pos: u8,
    pub green_pos: u8,
    pub blue_pos: u8,
    /// bit 0: o kernel ja mostrou a animacao de boot (a GUI nao precisa repetir).
    pub flags: u64,
}

impl FbDesc {
    pub const SIZE: usize = 32;
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut b = [0u8; Self::SIZE];
        b[0..8].copy_from_slice(&self.addr.to_le_bytes());
        b[8..12].copy_from_slice(&self.width.to_le_bytes());
        b[12..16].copy_from_slice(&self.height.to_le_bytes());
        b[16..20].copy_from_slice(&self.pitch.to_le_bytes());
        b[20..24].copy_from_slice(&[self.bpp, self.red_pos, self.green_pos, self.blue_pos]);
        b[24..32].copy_from_slice(&self.flags.to_le_bytes());
        b
    }
}

/// Dispositivos que as syscalls consultam. No kernel: framebuffer do GRUB, 8042 e PIT.
pub trait Devices: crate::platform::pci::PciCfg {
    /// Descritor do framebuffer, ja com o endereco VIRTUAL em que o kernel o mapeou.
    fn fb(&self) -> Option<FbDesc>;
    /// Atualiza o hardware e preenche `out` com ate `out.len()` eventos; devolve quantos.
    fn poll_input(&mut self, out: &mut [Event]) -> usize;
    fn now_ms(&self) -> u64;
    /// Tabela ACPI `i` (assinatura ASCII em little-endian, tamanho). Sem ACPI: sempre `None`.
    fn acpi_table(&self, _i: usize) -> Option<(u32, u32)> { None }
    /// Copia bytes da tabela ACPI `i` a partir de `off`; devolve quantos.
    fn acpi_read(&self, _i: usize, _off: u32, _out: &mut [u8]) -> usize { 0 }
    /// Le memoria fisica SOMENTE se `[addr, addr+len)` cabe inteira numa regiao ACPI (reservada/NVS/reclaim) ja mapeada. Devolve se leu.
    fn acpi_mem(&self, _addr: u64, _out: &mut [u8]) -> bool { false }
    /// Blocos de eventos da FADT (para validar `SYS_ACPI_IO`).
    fn acpi_fixed(&self) -> crate::platform::acpi::Fixed { crate::platform::acpi::Fixed::default() }
    /// E/S ACPI JA validada por `acpi::port_allowed`. Devolve o valor lido (0 na escrita).
    fn acpi_io(&mut self, _port: u16, _width: u8, _write: Option<u32>) -> u32 { 0 }
    /// MMIO GPIO JA validada por `acpi::mmio_allowed`; `None` se a janela nao esta mapeada.
    fn acpi_mmio(&mut self, _addr: u64, _width: u8, _write: Option<u32>) -> Option<u32> { None }
    /// Le um registrador VT-d da unica DRHD include_all/segmento 0 validada na DMAR. Nunca escreve.
    fn vtd_register_read(&mut self, _selector: u64) -> Option<u64> { None }
    /// Le registrador whitelist de uma unidade DRHD segment 0 pelo indice ACPI; somente leitura.
    fn vtd_unit_register_read(&mut self, _unit: u64, _selector: u64) -> Option<u64> { None }
    /// Segundos desde 1970 segundo o RTC, se legivel e valido.
    fn wall_time(&self) -> Option<u64>;
    /// Le uma porta de E/S (`width` 1, 2 ou 4). So e chamado com porta ja validada por `io_port_allowed`.
    fn io_in(&mut self, port: u16, width: u8) -> u32;
    fn io_out(&mut self, port: u16, width: u8, value: u32);
    /// C27.3: `buf.len() / 2` palavras de 16 bits da porta (os setores do disco IDE). O padrão é palavra por palavra; o
    /// kernel de verdade usa `rep insw`, que o KVM atende numa saída só (palavra por palavra eram 256 saídas por setor: o
    /// disco do QEMU com KVM ficava ~20 vezes mais lento que sem KVM, e a interface passava o tempo gravando).
    fn io_ins16(&mut self, port: u16, buf: &mut [u8]) {
        for w in buf.chunks_exact_mut(2) { w.copy_from_slice(&(self.io_in(port, 2) as u16).to_le_bytes()); }
    }
    /// C27.3: o contrário de `io_ins16` (`rep outsw` no kernel de verdade).
    fn io_outs16(&mut self, port: u16, buf: &[u8]) {
        for w in buf.chunks_exact(2) { self.io_out(port, 2, u16::from_le_bytes([w[0], w[1]]) as u32); }
    }
    /// C17: disco `dev`: (setores, modelo, a raiz montada esta nele).
    fn blk_info(&mut self, _dev: u32) -> Option<(u64, [u8; 40], bool)> { None }
    /// C17: le/grava setores inteiros (`buf.len()` multiplo de 512). Erro em errno negativo.
    fn blk_rw(&mut self, _dev: u32, _write: bool, _lba: u64, _buf: &mut [u8]) -> Result<(), i64> { Err(ENODEV) }
    fn blk_flush(&mut self, _dev: u32) -> Result<(), i64> { Err(ENODEV) }
    /// C17: texto `chave=valor` sobre o boot (modo live, slot A/B, teste).
    fn boot_info(&self, _out: &mut [u8]) -> usize { 0 }
    /// C17: modulo `i` do GRUB: (tamanho, bytes do nome copiados para `name`).
    fn module_info(&self, _i: usize, _name: &mut [u8]) -> Option<(u64, usize)> { None }
    /// C17: os bytes do modulo `i` (memoria que o GRUB preencheu e o kernel reservou).
    fn module_bytes(&self, _i: usize) -> Option<&'static [u8]> { None }
    /// C18: linhas `[LAT]` de numero maior que `since` (ver `SYS_LAT_READ`).
    fn lat_read(&self, _out: &mut [u8], _since: u64) -> usize { 0 }
}

/// Portas que um processo com `CAP_IO` pode tocar: controlador ATA primario (0x1F0..=0x1F7, byte; a porta de dados
/// 0x1F0 tambem em 16 bits) e o registrador de controle 0x3F6. Tudo o mais (teclado, PIC, PCI, VGA...) e negado.
pub fn io_port_allowed(port: u64, width: u64) -> bool {
    match (port, width) {
        (0x1F0, 1) | (0x1F0, 2) => true,
        (0x1F1..=0x1F7, 1) | (0x3F6, 1) => true,
        _ => false,
    }
}

/// Maior bloco de `io_ins`/`io_outs` (um setor = 256 palavras).
pub const IO_BLOCK_WORDS: u64 = 256;

pub const ENOSYS: i64 = -38;
const READDIR_MAX: u64 = 64;
const CHUNK: usize = 512;

/// Pedido que mexe na ARVORE de processos; o kernel o executa fora do despacho (precisa do escalonador).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeReq {
    Spawn { prog: u32, caps: u32, mask: u32 },
    /// C3.158: caminho validado no despacho e copiado para memoria do kernel.
    SpawnImage { ptr: u64, len: u64, caps: u32, mask: u32 },
    Revoke { pid: u32, caps: u32 },
    Terminate { pid: u32, code: u8 },
    /// C21: o descendente `pid` está vivo?
    Status { pid: u32 },
    /// C3.134: nova thread no processo chamador (o escalonador cria a entrada).
    Thread { rip: u64, rsp: u64, arg: u64 },
}

pub enum SysResult {
    Ret(i64),
    /// Desligar (1) ou reiniciar (2) a maquina: o kernel executa e nao volta.
    Power(u8),
    /// Driver de disco entrega o resultado do pedido anterior e espera o proximo (so o processo-driver pode).
    DrvWait { status: i64, buf: u64 },
    /// Spawn/revogacao: o kernel decide (regras em `tree.rs`) e devolve o resultado em RAX.
    Tree(TreeReq),
    /// Mapear uma BAR PCI no processo: o kernel executa (precisa das tabelas de paginas do processo).
    MmioMap { bdf: u16, bar: u8 },
    DmaAlloc { pages: u32, out_phys: u64 },
    /// C3.126: memoria compartilhada com o pai (`shm.rs`).
    ShmAlloc { pages: u32, out_phys: u64 },
    /// C3.163: buffer XRGB8888 compartilhado com o pai GUI; retorno apenas VA, nunca PA.
    AppSurfaceAlloc { pages: u32 },
    /// C3.164: pai valida que VA/tamanho pertencem à superfície do filho.
    AppSurfaceValidate { child_pid: u32, va: u64, bytes: u64 },
    /// C3.188: o pai larga a superficie em `va` (ver `SYS_APP_SURFACE_RELEASE`).
    AppSurfaceRelease { va: u64 },
    Busmaster { bdf: u16, on: bool },
    /// C3.130: ligar a MSI do dispositivo para o chamador (o kernel confere a classe e programa o PCI).
    IrqAttach { bdf: u16 },
    /// C3.130: esperar a interrupcao do dispositivo ate `ms`.
    IrqWait { ms: u64 },
    /// C3.134: terminar so a thread chamadora com este codigo.
    ThreadExit(i64),
    /// C3.134: recolher o codigo de uma thread do mesmo processo.
    ThreadJoin(u32),
    /// O processo pediu para terminar com este codigo (0..=255).
    Exit(u8),
    /// O processo dorme este numero de ms (0 = so cede a CPU) e depois continua com RAX = 0.
    Sleep(u64),
    /// A chamada nao pode completar agora (ex.: `recv` com fila vazia). O kernel salva o
    /// contexto e a REEXECUTA quando o processo voltar a ser escolhido.
    Block,
}

pub trait Console {
    fn write(&mut self, bytes: &[u8]);
}

/// Tudo que uma syscall pode tocar: o VFS, os descritores DO processo chamador e a
/// memoria dele. Nada global — o isolamento entre processos vem de receber so isto.
pub struct SysCtx<'a, 'v> {
    pub vfs: *mut Vfs<'v>,
    pub fds: &'a mut FdTable,
    pub pid: u32,
    pub user: &'a mut dyn UserMem,
    pub console: &'a mut dyn Console,
    pub ipc: &'a Ipc,
    /// Endpoint do chamador (0 = nenhum) — e o `from` carimbado pelo kernel.
    pub ipc_id: u32,
    pub caps: u32,
    pub send_mask: u32,
    pub dev: &'a mut dyn Devices,
}

fn user_path<'b>(user: &dyn UserMem, ptr: u64, len: u64, buf: &'b mut [u8; PATH_MAX]) -> Result<&'b str, VfsError> {
    if len == 0 { return Err(VfsError::InvalidArgument); }
    if len > PATH_MAX as u64 { return Err(VfsError::NameTooLong); }
    let b = &mut buf[..len as usize];
    user.read(ptr, b)?;
    core::str::from_utf8(b).map_err(|_| VfsError::InvalidArgument)
}

fn fd_arg(v: u64) -> Result<u32, VfsError> { u32::try_from(v).map_err(|_| VfsError::BadFd) }

fn sys_write(c: &mut SysCtx, fd: u64, ptr: u64, len: u64) -> Result<i64, VfsError> {
    if len > i64::MAX as u64 { return Err(VfsError::InvalidArgument); }
    c.user.check(ptr, len, false)?; // valida o buffer inteiro antes de qualquer efeito
    let fd = fd_arg(fd)?;
    let mut total = 0u64;
    let mut chunk = [0u8; CHUNK];
    while total < len {
        let n = ((len - total) as usize).min(CHUNK);
        c.user.read(ptr + total, &mut chunk[..n])?;
        let wrote = match fd {
            1 | 2 => { c.console.write(&chunk[..n]); n }
            _ => match unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.write(c.fds, fd, &chunk[..n]) {
                Ok(w) => w,
                Err(e) => return if total > 0 { Ok(total as i64) } else { Err(e) },
            },
        };
        total += wrote as u64;
        if wrote < n { break; }
    }
    if fd == 0 { return Err(VfsError::BadFd); }
    Ok(total as i64)
}

fn sys_read(c: &mut SysCtx, fd: u64, ptr: u64, len: u64) -> Result<i64, VfsError> {
    if len > i64::MAX as u64 { return Err(VfsError::InvalidArgument); }
    c.user.check(ptr, len, true)?;
    let fd = fd_arg(fd)?;
    if fd == 0 { return Ok(0); } // stdin: ainda sem teclado ligado ao processo => EOF
    if fd < 3 { return Err(VfsError::BadFd); }
    let mut total = 0u64;
    let mut chunk = [0u8; CHUNK];
    while total < len {
        let want = ((len - total) as usize).min(CHUNK);
        let n = match unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.read(c.fds, fd, &mut chunk[..want]) {
            Ok(n) => n,
            Err(e) => return if total > 0 { Ok(total as i64) } else { Err(e) },
        };
        if n == 0 { break; }
        c.user.write(ptr + total, &chunk[..n])?;
        total += n as u64;
        if n < want { break; }
    }
    Ok(total as i64)
}

/// Syscalls que podem tocar o disco (via NextFS). O kernel as executa FORA da syscall, no laco do escalonador,
/// porque o disco e um processo Ring 3 e nao se pode entrar em Ring 3 de dentro de uma syscall.
pub fn is_fs_call(nr: u64) -> bool {
    // C17: `blk_io` fala com o driver de disco como o NextFS: passa pelo mesmo trabalhador de E/S
    matches!(nr, SYS_WRITE | SYS_READ | SYS_OPEN | SYS_CLOSE | SYS_LSEEK | SYS_STAT | SYS_FSTAT | SYS_READDIR | SYS_MKDIR | SYS_UNLINK | SYS_RMDIR | SYS_BLK_IO)
}

/// C17: discos inteiros, informacao de boot e modulos da midia (o Instalador).
fn sys_block(c: &mut SysCtx, nr: u64, a: [u64; 6]) -> i64 {
    use crate::platform::pci::{EACCES, EINVAL};
    const ENOENT_: i64 = -2;
    const EFAULT: i64 = -14;
    if nr == SYS_BOOT_INFO {
        let mut b = [0u8; 512];
        let n = c.dev.boot_info(&mut b).min(a[1] as usize).min(b.len());
        return if c.user.write(a[0], &b[..n]).is_ok() { n as i64 } else { EFAULT };
    }
    if c.caps & CAP_BLOCK == 0 { return EACCES; }
    match nr {
        SYS_BLK_INFO => {
            let Ok(dev) = u32::try_from(a[0]) else { return EINVAL };
            let Some((sectors, model, root)) = c.dev.blk_info(dev) else { return ENODEV };
            if a[2] >= 41 {
                let mut out = [0u8; 41];
                out[..40].copy_from_slice(&model);
                out[40] = root as u8;
                if c.user.write(a[1], &out).is_err() { return EFAULT; }
            }
            sectors as i64
        }
        SYS_BLK_IO => {
            const BLK_STEP: u64 = 8;
            let (op, Ok(dev), lba, buf, count) = (a[0], u32::try_from(a[1]), a[2], a[3], a[4]) else { return EINVAL };
            if op == 2 { return c.dev.blk_flush(dev).map_or_else(|e| e, |_| 0); }
            if op > 1 || count == 0 || count > 128 { return EINVAL; }
            if c.user.check(buf, count * 512, op == 0).is_err() { return EFAULT; }
            // C22: 8 setores (4 KiB) por ida ao driver; antes era um setor por ida
            let mut s = [0u8; 512 * BLK_STEP as usize];
            let mut i = 0u64;
            while i < count {
                let n = (count - i).min(BLK_STEP);
                let b = &mut s[..n as usize * 512];
                if op == 1 {
                    if c.user.read(buf + i * 512, b).is_err() { return EFAULT; }
                    if let Err(e) = c.dev.blk_rw(dev, true, lba + i, b) { return e; }
                } else {
                    if let Err(e) = c.dev.blk_rw(dev, false, lba + i, b) { return e; }
                    if c.user.write(buf + i * 512, b).is_err() { return EFAULT; }
                }
                i += n;
            }
            0
        }
        SYS_MODULE_INFO => {
            let mut name = [0u8; 64];
            let Some((size, n)) = c.dev.module_info(a[0] as usize, &mut name) else { return ENOENT_ };
            let n = n.min(a[2] as usize);
            if n > 0 && c.user.write(a[1], &name[..n]).is_err() { return EFAULT; }
            size as i64
        }
        SYS_MODULE_READ => {
            let Some(bytes) = c.dev.module_bytes(a[0] as usize) else { return ENOENT_ };
            let off = (a[1] as usize).min(bytes.len());
            let n = (a[3] as usize).min(bytes.len() - off).min(1 << 20);
            if c.user.write(a[2], &bytes[off..off + n]).is_err() { return EFAULT; }
            n as i64
        }
        _ => EINVAL,
    }
}

fn sys_io(c: &mut SysCtx, nr: u64, a: [u64; 6]) -> Result<i64, VfsError> {
    if c.caps & CAP_IO == 0 { return Err(VfsError::AccessDenied); }
    match nr {
        SYS_IO_IN | SYS_IO_OUT => {
            if !io_port_allowed(a[0], a[1]) { return Err(VfsError::AccessDenied); }
            let (port, width) = (a[0] as u16, a[1] as u8);
            if nr == SYS_IO_IN { Ok(c.dev.io_in(port, width) as i64) }
            else { c.dev.io_out(port, width, a[2] as u32); Ok(0) }
        }
        _ => {
            if !io_port_allowed(a[0], 2) { return Err(VfsError::AccessDenied); }
            if a[2] == 0 || a[2] > IO_BLOCK_WORDS { return Err(VfsError::InvalidArgument); }
            let bytes = a[2] * 2;
            c.user.check(a[1], bytes, nr == SYS_IO_INS)?; // valida ANTES de tocar o hardware
            let mut buf = [0u8; (IO_BLOCK_WORDS * 2) as usize];
            let buf = &mut buf[..bytes as usize];
            if nr == SYS_IO_INS {
                c.dev.io_ins16(0x1F0, buf);
                c.user.write(a[1], buf)?;
            } else {
                c.user.read(a[1], buf)?;
                c.dev.io_outs16(0x1F0, buf);
            }
            Ok(0)
        }
    }
}

/// Identifica o dispositivo em `bdf` e exige que esteja na lista. `Err` = o -errno a devolver.
fn pci_target(c: &mut SysCtx, bdf: u64) -> Result<(u16, &'static crate::platform::pci::Allowed), i64> {
    use crate::platform::pci::{allowed, allowed_at, id_of, EACCES, EINVAL, ENODEV};
    let bdf = u16::try_from(bdf).map_err(|_| EINVAL)?;
    let (v, d) = id_of(c.dev, bdf).ok_or(ENODEV)?;
    // C19: os discos liberados pela classe (NVMe, SD Host) so para o driver de disco (CAP_DISKHW)
    if allowed(v, d).is_none() && c.caps & CAP_DISKHW == 0 { return Err(EACCES); }
    Ok((bdf, allowed_at(c.dev, bdf).ok_or(EACCES)?))
}

/// Leitura PCI estritamente somente-leitura para topologia: dispositivos permitidos
/// normalmente ou bridges PCI-to-PCI (classe 06/04). Não reutilizar em caminhos
/// que escrevem configuração, mapeiam BAR ou habilitam bus-master.
fn pci_read_target(c: &mut SysCtx, raw_bdf: u64) -> Result<u16, i64> {
    use crate::platform::pci::{allowed, allowed_at, id_of, EACCES, EINVAL, ENODEV};
    let bdf = u16::try_from(raw_bdf).map_err(|_| EINVAL)?;
    let (vendor, device) = id_of(c.dev, bdf).ok_or(ENODEV)?;
    if allowed(vendor, device).is_some() { return Ok(bdf); }
    // C19: os discos liberados pela classe (NVMe, SD Host): leitura da configuracao para todos com CAP_PCI
    if allowed_at(c.dev, bdf).is_some() { return Ok(bdf); }

    // Class register @ 0x08: base class in bits 31:24, subclass in 23:16.
    let class = c.dev.cfg_read(bdf, 0x08);
    let base = (class >> 24) as u8;
    let subclass = (class >> 16) as u8;
    if base == 0x06 && subclass == 0x04 { return Ok(bdf); }
    Err(EACCES)
}

/// C3.130: interrupcao de dispositivo (so quem dirige o dispositivo: CAP_PCI e CAP_DMA; o kernel confere o resto).
fn sys_irq(c: &mut SysCtx, nr: u64, a: [u64; 6]) -> SysResult {
    use crate::platform::pci::{EACCES, EINVAL};
    if c.caps & CAP_DMA == 0 || c.caps & CAP_PCI == 0 { return SysResult::Ret(EACCES); }
    if nr == SYS_IRQ_WAIT {
        return if a[0] > MAX_IRQ_WAIT_MS { SysResult::Ret(EINVAL) } else { SysResult::IrqWait { ms: a[0] } };
    }
    match pci_target(c, a[0]) {
        Ok((bdf, _)) => SysResult::IrqAttach { bdf },
        Err(e) => SysResult::Ret(e),
    }
}

fn sys_app_surface(c: &mut SysCtx, a: [u64; 6]) -> SysResult {
    if c.caps & CAP_APP_SURFACE == 0 { return SysResult::Ret(crate::platform::pci::EACCES); }
    let (Ok(width), Ok(height)) = (u32::try_from(a[0]), u32::try_from(a[1])) else { return SysResult::Ret(crate::platform::pci::EINVAL) };
    // XRGB8888, dimensões limitadas. C3.184: até 2048×2048 e 16 MiB (um bloco de memória compartilhada): o navegador em
    // processo próprio cobre a tela inteira do Surface (1800×1200) em qualquer rotação. Antes 1280×1024 e 4 MiB.
    if width == 0 || height == 0 || width > 2048 || height > 2048 { return SysResult::Ret(crate::platform::pci::EINVAL); }
    let bytes = (width as u64).checked_mul(height as u64).and_then(|v| v.checked_mul(4));
    let Some(bytes) = bytes else { return SysResult::Ret(crate::platform::pci::EINVAL) };
    if bytes > 16 * 1024 * 1024 { return SysResult::Ret(crate::platform::pci::EINVAL); }
    let pages = ((bytes + 4095) / 4096) as u32;
    SysResult::AppSurfaceAlloc { pages }
}

fn sys_dma(c: &mut SysCtx, nr: u64, a: [u64; 6]) -> SysResult {
    use crate::platform::pci::{EACCES, EINVAL};
    let r = |v: i64| SysResult::Ret(v);
    if c.caps & CAP_DMA == 0 { return r(EACCES); }
    if nr == SYS_DMA_ALLOC || nr == SYS_SHM_ALLOC {
        let Ok(pages) = u32::try_from(a[0]) else { return r(EINVAL) };
        if c.user.check(a[1], 8, true).is_err() { return r(EINVAL); }
        return if nr == SYS_DMA_ALLOC { SysResult::DmaAlloc { pages, out_phys: a[1] } } else { SysResult::ShmAlloc { pages, out_phys: a[1] } };
    }
    let (Ok(bdf), true) = (u16::try_from(a[0]), a[1] <= 1) else { return r(EINVAL) };
    match pci_target(c, bdf as u64) {
        Ok((b, al)) if al.dma => SysResult::Busmaster { bdf: b, on: a[1] == 1 },
        Ok(_) => r(EACCES),
        Err(e) => r(e),
    }
}

fn sys_pci(c: &mut SysCtx, nr: u64, a: [u64; 6]) -> SysResult {
    use crate::platform::pci::{allowed, find, EACCES, EINVAL, ENODEV};
    let r = |v: i64| SysResult::Ret(v);
    if c.caps & CAP_PCI == 0 { return r(EACCES); }
    match nr {
        SYS_PCI_FIND => {
            let (Ok(v), Ok(d), Ok(i)) = (u16::try_from(a[0]), u16::try_from(a[1]), u32::try_from(a[2])) else { return r(EINVAL) };
            if i > 7 { return r(EINVAL); }
            if allowed(v, d).is_none() { return r(EACCES); } // nao revela o que existe fora da lista
            r(find(c.dev, v, d, i).map_or(ENODEV, |b| b as i64))
        }
        SYS_PCI_CFG => {
            if a[1] >= 256 || a[1] % 4 != 0 { return r(EINVAL); }
            match pci_read_target(c, a[0]) { Ok(b) => r(c.dev.cfg_read(b, a[1] as u16) as i64), Err(e) => r(e) }
        }
        SYS_VTD_READ => {
            if a[0] > 7 { return r(EINVAL); }
            if c.user.check(a[1], 8, true).is_err() { return r(-14); }
            let Some(value) = c.dev.vtd_register_read(a[0]) else { return r(ENODEV); };
            r(if c.user.write(a[1], &value.to_le_bytes()).is_ok() { 0 } else { -14 })
        }
        SYS_VTD_UNIT_READ => {
            if a[0] > 15 || a[1] > 7 { return r(EINVAL); }
            if c.user.check(a[2], 8, true).is_err() { return r(-14); }
            let Some(value) = c.dev.vtd_unit_register_read(a[0], a[1]) else { return r(ENODEV); };
            r(if c.user.write(a[2], &value.to_le_bytes()).is_ok() { 0 } else { -14 })
        }
        SYS_ACPI_LIST => {
            let Ok(i) = usize::try_from(a[0]) else { return r(EINVAL) };
            r(c.dev.acpi_table(i).map_or(ENODEV, |(sig, len)| (sig as u64 | (len as u64) << 32) as i64))
        }
        SYS_ACPI_IO => {
            let (Ok(port), width, write) = (u16::try_from(a[0]), (a[1] & 0xFF) as u8, a[1] >> 8 & 1 != 0) else { return r(EINVAL) };
            if !crate::platform::acpi::port_allowed(&c.dev.acpi_fixed(), port, width, write, a[2] as u32) { return r(EACCES); }
            r(c.dev.acpi_io(port, width, write.then_some(a[2] as u32)) as i64)
        }
        SYS_ACPI_MMIO => {
            let write = a[1] & 1 != 0;
            let width = match (a[1] >> 8) & 0xFF { 0 => 4u8, w => w as u8 }; // bits 8..15 de a[1]: largura em bytes (0 = 4); 1/2 so na janela EMEM
            if !crate::platform::acpi::mmio_allowed(a[0], width, write) { return r(EACCES); }
            r(c.dev.acpi_mmio(a[0], width, write.then_some(a[2] as u32)).map_or(ENODEV, |v| v as i64))
        }
        SYS_ACPI_MEM => {
            if a[2] == 0 || a[2] > 4096 { return r(EINVAL); }
            if c.user.check(a[1], a[2], true).is_err() { return r(-14); }
            let mut buf = [0u8; 4096];
            if !c.dev.acpi_mem(a[0], &mut buf[..a[2] as usize]) { return r(EINVAL); }
            if c.user.write(a[1], &buf[..a[2] as usize]).is_err() { return r(-14); }
            r(a[2] as i64)
        }
        SYS_ACPI_READ => {
            let (Ok(i), Ok(off)) = (usize::try_from(a[0]), u32::try_from(a[1])) else { return r(EINVAL) };
            if a[3] == 0 || a[3] > 4096 { return r(EINVAL); }
            if c.dev.acpi_table(i).is_none() { return r(ENODEV); }
            if c.user.check(a[2], a[3], true).is_err() { return r(-14); }
            let mut buf = [0u8; 4096];
            let n = c.dev.acpi_read(i, off, &mut buf[..a[3] as usize]);
            if c.user.write(a[2], &buf[..n]).is_err() { return r(-14); }
            r(n as i64)
        }
        SYS_PCI_ENUM => {
            let Ok(i) = u32::try_from(a[0]) else { return r(EINVAL) };
            if i > 255 { return r(EINVAL); }
            r(crate::platform::pci::enumerate(c.dev, i).unwrap_or(ENODEV))
        }
        SYS_PCI_COMMAND_AUDIT => {
            let Ok(bdf) = u16::try_from(a[0]) else { return r(EINVAL) };
            // Acesso estreito: somente COMMAND (offset 0x04), somente leitura,
            // para função que a enumeração confirma presente. Não abre pci_cfg genérico.
            r(crate::platform::pci::audit_command(c.dev, bdf).map_or_else(|e| e, |v| v as i64))
        }
        SYS_PCI_WAKE => match pci_target(c, a[0]) {
            Ok((b, _)) => match crate::platform::pci::wake(c.dev, b) { Ok(v) => r(v), Err(e) => r(e) },
            Err(e) => r(e),
        },
        SYS_PCI_ASPM_OFF => match pci_target(c, a[0]) {
            Ok((b, _)) => match crate::platform::pci::aspm_off(c.dev, b) { Ok(v) => r(v), Err(e) => r(e) },
            Err(e) => r(e),
        },
        // C22.9: TCSEL e "no snoop" do HD Audio Intel (som sem chiado)
        SYS_PCI_HDA_SNOOP => match pci_target(c, a[0]) {
            Ok((b, _)) => match crate::platform::pci::hda_snoop_fix(c.dev, b) { Ok(v) => r(v), Err(e) => r(e) },
            Err(e) => r(e),
        },
        _ => {
            if a[1] > 5 { return r(EINVAL); }
            match pci_target(c, a[0]) {
                Ok((b, al)) if al.bars.iter().any(|x| x.0 == a[1] as u8) => SysResult::MmioMap { bdf: b, bar: a[1] as u8 },
                Ok(_) => r(EACCES),
                Err(e) => r(e),
            }
        }
    }
}

fn needs_fs(nr: u64) -> bool {
    matches!(nr, SYS_OPEN | SYS_STAT | SYS_READDIR | SYS_MKDIR | SYS_UNLINK | SYS_RMDIR)
}

fn sys_spawn_image(c: &mut SysCtx, a: [u64; 6]) -> SysResult {
    if c.caps & CAP_SPAWN == 0 { return SysResult::Ret(crate::proc::tree::EACCES); }
    let (Ok(len), Ok(caps), Ok(mask)) = (u32::try_from(a[1]), u32::try_from(a[2]), u32::try_from(a[3])) else { return SysResult::Ret(crate::proc::tree::EINVAL) };
    const MAX_FER_BYTES: u32 = 96 * 1024 * 1024 + 4096;
    if len < 32 || len > MAX_FER_BYTES { return SysResult::Ret(crate::proc::tree::EINVAL); }
    if let Err(e) = c.user.check(a[0], len as u64, false) { return SysResult::Ret(e.to_ret()); }
    SysResult::Tree(TreeReq::SpawnImage { ptr: a[0], len: len as u64, caps, mask })
}

fn sys_send(c: &mut SysCtx, a: [u64; 6]) -> Result<i64, i64> { ipc_send(c.user, c.ipc, c.ipc_id, c.caps, c.send_mask, a, 0) }
fn sys_recv(c: &mut SysCtx, a: [u64; 6]) -> SysResult { ipc_recv(c.user, c.ipc, c.ipc_id, c.caps, a, false) }

/// C3.135: o que uma syscall "leve" precisa: nada do sistema de arquivos nem do escalonador. O kernel atende estas SEM a
/// trava global (cada parte tem a sua: IPC, console, entrada).
pub struct LiteCtx<'a> {
    pub user: &'a mut dyn UserMem,
    pub console: &'a mut dyn Console,
    pub ipc: &'a Ipc,
    pub ipc_id: u32,
    pub caps: u32,
    pub send_mask: u32,
    pub dev: &'a mut dyn Devices,
}

/// C3.135: syscalls atendidas sem a trava global. `None` = nao e uma delas (ou precisa do caminho completo, como
/// `write` num arquivo): o kernel pega a trava e chama `dispatch`. O resultado e o MESMO de `dispatch`.
pub fn dispatch_lite(c: &mut LiteCtx, nr: u64, a: [u64; 6]) -> Option<SysResult> {
    let r = match nr {
        SYS_WRITE if a[0] == 1 || a[0] == 2 => SysResult::Ret(console_write(c.user, c.console, a[1], a[2]).unwrap_or_else(|e| e.to_ret())),
        SYS_SEND => SysResult::Ret(ipc_send(c.user, c.ipc, c.ipc_id, c.caps, c.send_mask, a, 0).unwrap_or_else(|e| e)),
        SYS_RECV => ipc_recv(c.user, c.ipc, c.ipc_id, c.caps, a, false),
        SYS_RODOVIA_ENVIAR => SysResult::Ret(ipc_send(c.user, c.ipc, c.ipc_id, c.caps, c.send_mask, a, a[4]).unwrap_or_else(|e| e)),
        SYS_RODOVIA_RECEBER => ipc_recv(c.user, c.ipc, c.ipc_id, c.caps, a, true),
        SYS_INPUT_POLL => SysResult::Ret(input_poll(c.user, c.dev, c.caps, a).unwrap_or_else(|e| e.to_ret())),
        SYS_FB_INFO => SysResult::Ret(fb_info(c.user, c.dev, c.caps, a).unwrap_or_else(|e| e.to_ret())),
        SYS_TIME_MS => SysResult::Ret(c.dev.now_ms().min(i64::MAX as u64) as i64),
        _ => return None,
    };
    Some(r)
}

/// `write` no console (fd 1/2): valida o buffer inteiro antes de qualquer efeito.
fn console_write(user: &mut dyn UserMem, con: &mut dyn Console, ptr: u64, len: u64) -> Result<i64, VfsError> {
    if len > i64::MAX as u64 { return Err(VfsError::InvalidArgument); }
    user.check(ptr, len, false)?;
    let mut total = 0u64;
    let mut chunk = [0u8; CHUNK];
    while total < len {
        let n = ((len - total) as usize).min(CHUNK);
        user.read(ptr + total, &mut chunk[..n])?;
        con.write(&chunk[..n]);
        total += n as u64;
    }
    Ok(total as i64)
}

fn fb_info(user: &mut dyn UserMem, dev: &mut dyn Devices, caps: u32, a: [u64; 6]) -> Result<i64, VfsError> {
    if caps & CAP_FB == 0 { return Err(VfsError::AccessDenied); }
    user.check(a[0], FbDesc::SIZE as u64, true)?;
    let Some(fb) = dev.fb() else { return Ok(ENODEV) };
    user.write(a[0], &fb.to_bytes())?;
    Ok(0)
}

fn input_poll(user: &mut dyn UserMem, dev: &mut dyn Devices, caps: u32, a: [u64; 6]) -> Result<i64, VfsError> {
    if caps & CAP_INPUT == 0 { return Err(VfsError::AccessDenied); }
    let max = a[1].min(INPUT_POLL_MAX);
    if max == 0 { return Err(VfsError::InvalidArgument); }
    user.check(a[0], max * EVENT_SIZE as u64, true)?; // valida ANTES de consumir eventos
    let mut evs = [Event::NONE; INPUT_POLL_MAX as usize];
    let n = dev.poll_input(&mut evs[..max as usize]);
    for (i, e) in evs[..n].iter().enumerate() {
        user.write(a[0] + (i * EVENT_SIZE) as u64, &e.to_wire())?;
    }
    Ok(n as i64)
}

/// `SYS_SEND` (pista de ida, sem resposta: `lane = 0`) e C27 `SYS_RODOVIA_ENVIAR` (`lane` = `a[4]`).
fn ipc_send(user: &mut dyn UserMem, ipc: &Ipc, ipc_id: u32, caps: u32, send_mask: u32, a: [u64; 6], lane: u64) -> Result<i64, i64> {
    let denied = VfsError::AccessDenied.to_ret();
    if caps & CAP_IPC == 0 || ipc_id == 0 { return Err(denied); }
    let to = u32::try_from(a[0]).map_err(|_| denied)?; // destino fora de u32 nunca e permitido
    let lane = fer_abi::rodovia::normaliza(lane).ok_or(VfsError::InvalidArgument.to_ret())?;
    // Permissao ANTES de qualquer outra validacao: a resposta nao revela se o destino existe.
    // C3.193: ou e uma resposta a quem mandou mensagem antes (o broker confere de novo).
    // C27: ou e a resposta que o destino reservou lugar para receber
    let owed = lane as u64 & fer_abi::rodovia::P_RESPOSTA != 0 && ipc.owes_reply(ipc_id, to);
    if !may_send(send_mask, to) && !ipc.may_reply(ipc_id, to) && !owed { return Err(denied); }
    let kind = u16::try_from(a[1]).map_err(|_| VfsError::InvalidArgument.to_ret())?;
    let len = a[3];
    if len > MAX_PAYLOAD as u64 { return Err(IpcError::PayloadTooLarge.to_ret()); }
    let mut buf = [0u8; MAX_PAYLOAD];
    let n = len as usize;
    if n > 0 { user.read(a[2], &mut buf[..n]).map_err(|e| e.to_ret())?; }
    // O remetente vem do processo, nunca do usuario.
    let msg = Message::new(ipc_id, to, kind, &buf[..n]).map_err(|e| e.to_ret())?.on_lane(lane);
    ipc.send_authorized(msg, send_mask).map(|_| 0).map_err(|e| e.to_ret())
}

/// `SYS_RECV` (`rodovia = false`: só `RECV_NOWAIT`) e C27 `SYS_RODOVIA_RECEBER` (`rodovia::R_*`; o prazo, `a[2]`, o
/// runtime trata ao bloquear: `recv_wait`).
fn ipc_recv(user: &mut dyn UserMem, ipc: &Ipc, ipc_id: u32, caps: u32, a: [u64; 6], rodovia: bool) -> SysResult {
    use fer_abi::rodovia::{R_IDA, R_NOWAIT, R_VALID, R_VOLTA};
    if caps & CAP_IPC == 0 || ipc_id == 0 { return SysResult::Ret(VfsError::AccessDenied.to_ret()); }
    let valid = if rodovia { R_VALID } else { RECV_NOWAIT };
    if a[1] & !valid != 0 { return SysResult::Ret(VfsError::InvalidArgument.to_ret()); }
    let lanes = a[1] & (R_IDA | R_VOLTA);
    // esperar é uma porta só (acorda com qualquer pista): esperar uma pista só acordaria em vão com a outra cheia
    if a[1] & R_NOWAIT == 0 && lanes != 0 && lanes != R_IDA | R_VOLTA { return SysResult::Ret(VfsError::InvalidArgument.to_ret()); }
    // Valida o destino ANTES de consumir a mensagem: um ponteiro ruim nao pode perde-la.
    if let Err(e) = user.check(a[0], Message::WIRE_SIZE as u64, true) { return SysResult::Ret(e.to_ret()); }
    match ipc.receive_lanes(ipc_id, lanes) {
        Ok(Some(m)) => match user.write(a[0], &m.to_wire()) {
            Ok(()) => SysResult::Ret(m.len as i64),
            Err(e) => SysResult::Ret(e.to_ret()),
        },
        Ok(None) if a[1] & RECV_NOWAIT != 0 => SysResult::Ret(IpcError::QueueFull.to_ret()), // EAGAIN
        Ok(None) => SysResult::Block,
        Err(e) => SysResult::Ret(e.to_ret()),
    }
}

fn a_is_power_op(v: u64) -> bool { v == 1 || v == 2 }

fn sys_tree(c: &SysCtx, nr: u64, a: [u64; 6]) -> SysResult {
    use crate::proc::tree::{EACCES, EINVAL};
    if c.caps & CAP_SPAWN == 0 { return SysResult::Ret(EACCES); }
    let (Ok(x), Ok(y)) = (u32::try_from(a[0]), u32::try_from(a[1])) else { return SysResult::Ret(EINVAL) };
    if nr == SYS_SPAWN {
        let Ok(mask) = u32::try_from(a[2]) else { return SysResult::Ret(EINVAL) };
        SysResult::Tree(TreeReq::Spawn { prog: x, caps: y, mask })
    } else if nr == SYS_CAP_REVOKE {
        SysResult::Tree(TreeReq::Revoke { pid: x, caps: y })
    } else if nr == SYS_PROC_STATUS {
        SysResult::Tree(TreeReq::Status { pid: x })
    } else {
        let Ok(code) = u8::try_from(a[1]) else { return SysResult::Ret(EINVAL) };
        SysResult::Tree(TreeReq::Terminate { pid: x, code })
    }
}

/// C22.8: sem `CAP_FS`, um processo em sandbox só alcança caminhos de `/cache/`.
fn fs_path_ok(caps: u32, path: &str) -> Result<(), VfsError> {
    if caps & CAP_FS != 0 || crate::kobj::sandbox_path_ok(path) { Ok(()) } else { Err(VfsError::AccessDenied) }
}

fn dispatch_inner(c: &mut SysCtx, nr: u64, a: [u64; 6]) -> Result<i64, VfsError> {
    if needs_fs(nr) && c.caps & (CAP_FS | CAP_SANDBOX) == 0 { return Err(VfsError::AccessDenied); }
    let mut pb = [0u8; PATH_MAX];
    match nr {
        SYS_WRITE => sys_write(c, a[0], a[1], a[2]),
        SYS_READ => sys_read(c, a[0], a[1], a[2]),
        SYS_OPEN => {
            let flags = OpenFlags::from_bits(u32::try_from(a[2]).map_err(|_| VfsError::InvalidArgument)?)?;
            let path = user_path(c.user, a[0], a[1], &mut pb)?; fs_path_ok(c.caps, path)?;
            unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.open(c.fds, path, flags).map(|fd| fd as i64)
        }
        SYS_CLOSE => unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.close(c.fds, fd_arg(a[0])?).map(|_| 0),
        SYS_LSEEK => unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.lseek(c.fds, fd_arg(a[0])?, a[1] as i64, a[2]).map(|p| p as i64),
        SYS_STAT => {
            c.user.check(a[2], Stat::SIZE as u64, true)?;
            let path = user_path(c.user, a[0], a[1], &mut pb)?; fs_path_ok(c.caps, path)?;
            let st = unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.stat(path)?;
            c.user.write(a[2], &st.to_bytes())?;
            Ok(0)
        }
        SYS_FSTAT => {
            c.user.check(a[1], Stat::SIZE as u64, true)?;
            let st = unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.fstat(c.fds, fd_arg(a[0])?)?;
            c.user.write(a[1], &st.to_bytes())?;
            Ok(0)
        }
        SYS_READDIR => {
            let max = a[4].min(READDIR_MAX);
            c.user.check(a[2], max * DirEntry::SIZE as u64, true)?;
            let path = user_path(c.user, a[0], a[1], &mut pb)?; fs_path_ok(c.caps, path)?;
            let mut out = [DirEntry::EMPTY; READDIR_MAX as usize];
            let start = usize::try_from(a[3]).map_err(|_| VfsError::InvalidArgument)?;
            let n = unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.readdir(path, start, &mut out[..max as usize])?;
            for (i, e) in out[..n].iter().enumerate() {
                c.user.write(a[2] + (i * DirEntry::SIZE) as u64, &e.to_bytes())?;
            }
            Ok(n as i64)
        }
        SYS_MKDIR => { let p = user_path(c.user, a[0], a[1], &mut pb)?; fs_path_ok(c.caps, p)?; unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.mkdir(p).map(|_| 0) }
        SYS_UNLINK => { let p = user_path(c.user, a[0], a[1], &mut pb)?; fs_path_ok(c.caps, p)?; unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.unlink(p).map(|_| 0) }
        SYS_RMDIR => { let p = user_path(c.user, a[0], a[1], &mut pb)?; fs_path_ok(c.caps, p)?; unsafe { c.vfs.as_mut().ok_or(VfsError::Io)? }.rmdir(p).map(|_| 0) }
        SYS_GETPID => Ok(c.pid as i64),
        SYS_IO_IN | SYS_IO_OUT | SYS_IO_INS | SYS_IO_OUTS => sys_io(c, nr, a),
        SYS_CAPS => Ok(c.caps as i64),
        SYS_TIME_MS => Ok(c.dev.now_ms().min(i64::MAX as u64) as i64),
        SYS_WALL_TIME => Ok(c.dev.wall_time().map_or(ENODEV, |t| t.min(i64::MAX as u64) as i64)),
        SYS_FB_INFO => fb_info(c.user, c.dev, c.caps, a),
        SYS_INPUT_POLL => input_poll(c.user, c.dev, c.caps, a),
        _ => Ok(ENOSYS),
    }
}

/// Executa uma syscall em nome do processo descrito por `c`.
pub fn dispatch(c: &mut SysCtx, nr: u64, args: [u64; 6]) -> SysResult {
    match nr {
        SYS_EXIT => SysResult::Exit((args[0] & 0xff) as u8),
        SYS_SEND => SysResult::Ret(sys_send(c, args).unwrap_or_else(|e| e)),
        SYS_RECV => sys_recv(c, args),
        SYS_RODOVIA_ENVIAR => SysResult::Ret(ipc_send(c.user, c.ipc, c.ipc_id, c.caps, c.send_mask, args, args[4]).unwrap_or_else(|e| e)),
        SYS_RODOVIA_RECEBER => ipc_recv(c.user, c.ipc, c.ipc_id, c.caps, args, true),
        SYS_SPAWN | SYS_CAP_REVOKE | SYS_TERMINATE | SYS_PROC_STATUS => sys_tree(c, nr, args),
        SYS_SPAWN_IMAGE => sys_spawn_image(c, args),
        SYS_APP_SURFACE_ALLOC => sys_app_surface(c, args),
        SYS_APP_SURFACE_VALIDATE => {
            if c.caps & CAP_FB == 0 { SysResult::Ret(crate::platform::pci::EACCES) }
            else if args[0] == 0 || args[0] > u32::MAX as u64 || args[1] == 0 || args[2] == 0 || args[2] > 16 * 1024 * 1024 { SysResult::Ret(crate::platform::pci::EINVAL) }
            else { SysResult::AppSurfaceValidate { child_pid: args[0] as u32, va: args[1], bytes: args[2] } }
        },
        SYS_APP_SURFACE_RELEASE => {
            let va = args[0];
            if c.caps & CAP_FB == 0 { SysResult::Ret(crate::platform::pci::EACCES) }
            else if va < crate::ipc::shm::SHM_BASE || va >= crate::ipc::shm::SHM_BASE + crate::ipc::shm::SHM_SIZE || va % 4096 != 0 { SysResult::Ret(crate::platform::pci::EINVAL) }
            else { SysResult::AppSurfaceRelease { va } }
        },
        SYS_DRV_WAIT => if c.caps & CAP_IO == 0 { SysResult::Ret(crate::proc::tree::EACCES) } else { SysResult::DrvWait { status: args[0] as i64, buf: args[1] } },
        SYS_POWER => {
            if c.caps & CAP_POWER == 0 { SysResult::Ret(crate::proc::tree::EACCES) }
            else if a_is_power_op(args[0]) {
                // C3.125: a GUI pode mandar o tipo de sono S5 avaliado pelo motor AML (bit 15 = valido)
                if args[1] & 0x8000 != 0 { crate::platform::power::S5_HINT.store(args[1] as u16, core::sync::atomic::Ordering::Relaxed); }
                SysResult::Power(args[0] as u8)
            }
            else { SysResult::Ret(crate::proc::tree::EINVAL) }
        }
        SYS_BOOT_MMAP_COUNT => {
            if c.caps & CAP_BOOTMAP == 0 { SysResult::Ret(crate::platform::pci::EACCES) }
            else { SysResult::Ret(crate::boot::bootmap::count() as i64) }
        }
        SYS_BOOT_MMAP_AUDIT => {
            if c.caps & CAP_BOOTMAP == 0 { SysResult::Ret(crate::platform::pci::EACCES) }
            else if c.user.check(args[0], 32, true).is_err() { SysResult::Ret(-14) }
            else {
                let a = crate::boot::bootmap::audit();
                let mut wire = [0u8; 32];
                wire[0..4].copy_from_slice(&a.tags.to_le_bytes());
                wire[4..8].copy_from_slice(&a.entry_size.to_le_bytes());
                wire[8..12].copy_from_slice(&a.version.to_le_bytes());
                wire[12..16].copy_from_slice(&a.entries.to_le_bytes());
                wire[16..20].copy_from_slice(&a.trailing_bytes.to_le_bytes());
                wire[20..24].copy_from_slice(&a.unknown_entries.to_le_bytes());
                wire[24..32].copy_from_slice(&a.unknown_bytes.to_le_bytes());
                SysResult::Ret(if c.user.write(args[0], &wire).is_ok() { 0 } else { -14 })
            }
        }
        SYS_PROC_CPU => {
            let len = (args[1] as usize).min(32 * 64);
            if len < 32 || c.user.check(args[0], len as u64, true).is_err() { SysResult::Ret(-14) }
            else {
                #[allow(unused_mut)]
                let mut buf = [0u8; 32 * 64];
                #[allow(unused_mut, unused_assignments)]
                let mut n = 0usize;
                #[cfg(target_os = "none")]
                { n = crate::runtime::proc_cpu_table(&mut buf[..len]); }
                SysResult::Ret(if c.user.write(args[0], &buf[..n * 32]).is_ok() { n as i64 } else { -14 })
            }
        }
        SYS_CPU_IDLE => {
            if c.user.check(args[0], 80, true).is_err() { SysResult::Ret(-14) }
            else {
                #[cfg(target_os = "none")]
                let w = crate::runtime::cidle::wire();
                #[cfg(not(target_os = "none"))]
                let w = [0u8; 80];
                SysResult::Ret(if c.user.write(args[0], &w).is_ok() { 0 } else { -14 })
            }
        }
        SYS_POWER_HINT => {
            // C25: ler é livre (os serviços dormem mais com a tela apagada); trocar só a interface (CAP_POWER)
            if args[0] == u64::MAX { SysResult::Ret(power_hint_get() as i64) }
            else if c.caps & CAP_POWER == 0 { SysResult::Ret(crate::proc::tree::EACCES) }
            else if args[0] & !(crate::sched::energia::H_VALID as u64) != 0 { SysResult::Ret(crate::proc::tree::EINVAL) }
            else { SysResult::Ret(power_hint_set(args[0] as u32) as i64) }
        }
        SYS_ENERGY => {
            if c.user.check(args[0], 64, true).is_err() { SysResult::Ret(-14) }
            else {
                #[cfg(target_os = "none")]
                let w = crate::runtime::energy::wire();
                #[cfg(not(target_os = "none"))]
                let w = { let mut w = [0u8; 64]; w[0..4].copy_from_slice(&power_hint_get().to_le_bytes()); w };
                SysResult::Ret(if c.user.write(args[0], &w).is_ok() { 0 } else { -14 })
            }
        }
        SYS_CPU_STATS => {
            if c.user.check(args[0], 128, true).is_err() { SysResult::Ret(-14) }
            else {
                let wire = cpu_stats_wire();
                SysResult::Ret(if c.user.write(args[0], &wire).is_ok() { 0 } else { -14 })
            }
        }
        SYS_BOOT_EFI_MMAP_AUDIT => {
            if c.caps & CAP_BOOTMAP == 0 { SysResult::Ret(crate::platform::pci::EACCES) }
            else if c.user.check(args[0], 64, true).is_err() { SysResult::Ret(-14) }
            else {
                let a = crate::boot::bootmap::efi_audit();
                let mut wire = [0u8; 64];
                for (i, v) in [a.tags, a.boot_services_tags, a.descriptor_size, a.descriptor_version, a.descriptors, a.trailing_bytes, a.malformed_tags, a.intersecting, a.first_intersection_type].iter().enumerate() {
                    wire[i*4..i*4+4].copy_from_slice(&v.to_le_bytes());
                }
                wire[40..48].copy_from_slice(&a.first_intersection_start.to_le_bytes());
                wire[48..56].copy_from_slice(&a.first_intersection_end.to_le_bytes());
                wire[56..64].copy_from_slice(&a.first_intersection_attributes.to_le_bytes());
                SysResult::Ret(if c.user.write(args[0], &wire).is_ok() { 0 } else { -14 })
            }
        }
        SYS_BOOT_MMAP_UNKNOWN => {
            if c.caps & CAP_BOOTMAP == 0 { SysResult::Ret(crate::platform::pci::EACCES) }
            else if c.user.check(args[1], 32, true).is_err() { SysResult::Ret(-14) }
            else if let Ok(index) = usize::try_from(args[0]) {
                if let Some(e) = crate::boot::bootmap::unknown_get(index) {
                    let mut wire = [0u8; 32];
                    wire[0..4].copy_from_slice(&e.index.to_le_bytes());
                    wire[4..8].copy_from_slice(&e.kind.to_le_bytes());
                    wire[8..16].copy_from_slice(&e.base.to_le_bytes());
                    wire[16..24].copy_from_slice(&e.len.to_le_bytes());
                    wire[24..28].copy_from_slice(&e.reserved.to_le_bytes());
                    wire[28..32].copy_from_slice(&e.entry_size.to_le_bytes());
                    SysResult::Ret(if c.user.write(args[1], &wire).is_ok() { 0 } else { -14 })
                } else { SysResult::Ret(crate::platform::pci::ENODEV) }
            } else { SysResult::Ret(crate::platform::pci::EINVAL) }
        }
        SYS_BOOT_MMAP_ENTRY => {
            if c.caps & CAP_BOOTMAP == 0 { SysResult::Ret(crate::platform::pci::EACCES) }
            else if c.user.check(args[1], 24, true).is_err() { SysResult::Ret(-14) }
            else if let Ok(index) = usize::try_from(args[0]) {
                if let Some(e) = crate::boot::bootmap::get(index) {
                    let mut wire = [0u8; 24];
                    wire[0..8].copy_from_slice(&e.base.to_le_bytes());
                    wire[8..16].copy_from_slice(&e.len.to_le_bytes());
                    wire[16..20].copy_from_slice(&e.kind.to_le_bytes());
                    SysResult::Ret(if c.user.write(args[1], &wire).is_ok() { 0 } else { -14 })
                } else { SysResult::Ret(crate::platform::pci::ENODEV) }
            } else { SysResult::Ret(crate::platform::pci::EINVAL) }
        }
        SYS_BLK_INFO | SYS_BLK_IO | SYS_BOOT_INFO | SYS_MODULE_INFO | SYS_MODULE_READ => SysResult::Ret(sys_block(c, nr, args)),
        SYS_LAT_READ => {
            let mut b = [0u8; 4096];
            let n = c.dev.lat_read(&mut b[..(args[1] as usize).min(4096)], args[2]);
            SysResult::Ret(if c.user.write(args[0], &b[..n]).is_ok() { n as i64 } else { -14 })
        }
        SYS_PCI_FIND | SYS_PCI_CFG | SYS_MMIO_MAP | SYS_PCI_WAKE | SYS_PCI_ASPM_OFF | SYS_PCI_HDA_SNOOP | SYS_PCI_ENUM | SYS_PCI_COMMAND_AUDIT | SYS_ACPI_LIST | SYS_ACPI_READ | SYS_ACPI_MEM | SYS_ACPI_IO | SYS_ACPI_MMIO | SYS_VTD_READ | SYS_VTD_UNIT_READ => sys_pci(c, nr, args),
        SYS_DMA_ALLOC | SYS_SHM_ALLOC | SYS_PCI_BUSMASTER => sys_dma(c, nr, args),
        SYS_IRQ_ATTACH | SYS_IRQ_WAIT => sys_irq(c, nr, args),
        // C3.134: threads (sem capability: so mexem no proprio processo). A pilha e o ponto de entrada tem de estar na
        // janela do usuario; se nao forem memoria valida, a thread falha e o processo morre, como qualquer falta.
        SYS_THREAD_SPAWN => {
            let in_user = |v: u64| (crate::mem::uaccess::USER_BASE..crate::mem::uaccess::USER_END).contains(&v);
            if !in_user(args[0]) || !in_user(args[1].wrapping_sub(8)) || args[1] % 16 != 0 { SysResult::Ret(VfsError::InvalidArgument.to_ret()) }
            else { SysResult::Tree(TreeReq::Thread { rip: args[0], rsp: args[1], arg: args[2] }) }
        }
        SYS_THREAD_EXIT => SysResult::ThreadExit(args[0] as i64),
        SYS_THREAD_JOIN => match u32::try_from(args[0]) { Ok(t) if t != 0 => SysResult::ThreadJoin(t), _ => SysResult::Ret(ESRCH) },
        SYS_SLEEP_MS => if args[0] > MAX_SLEEP_MS { SysResult::Ret(VfsError::InvalidArgument.to_ret()) } else { SysResult::Sleep(args[0]) },
        _ => SysResult::Ret(dispatch_inner(c, nr, args).unwrap_or_else(|e| e.to_ret())),
    }
}

/// C25: a dica de energia (no kernel de verdade, `runtime::energy`; nos testes do host, uma variável).
#[cfg(target_os = "none")]
fn power_hint_get() -> u32 { crate::runtime::energy::hint() }
#[cfg(target_os = "none")]
fn power_hint_set(h: u32) -> u32 { crate::runtime::energy::set_hint(h) }
#[cfg(not(target_os = "none"))]
static HOST_HINT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
#[cfg(not(target_os = "none"))]
fn power_hint_get() -> u32 { HOST_HINT.load(core::sync::atomic::Ordering::Relaxed) }
#[cfg(not(target_os = "none"))]
fn power_hint_set(h: u32) -> u32 { HOST_HINT.swap(h, core::sync::atomic::Ordering::Relaxed) }

/// C22.9: retrato do processador para `SYS_CPU_STATS` (no host dos testes: zeros).
fn cpu_stats_wire() -> [u8; 128] {
    #[allow(unused_mut)]
    let mut w = [0u8; 128];
    #[cfg(target_os = "none")]
    {
        let s = crate::runtime::cpufreq::snapshot();
        w[0..4].copy_from_slice(&s.flags.to_le_bytes());
        w[4..8].copy_from_slice(&s.base_mhz.to_le_bytes());
        w[8..12].copy_from_slice(&s.max_mhz.to_le_bytes());
        w[12..16].copy_from_slice(&s.cur_mhz.to_le_bytes());
        w[16..24].copy_from_slice(&s.therm.to_le_bytes());
        w[24..32].copy_from_slice(&s.pkg_therm.to_le_bytes());
        w[32..40].copy_from_slice(&unsafe { core::arch::x86_64::_rdtsc() }.to_le_bytes());
        let n = crate::arch::x86_64::smp_hw::online().min(8);
        w[40..44].copy_from_slice(&(n as u32).to_le_bytes());
        w[44..48].copy_from_slice(&s.mode.to_le_bytes());
        for i in 0..8 { w[48 + i * 8..56 + i * 8].copy_from_slice(&crate::runtime::group::IDLE_TSC[i].load(core::sync::atomic::Ordering::Relaxed).to_le_bytes()); }
        w[112..120].copy_from_slice(&s.request.to_le_bytes());
        w[120..124].copy_from_slice(&crate::arch::x86_64::smp_hw::SMP_STATUS.load(core::sync::atomic::Ordering::Relaxed).to_le_bytes());
        // C22.9: a APIC local: notas (religada, página refeita sem cache, motivo da falha) e o IA32_APIC_BASE lido
        w[124..126].copy_from_slice(&(crate::arch::x86_64::smp_hw::LAPIC_NOTES.load(core::sync::atomic::Ordering::Relaxed) as u16).to_le_bytes());
        w[126..128].copy_from_slice(&(((crate::arch::x86_64::smp_hw::LAPIC_BASE_SEEN.load(core::sync::atomic::Ordering::Relaxed) >> 8) & 0xFFFF) as u16).to_le_bytes());
    }
    w
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::fs::nextfs::{testdisk::MemDisk, NextFs};
    use crate::mem::paging::testmem::Arena;
    use crate::mem::paging::{destroy_user_space, PhysMem, PRESENT, WRITE};
    use crate::proc::task::{build_address_space, Process, USER_CODE, USER_DATA, USER_STACK_TOP};
    use crate::mem::uaccess::{UserSpace, USER_BASE, USER_END};
    use crate::fs::vfs::ramfs::RamFs;
    use crate::fs::vfs::{O_CREATE, O_READ, O_WRITE};

    struct Sink(std::vec::Vec<u8>);
    impl Console for Sink { fn write(&mut self, b: &[u8]) { self.0.extend_from_slice(b); } }

    /// Dispositivos simulados: framebuffer fixo, fila de eventos e relogio manual.
    struct FakeDev { fb: Option<FbDesc>, events: std::collections::VecDeque<Event>, now: u64, wall: Option<u64>, io_log: std::vec::Vec<(u16, u8, u32, bool)>, pci: std::collections::HashMap<(u16, u16), u32> }
    impl crate::platform::pci::PciCfg for FakeDev {
        fn cfg_read(&mut self, bdf: u16, off: u16) -> u32 { self.pci.get(&(bdf, off)).copied().unwrap_or(if off == 0 { 0xFFFF_FFFF } else { 0 }) }
        fn cfg_write(&mut self, bdf: u16, off: u16, v: u32) { self.pci.insert((bdf, off), v); }
    }
    impl Devices for FakeDev {
        fn fb(&self) -> Option<FbDesc> { self.fb }
        fn poll_input(&mut self, out: &mut [Event]) -> usize {
            let mut n = 0;
            while n < out.len() { match self.events.pop_front() { Some(e) => { out[n] = e; n += 1; } None => break } }
            n
        }
        fn now_ms(&self) -> u64 { self.now }
        fn wall_time(&self) -> Option<u64> { self.wall }
        fn io_in(&mut self, port: u16, width: u8) -> u32 { self.io_log.push((port, width, 0, false)); if width == 2 { 0xBEEF } else { 0x50 } }
        fn io_out(&mut self, port: u16, width: u8, value: u32) { self.io_log.push((port, width, value, true)); }
    }

    struct Env { mem: Arena, kroot: u64, ipc: Ipc, dev: FakeDev }
    impl Env {
        fn new() -> Self {
            let mut mem = Arena::new(256);
            let kroot = mem.alloc_frame().unwrap();
            let pdpt = mem.alloc_frame().unwrap();
            mem.table_write(kroot, 0, pdpt | PRESENT | WRITE);
            let fb = FbDesc { addr: crate::proc::image::FB_BASE, width: 1024, height: 768, pitch: 4096, bpp: 32, red_pos: 16, green_pos: 8, blue_pos: 0, flags: 0 };
            Env { mem, kroot, ipc: Ipc::new(), dev: FakeDev { fb: Some(fb), events: Default::default(), now: 1234, wall: Some(1_793_795_415), io_log: Default::default(), pci: Default::default() } }
        }
        fn spawn(&mut self, pid: u32) -> Process {
            let root = build_address_space(&mut self.mem, self.kroot, &[0xCC; 64]).unwrap();
            Process::new(pid, "t", root)
        }
        /// Processo com endpoint IPC proprio, registrado no broker do teste.
        fn spawn_ipc(&mut self, pid: u32, id: u32, caps: u32, mask: u32) -> Process {
            let mut p = self.spawn(pid);
            p.ipc_id = id; p.caps = caps; p.send_mask = mask;
            self.ipc.register(id).unwrap();
            p
        }
    }

    /// Roda uma syscall como `p`, com memoria de usuario real (tabelas de paginas).
    fn sys(env: &mut Env, vfs: &mut Vfs, p: &mut Process, con: &mut Sink, nr: u64, a: [u64; 6]) -> SysResult {
        let mut us = UserSpace::new(&mut env.mem, p.root);
        let mut ctx = SysCtx { vfs: vfs as *mut _, fds: &mut p.fds, pid: p.pid, user: &mut us, console: con,
            ipc: &env.ipc, ipc_id: p.ipc_id, caps: p.caps, send_mask: p.send_mask, dev: &mut env.dev };
        dispatch(&mut ctx, nr, a)
    }
    fn ret(r: SysResult) -> i64 {
        match r { SysResult::Ret(v) => v, SysResult::Exit(_) => panic!("exit inesperado"), SysResult::Block => panic!("bloqueio inesperado"), SysResult::Sleep(_) => panic!("sleep inesperado"), SysResult::Tree(_) => panic!("pedido de arvore inesperado"), SysResult::Power(_) => panic!("power inesperado"), SysResult::DrvWait { .. } => panic!("drv_wait inesperado"), SysResult::MmioMap { .. } => panic!("mmio_map inesperado"), SysResult::DmaAlloc { .. } => panic!("dma inesperado"), SysResult::ShmAlloc { .. } => panic!("shm inesperado"), SysResult::AppSurfaceAlloc { .. } => panic!("app surface inesperada"), SysResult::AppSurfaceValidate { .. } => panic!("validacao de surface inesperada"), SysResult::AppSurfaceRelease { .. } => panic!("liberacao de surface inesperada"), SysResult::Busmaster { .. } => panic!("busmaster inesperado"), SysResult::IrqAttach { .. } | SysResult::IrqWait { .. } => panic!("irq inesperado"), SysResult::ThreadExit(_) | SysResult::ThreadJoin(_) => panic!("thread inesperada") }
    }
    fn put(env: &mut Env, p: &Process, addr: u64, data: &[u8]) {
        UserSpace::new(&mut env.mem, p.root).write(addr, data).unwrap();
    }
    fn get(env: &mut Env, p: &Process, addr: u64, n: usize) -> std::vec::Vec<u8> {
        let mut v = std::vec![0u8; n];
        UserSpace::new(&mut env.mem, p.root).read(addr, &mut v).unwrap();
        v
    }
    const E_FAULT: i64 = -14;

    #[test]
    fn file_roundtrip_through_user_pointers() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        let mut p = env.spawn(1);
        let mut con = Sink(std::vec![]);
        let (path, buf) = (USER_DATA, USER_DATA + 256);
        put(&mut env, &p, path, b"/hello.txt");
        let fd = ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_OPEN, [path, 10, (O_WRITE | O_CREATE) as u64, 0, 0, 0]));
        assert_eq!(fd, 3);
        put(&mut env, &p, buf, b"ola mundo");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WRITE, [3, buf, 9, 0, 0, 0])), 9);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_CLOSE, [3, 0, 0, 0, 0, 0])), 0);
        let fd = ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_OPEN, [path, 10, O_READ as u64, 0, 0, 0]));
        assert_eq!(fd, 3);
        let out = USER_DATA + 1024;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_READ, [3, out, 100, 0, 0, 0])), 9);
        assert_eq!(get(&mut env, &p, out, 9), b"ola mundo");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_READ, [3, out, 100, 0, 0, 0])), 0); // EOF
        // lseek + stat + fstat
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_LSEEK, [3, 4, 0, 0, 0, 0])), 4);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_READ, [3, out, 3, 0, 0, 0])), 3);
        assert_eq!(get(&mut env, &p, out, 3), b"mun");
        let st = USER_DATA + 2048;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_STAT, [path, 10, st, 0, 0, 0])), 0);
        let raw = get(&mut env, &p, st, 16);
        assert_eq!((u32::from_le_bytes(raw[4..8].try_into().unwrap()), u64::from_le_bytes(raw[8..16].try_into().unwrap())), (1, 9));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_FSTAT, [3, st, 0, 0, 0, 0])), 0);
        // console
        put(&mut env, &p, buf, b"saida");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WRITE, [1, buf, 5, 0, 0, 0])), 5);
        assert_eq!(con.0, b"saida");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WRITE, [0, buf, 5, 0, 0, 0])), -9);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_GETPID, [0; 6])), 1);
    }

    #[test]
    fn hostile_pointers_fail_with_efault_and_no_side_effects() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        let mut p = env.spawn(1);
        let mut con = Sink(std::vec![]);
        let flags = (O_WRITE | O_CREATE) as u64;
        let ok_path = USER_DATA;
        put(&mut env, &p, ok_path, b"/novo");

        let bad_ptrs: [(&str, u64); 7] = [
            ("kernel baixo", 0x10_0000),
            ("null", 0),
            ("kernel alto", 0xffff_8000_0000_0000),
            ("nao canonico", 0x0001_0000_0000_0000),
            ("abaixo da janela", USER_BASE - 1),
            ("nao mapeado na janela", USER_BASE + 0x1000),
            ("fim da janela", USER_END),
        ];
        for (name, ptr) in bad_ptrs {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_OPEN, [ptr, 5, flags, 0, 0, 0])), E_FAULT, "open {name}");
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WRITE, [1, ptr, 4, 0, 0, 0])), E_FAULT, "write {name}");
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_STAT, [ok_path, 5, ptr, 0, 0, 0])), E_FAULT, "stat-out {name}");
        }
        // overflow de ptr+len e comprimentos gigantes
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WRITE, [1, USER_DATA, u64::MAX, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WRITE, [1, u64::MAX - 1, 8, 0, 0, 0])), E_FAULT);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WRITE, [1, USER_END - 1, 2, 0, 0, 0])), E_FAULT);
        // buffer que comeca valido e cruza para pagina nao mapeada: falha inteira, nada escrito
        let end_of_data = USER_DATA + 2 * 4096 - 4;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WRITE, [1, end_of_data, 16, 0, 0, 0])), E_FAULT);
        assert!(con.0.is_empty(), "nenhum byte pode vazar para o console em falha");
        // read() em pagina somente-leitura (codigo) e em pagina de guarda da pilha
        let fd = ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_OPEN, [ok_path, 5, flags | O_READ as u64, 0, 0, 0]));
        assert_eq!(fd, 3);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_READ, [3, USER_CODE, 4, 0, 0, 0])), E_FAULT);
        let guard = USER_STACK_TOP - 5 * 4096;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_READ, [3, guard, 4, 0, 0, 0])), E_FAULT);
        // path com comprimento invalido
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_OPEN, [ok_path, 0, flags, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_OPEN, [ok_path, 100_000, flags, 0, 0, 0])), -36);
        // Nenhuma chamada hostil criou arquivos: a raiz so tem o "/novo" do unico open valido.
        let mut ents = [DirEntry::EMPTY; 8];
        assert_eq!(vfs.readdir("/", 0, &mut ents), Ok(1));
        assert_eq!(ents[0].name(), "novo");
        // readdir com buffer de saida invalido nao executa
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_READDIR, [USER_DATA, 5, 0x10_0000, 0, 4, 0])), E_FAULT);
    }

    #[test]
    fn invalid_arguments_and_unknown_syscalls() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        let mut p = env.spawn(7);
        let mut con = Sink(std::vec![]);
        put(&mut env, &p, USER_DATA, b"/x");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, 0, [0; 6])), ENOSYS);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, 9999, [0; 6])), ENOSYS);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_OPEN, [USER_DATA, 2, 0, 0, 0, 0])), -22); // sem O_READ/O_WRITE
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_OPEN, [USER_DATA, 2, 1 << 40, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_CLOSE, [0, 0, 0, 0, 0, 0])), -9);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_CLOSE, [1 << 32, 0, 0, 0, 0, 0])), -9);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_READ, [77, USER_DATA, 1, 0, 0, 0])), -9);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_READ, [0, USER_DATA, 8, 0, 0, 0])), 0); // stdin = EOF
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_STAT, [USER_DATA, 2, USER_DATA + 64, 0, 0, 0])), -2);
        match sys(&mut env, &mut vfs, &mut p, &mut con, SYS_EXIT, [0x1ff, 0, 0, 0, 0, 0]) {
            SysResult::Exit(c) => assert_eq!(c, 0xff),
            _ => panic!(),
        }
    }

    #[test]
    fn directories_and_readdir_via_syscalls_across_mounts() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut ram = RamFs::new();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        vfs.mkdir("/tmp").unwrap();
        vfs.mount("/tmp", &mut ram).unwrap();
        let mut p = env.spawn(1);
        let mut con = Sink(std::vec![]);
        let mut call = |env: &mut Env, vfs: &mut Vfs, p: &mut Process, nr, path: &str, extra: [u64; 3]| {
            put(env, p, USER_DATA, path.as_bytes());
            ret(sys(env, vfs, p, &mut con, nr, [USER_DATA, path.len() as u64, extra[0], extra[1], extra[2], 0]))
        };
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_MKDIR, "/projeto", [0; 3]), 0);
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_MKDIR, "/projeto", [0; 3]), -17);
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_MKDIR, "/tmp/sub", [0; 3]), 0);
        let fd = call(&mut env, &mut vfs, &mut p, SYS_OPEN, "/projeto/a.txt", [(O_WRITE | O_CREATE) as u64, 0, 0]);
        assert_eq!(fd, 3);
        let out = USER_DATA + 4096;
        let n = call(&mut env, &mut vfs, &mut p, SYS_READDIR, "/projeto", [out, 0, 8]);
        assert_eq!(n, 1);
        let e = get(&mut env, &p, out, 64);
        assert_eq!((e[4], e[5], &e[8..13]), (1, 5, &b"a.txt"[..]));
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_RMDIR, "/projeto", [0; 3]), -39); // nao vazio
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_UNLINK, "/projeto", [0; 3]), -21); // e diretorio
        // arquivo ainda aberto (fd 3): apagar e recusado (EBUSY), senao o inode seria reaproveitado sob o descritor
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_UNLINK, "/projeto/a.txt", [0; 3]), -16);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut Sink(std::vec![]), SYS_CLOSE, [fd as u64, 0, 0, 0, 0, 0])), 0);
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_UNLINK, "/projeto/a.txt", [0; 3]), 0);
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_RMDIR, "/projeto", [0; 3]), 0);
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_RMDIR, "/tmp", [0; 3]), -16); // ponto de montagem
        assert_eq!(call(&mut env, &mut vfs, &mut p, SYS_READDIR, "/tmp", [out, 0, 8]), 1); // 'sub' no ramfs
    }

    #[test]
    fn two_processes_have_isolated_descriptors_and_memory() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        vfs.write_all_for_test();
        let mut a = env.spawn(1);
        let mut b = env.spawn(2);
        let mut con = Sink(std::vec![]);
        for p in [&a, &b] { put(&mut env, p, USER_DATA, b"/shared"); }
        let fa = ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_OPEN, [USER_DATA, 7, (O_READ) as u64, 0, 0, 0]));
        let fb = ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_OPEN, [USER_DATA, 7, (O_READ) as u64, 0, 0, 0]));
        assert_eq!((fa, fb), (3, 3)); // mesmo numero, tabelas diferentes
        let out = USER_DATA + 512;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_READ, [3, out, 5, 0, 0, 0])), 5);
        // offset de B nao se moveu
        assert_eq!(b.fds.get(3).unwrap().offset, 0);
        assert_eq!(a.fds.get(3).unwrap().offset, 5);
        // A abre mais um; B nao o enxerga
        let fa2 = ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_OPEN, [USER_DATA, 7, O_READ as u64, 0, 0, 0]));
        assert_eq!(fa2, 4);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_READ, [4, out, 1, 0, 0, 0])), -9);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_CLOSE, [4, 0, 0, 0, 0, 0])), -9);
        // memoria: A le o que B escreveu no MESMO endereco virtual? Nao.
        put(&mut env, &a, USER_DATA + 2000, b"segredo-de-A");
        assert_ne!(get(&mut env, &b, USER_DATA + 2000, 12), b"segredo-de-A");
        // encerra A: seus descritores somem, os de B ficam; montagem tem 1 ref (a de B)
        vfs.close_all(&mut a.fds);
        assert_eq!(a.fds.open_count(), 0);
        assert_eq!(b.fds.open_count(), 1);
        assert_eq!(vfs.mount_refs("/"), Some(1));
        destroy_user_space(&mut env.mem, a.root);
    }

    // ------------------------------------------------------------------ IPC
    use crate::ipc::messages::{send_bit, MAX_PAYLOAD, QUEUE_CAPACITY};
    const E_ACCES: i64 = -13;

    fn ipc_pair(env: &mut Env) -> (Process, Process) {
        // a: endpoint 2 (Shell), so pode falar com 1; b: endpoint 1 (Root Manager), so com 2.
        let a = env.spawn_ipc(10, 2, CAP_IPC, send_bit(1));
        let b = env.spawn_ipc(11, 1, CAP_IPC, send_bit(2));
        (a, b)
    }

    #[test]
    fn ipc_roundtrip_stamps_the_sender_and_uses_the_abi_layout() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let (mut a, mut b) = ipc_pair(&mut env);
        put(&mut env, &a, USER_DATA, b"ola");
        // o usuario tenta "forjar" o remetente colocando outro id no buffer: irrelevante
        put(&mut env, &a, USER_DATA + 64, &[1, 0, 0, 0]);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_SEND, [1, 7, USER_DATA, 3, 0, 0])), 0);
        let out = USER_DATA + 512;
        put(&mut env, &b, out, &[0xEE; 72]); // lixo previo no buffer de destino
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RECV, [out, 0, 0, 0, 0, 0])), 3);
        let w = get(&mut env, &b, out, 72);
        assert_eq!(u32::from_le_bytes(w[0..4].try_into().unwrap()), 2, "from = endpoint de A, carimbado pelo kernel");
        assert_eq!(u16::from_le_bytes(w[4..6].try_into().unwrap()), 7);
        assert_eq!(w[6], 3);
        assert_eq!(&w[8..11], b"ola");
        assert!(w[11..].iter().all(|&x| x == 0), "bytes alem do payload sao zerados, sem vazar lixo");
        // resposta no sentido contrario
        put(&mut env, &b, USER_DATA, b"ok");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_SEND, [2, 2, USER_DATA, 2, 0, 0])), 0);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_RECV, [USER_DATA + 1024, 0, 0, 0, 0, 0])), 2);
    }

    #[test]
    fn recv_blocks_when_empty_unless_nowait() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let (_a, mut b) = ipc_pair(&mut env);
        let out = USER_DATA + 512;
        assert!(matches!(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RECV, [out, 0, 0, 0, 0, 0]), SysResult::Block));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RECV, [out, RECV_NOWAIT, 0, 0, 0, 0])), -11);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RECV, [out, 2, 0, 0, 0, 0])), -22, "flags desconhecidas");
    }

    /// C27: as syscalls das duas rodovias. O shell (2) pede ao Root Manager (1) pela ida esperando resposta; o RM lê só a
    /// ida e responde pela volta; o byte 7 diz a pista; bandeiras inválidas e esperar uma pista só são recusados.
    #[test]
    fn c27_rodovia_enviar_e_receber_pelas_pistas() {
        use fer_abi::rodovia::*;
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let (mut a, mut b) = ipc_pair(&mut env);
        put(&mut env, &a, USER_DATA, b"pede");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_RODOVIA_ENVIAR, [1, 7, USER_DATA, 4, P_VOLTA | P_QUER_RESPOSTA, 0])), -22, "pedido pela volta");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_RODOVIA_ENVIAR, [1, 7, USER_DATA, 4, 8, 0])), -22, "bandeira que não existe");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_RODOVIA_ENVIAR, [1, 7, USER_DATA, 4, P_QUER_RESPOSTA, 0])), 0);
        assert_eq!(env.ipc.lanes(2), Ok((0, 0, 1)), "o shell reservou um lugar na própria volta");
        let out = USER_DATA + 512;
        // o RM não tem nada na volta; na ida, o pedido
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RODOVIA_RECEBER, [out, R_NOWAIT | R_VOLTA, 0, 0, 0, 0])), -11);
        assert!(matches!(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RODOVIA_RECEBER, [out, R_VOLTA, 0, 0, 0, 0]), SysResult::Ret(-22)), "esperar só uma pista");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RODOVIA_RECEBER, [out, R_NOWAIT | R_IDA, 0, 0, 0, 0])), 4);
        let w = get(&mut env, &b, out, 72);
        assert_eq!((w[0], w[7] as u64), (2, P_QUER_RESPOSTA));
        // a resposta: a máscara do RM alcança o shell, mas mesmo uma máscara vazia passaria (a resposta é devida)
        put(&mut env, &b, USER_DATA, b"ok");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RODOVIA_ENVIAR, [2, 8, USER_DATA, 2, P_RESPOSTA, 0])), 0);
        assert_eq!(env.ipc.lanes(2), Ok((0, 1, 0)));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_RODOVIA_RECEBER, [out, 0, 0, 0, 0, 0])), 2);
        let w = get(&mut env, &a, out, 72);
        assert_eq!((w[0], w[7] as u64, &w[8..10]), (1, P_VOLTA | P_RESPOSTA, &b"ok"[..]));
        // vazio e esperando: bloqueia (o prazo, o runtime trata com `recv_wait`)
        assert!(matches!(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_RODOVIA_RECEBER, [out, 0, 5_000, 0, 0, 0]), SysResult::Block));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_RODOVIA_RECEBER, [out, 16, 0, 0, 0, 0])), -22);
        // o SYS_RECV de sempre continua: só RECV_NOWAIT; o byte 7 vem 0 para o SYS_SEND de sempre
        put(&mut env, &a, USER_DATA, b"x");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_SEND, [1, 1, USER_DATA, 1, 0, 0])), 0);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RECV, [out, RECV_NOWAIT, 0, 0, 0, 0])), 1);
        assert_eq!(get(&mut env, &b, out, 72)[7], 0);
    }

    /// C27: o prazo da espera é o da PRIMEIRA tentativa (a syscall é repetida a cada despertar).
    #[test]
    fn c27_prazo_da_espera_nao_estica_nos_despertares() {
        assert_eq!(recv_wait(0, 1000, 0), RecvWait::Block(0), "sem prazo");
        assert_eq!(recv_wait(0, 1000, 250_000), RecvWait::Block(1250));
        assert_eq!(recv_wait(0, 1000, 10), RecvWait::Block(1001), "menos de 1 ms vira 1 ms");
        assert_eq!(recv_wait(1250, 1200, 250_000), RecvWait::Block(1250), "acordou por outra coisa: o mesmo prazo");
        assert_eq!(recv_wait(1250, 1250, 250_000), RecvWait::TimedOut);
        assert_eq!(fer_abi::rodovia::ETIMEDOUT, -110);
    }

    #[test]
    fn recv_with_bad_pointer_does_not_consume_the_message() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let (mut a, mut b) = ipc_pair(&mut env);
        put(&mut env, &a, USER_DATA, b"x");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut a, &mut con, SYS_SEND, [1, 1, USER_DATA, 1, 0, 0])), 0);
        for bad in [0x10_0000u64, 0, USER_CODE /* somente leitura */, USER_DATA + 2 * 4096 - 8 /* cruza o fim */, u64::MAX - 3] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RECV, [bad, 0, 0, 0, 0, 0])), E_FAULT, "ptr {bad:#x}");
        }
        assert_eq!(env.ipc.pending(1), Ok(1), "a mensagem continua na fila");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut b, &mut con, SYS_RECV, [USER_DATA + 512, 0, 0, 0, 0, 0])), 1);
    }

    #[test]
    fn send_checks_permission_first_then_arguments() {
        let mut env = Env::new();
        let (mut a, _b) = ipc_pair(&mut env);
        let _c = env.spawn_ipc(12, 3, CAP_IPC, 0); // endpoint 3 existe, mas A nao pode enderecar
        put(&mut env, &a, USER_DATA, b"x");
        let send = |env: &mut Env, a: &mut Process, to: u64, kind: u64, ptr: u64, len: u64| {
            ret(sys(env, &mut Vfs::new(), a, &mut Sink(std::vec![]), SYS_SEND, [to, kind, ptr, len, 0, 0]))
        };
        // destino existente-mas-proibido e inexistente-e-proibido: MESMA resposta (nao vaza existencia)
        assert_eq!(send(&mut env, &mut a, 3, 1, USER_DATA, 1), E_ACCES);
        assert_eq!(send(&mut env, &mut a, 9, 1, USER_DATA, 1), E_ACCES);
        assert_eq!(send(&mut env, &mut a, 2, 1, USER_DATA, 1), E_ACCES, "nem para si mesmo");
        assert_eq!(send(&mut env, &mut a, 0, 1, USER_DATA, 1), E_ACCES);
        assert_eq!(send(&mut env, &mut a, 1 << 32 | 1, 1, USER_DATA, 1), E_ACCES, "truncar u64 para u32 nao burla a mascara");
        assert_eq!(send(&mut env, &mut a, u64::MAX, 1, USER_DATA, 1), E_ACCES);
        assert_eq!(env.ipc.pending(3), Ok(0));
        // destino permitido: validacoes de argumento
        assert_eq!(send(&mut env, &mut a, 1, 0x1_0000, USER_DATA, 1), -22, "kind > u16");
        assert_eq!(send(&mut env, &mut a, 1, 1, USER_DATA, MAX_PAYLOAD as u64 + 1), -90, "payload grande");
        assert_eq!(send(&mut env, &mut a, 1, 1, USER_DATA, u64::MAX), -90);
        assert_eq!(send(&mut env, &mut a, 1, 1, 0x10_0000, 4), E_FAULT, "payload no kernel");
        assert_eq!(send(&mut env, &mut a, 1, 1, USER_END - 2, 4), E_FAULT);
        assert_eq!(env.ipc.pending(1), Ok(0), "nenhum envio invalido enfileirou algo");
        assert_eq!(send(&mut env, &mut a, 1, 1, 0xdead_beef, 0), 0, "len 0 nao toca na memoria");
        assert_eq!(send(&mut env, &mut a, 1, 1, USER_DATA, MAX_PAYLOAD as u64), 0, "exatamente 64 bytes");
        for _ in 2..QUEUE_CAPACITY { assert_eq!(send(&mut env, &mut a, 1, 1, USER_DATA, 1), 0); }
        assert_eq!(send(&mut env, &mut a, 1, 1, USER_DATA, 1), -11, "fila cheia => EAGAIN, nao bloqueia");
        // destino permitido mas sem endpoint (processo ja morreu)
        env.ipc.unregister(1).unwrap();
        assert_eq!(send(&mut env, &mut a, 1, 1, USER_DATA, 1), -3);
    }

    #[test]
    fn spawn_and_revoke_need_cap_spawn_and_become_tree_requests() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        let mut con = Sink(std::vec![]);
        let mut plain = env.spawn(30);
        plain.caps = CAP_FS | CAP_IPC;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, SYS_SPAWN, [1, 1, 0, 0, 0, 0])), -13, "sem CAP_SPAWN");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, SYS_CAP_REVOKE, [5, 1, 0, 0, 0, 0])), -13);
        let mut boss = env.spawn(31);
        boss.caps = CAP_FS | CAP_SPAWN;
        match sys(&mut env, &mut vfs, &mut boss, &mut con, SYS_SPAWN, [7, 1, 2, 0, 0, 0]) {
            SysResult::Tree(r) => assert_eq!(r, TreeReq::Spawn { prog: 7, caps: 1, mask: 2 }),
            _ => panic!("spawn deveria virar pedido de arvore"),
        }
        match sys(&mut env, &mut vfs, &mut boss, &mut con, SYS_CAP_REVOKE, [9, 1, 0, 0, 0, 0]) {
            SysResult::Tree(r) => assert_eq!(r, TreeReq::Revoke { pid: 9, caps: 1 }),
            _ => panic!("revoke deveria virar pedido de arvore"),
        }
        for bad in [[1u64 << 32, 1, 0], [1, 1 << 32, 0], [1, 1, 1 << 32]] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut boss, &mut con, SYS_SPAWN, [bad[0], bad[1], bad[2], 0, 0, 0])), -22, "{bad:?}");
        }
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut boss, &mut con, SYS_CAPS, [0; 6])), (CAP_FS | CAP_SPAWN) as i64);
    }

    #[test]
    fn lite_dispatch_gives_exactly_what_the_full_dispatch_gives() {
        // C3.135: as syscalls atendidas sem a trava global devolvem o MESMO que o caminho completo, com os mesmos efeitos
        // (console, fila de IPC, eventos), passo a passo, em dois mundos identicos.
        use crate::proc::task::USER_DATA;
        fn show(r: SysResult) -> std::string::String {
            match r { SysResult::Ret(v) => std::format!("ret {v}"), SysResult::Block => "block".into(), _ => "outro".into() }
        }
        let worlds: std::vec::Vec<_> = (0..2).map(|_| {
            let mut env = Env::new();
            let a = env.spawn_ipc(50, 1, CAP_IPC | CAP_FB, 1 << 2);
            let b = env.spawn_ipc(51, 2, CAP_IPC | CAP_INPUT, 1 << 1);
            (env, a, b)
        }).collect();
        let mut worlds = worlds;
        for (env, a, _) in worlds.iter_mut() { put(env, a, USER_DATA, b"ola, mundo\n"); }
        let mut cons = [Sink(std::vec![]), Sink(std::vec![])];
        // (quem chama: 0 = A, 1 = B; numero; argumentos)
        let steps: &[(usize, u64, [u64; 6])] = &[
            (0, SYS_WRITE, [1, USER_DATA, 11, 0, 0, 0]),
            (0, SYS_WRITE, [2, 0x10, 4, 0, 0, 0]),                     // ponteiro fora do processo
            (0, SYS_SEND, [2, 7, USER_DATA, 5, 0, 0]),                 // A -> B permitido
            (0, SYS_SEND, [3, 7, USER_DATA, 5, 0, 0]),                 // destino fora da mascara
            (0, SYS_SEND, [2, 7, USER_DATA, (MAX_PAYLOAD + 1) as u64, 0, 0]),
            (1, SYS_RECV, [USER_DATA + 0x400, RECV_NOWAIT, 0, 0, 0, 0]), // B recebe
            (1, SYS_RECV, [USER_DATA + 0x400, RECV_NOWAIT, 0, 0, 0, 0]), // vazio: EAGAIN
            (1, SYS_RECV, [USER_DATA + 0x400, 0, 0, 0, 0, 0]),           // vazio e bloqueante: Block
            (1, SYS_RECV, [0x10, RECV_NOWAIT, 0, 0, 0, 0]),              // destino invalido
            (0, SYS_INPUT_POLL, [USER_DATA + 0x800, 4, 0, 0, 0, 0]),     // A sem CAP_INPUT
            (1, SYS_INPUT_POLL, [USER_DATA + 0x800, 4, 0, 0, 0, 0]),
            (1, SYS_INPUT_POLL, [USER_DATA + 0x800, 0, 0, 0, 0, 0]),
            (0, SYS_FB_INFO, [USER_DATA + 0xC00, 0, 0, 0, 0, 0]),
            (1, SYS_FB_INFO, [USER_DATA + 0xC00, 0, 0, 0, 0, 0]),        // B sem CAP_FB
            (0, SYS_TIME_MS, [0; 6]),
        ];
        let mut vfs_disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut vfs_disk).unwrap();
        for &(who, nr, args) in steps {
            let (full, lite) = worlds.split_at_mut(1);
            let (fe, fa, fb) = &mut full[0];
            let p = if who == 0 { fa } else { fb };
            let rf = show(sys(fe, &mut vfs, p, &mut cons[0], nr, args));
            let (le, la, lb) = &mut lite[0];
            let p = if who == 0 { la } else { lb };
            let mut us = UserSpace::new(&mut le.mem, p.root);
            let mut c = LiteCtx { user: &mut us, console: &mut cons[1], ipc: &le.ipc, ipc_id: p.ipc_id, caps: p.caps, send_mask: p.send_mask, dev: &mut le.dev };
            let rl = show(dispatch_lite(&mut c, nr, args).expect("syscall leve"));
            assert_eq!(rf, rl, "nr {nr} args {args:?}");
        }
        assert_eq!(cons[0].0, cons[1].0, "o console recebeu o mesmo");
        assert!(cons[0].0.starts_with(b"ola, mundo"));
        let (e0, _, b0) = &mut worlds[0];
        let m0 = get(e0, b0, USER_DATA + 0x400, 64);
        let (e1, _, b1) = &mut worlds[1];
        assert_eq!(m0, get(e1, b1, USER_DATA + 0x400, 64), "a mesma mensagem chegou");
        // o que nao e leve vai para o caminho completo
        let (e, a, _) = &mut worlds[1];
        let mut us = UserSpace::new(&mut e.mem, a.root);
        let mut sink = Sink(std::vec![]);
        let mut c = LiteCtx { user: &mut us, console: &mut sink, ipc: &e.ipc, ipc_id: a.ipc_id, caps: a.caps, send_mask: a.send_mask, dev: &mut e.dev };
        for nr in [SYS_WRITE, SYS_OPEN, SYS_SLEEP_MS, SYS_EXIT, SYS_SPAWN, SYS_THREAD_SPAWN, SYS_DMA_ALLOC] {
            let fd = if nr == SYS_WRITE { 3 } else { 0 };
            assert!(dispatch_lite(&mut c, nr, [fd, 0, 0, 0, 0, 0]).is_none(), "nr {nr}");
        }
    }

    #[test]
    fn thread_syscalls_validate_entry_stack_and_tid() {
        // C3.134: sem capability (so mexe no proprio processo), mas ponto de entrada e pilha precisam estar na janela do
        // usuario e a pilha alinhada em 16; tid 0 nao existe.
        use crate::mem::uaccess::{USER_BASE, USER_END};
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        let mut con = Sink(std::vec![]);
        let mut p = env.spawn(40);
        p.caps = 0;
        let (rip, rsp) = (USER_BASE + 0x1000, USER_BASE + 0x50_2000);
        match sys(&mut env, &mut vfs, &mut p, &mut con, SYS_THREAD_SPAWN, [rip, rsp, 7, 0, 0, 0]) {
            SysResult::Tree(r) => assert_eq!(r, TreeReq::Thread { rip, rsp, arg: 7 }),
            _ => panic!("thread_spawn deveria virar pedido ao escalonador"),
        }
        for (r, s) in [(0, rsp), (USER_END, rsp), (rip, rsp - 8), (rip, USER_BASE), (rip, 0), (rip, USER_END + 16)] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_THREAD_SPAWN, [r, s, 0, 0, 0, 0])), -22, "{r:#x} {s:#x}");
        }
        assert!(matches!(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_THREAD_EXIT, [3, 0, 0, 0, 0, 0]), SysResult::ThreadExit(3)));
        assert!(matches!(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_THREAD_JOIN, [9, 0, 0, 0, 0, 0]), SysResult::ThreadJoin(9)));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_THREAD_JOIN, [0; 6])), ESRCH);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_THREAD_JOIN, [1 << 32, 0, 0, 0, 0, 0])), ESRCH);
    }

    #[test]
    fn power_needs_cap_power_and_a_valid_operation() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        let mut con = Sink(std::vec![]);
        let mut plain = env.spawn(40);
        plain.caps = CAP_FS | CAP_IPC | CAP_SPAWN;
        for op in [0u64, 1, 2, 3] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, SYS_POWER, [op, 0, 0, 0, 0, 0])), -13, "sem CAP_POWER op {op}");
        }
        let mut boss = env.spawn(41);
        boss.caps = CAP_POWER;
        for op in [0u64, 3, 255, u64::MAX] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut boss, &mut con, SYS_POWER, [op, 0, 0, 0, 0, 0])), -22, "op invalida {op}");
        }
        assert!(matches!(sys(&mut env, &mut vfs, &mut boss, &mut con, SYS_POWER, [1, 0, 0, 0, 0, 0]), SysResult::Power(1)));
        assert!(matches!(sys(&mut env, &mut vfs, &mut boss, &mut con, SYS_POWER, [2, 0, 0, 0, 0, 0]), SysResult::Power(2)));
    }

    #[test]
    fn c25_dica_de_energia_le_qualquer_um_e_troca_so_a_interface() {
        use crate::sched::energia as en;
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut plain = env.spawn(42);
        plain.caps = CAP_FS | CAP_IPC;
        let off = en::encode(true, true, en::PROFILE_SAVER) as u64;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, SYS_POWER_HINT, [off, 0, 0, 0, 0, 0])), -13, "sem CAP_POWER não troca");
        let mut gui = env.spawn(43);
        gui.caps = CAP_POWER;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_POWER_HINT, [1 << 9, 0, 0, 0, 0, 0])), -22, "bit que não existe");
        let before = ret(sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_POWER_HINT, [off, 0, 0, 0, 0, 0]));
        assert!(before >= 0);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, SYS_POWER_HINT, [u64::MAX, 0, 0, 0, 0, 0])), off as i64, "o serviço lê a dica");
        let _ = sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_POWER_HINT, [before as u64, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn port_io_needs_cap_io_and_only_reaches_the_ata_ports() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut plain = env.spawn(50);
        plain.caps = CAP_FS | CAP_IPC | CAP_SPAWN | CAP_POWER | CAP_FB | CAP_INPUT;
        for (nr, a) in [(SYS_IO_IN, [0x1F7, 1, 0, 0, 0, 0]), (SYS_IO_OUT, [0x1F6, 1, 0xE0, 0, 0, 0]), (SYS_IO_INS, [0x1F0, USER_DATA, 256, 0, 0, 0]), (SYS_IO_OUTS, [0x1F0, USER_DATA, 256, 0, 0, 0])] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, nr, a)), -13, "sem CAP_IO nr {nr}");
        }
        assert!(env.dev.io_log.is_empty(), "sem CAP_IO nada chega ao hardware");
        let mut drv = env.spawn(51);
        drv.caps = CAP_IO;
        // portas da lista: ok
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_IN, [0x1F7, 1, 0, 0, 0, 0])), 0x50);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_IN, [0x1F0, 2, 0, 0, 0, 0])), 0xBEEF);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_OUT, [0x3F6, 1, 2, 0, 0, 0])), 0);
        let n = env.dev.io_log.len();
        // fora da lista: teclado, PIC, PCI, VGA, disco secundario, 0x1F8, larguras erradas
        for (port, w) in [(0x60u64, 1u64), (0x64, 1), (0x20, 1), (0xCF8, 4), (0x3C0, 1), (0x170, 1), (0x1F8, 1), (0x3F7, 1), (0x1F1, 2), (0x1F7, 2), (0x1F0, 4), (0x1F0, 0), (0xFFFF_0000_0000_1F7, 1)] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_IN, [port, w, 0, 0, 0, 0])), -13, "in {port:#x}/{w}");
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_OUT, [port, w, 0, 0, 0, 0])), -13, "out {port:#x}/{w}");
        }
        assert_eq!(env.dev.io_log.len(), n, "negadas = nenhuma E/S real");
        // blocos: so a porta de dados; tamanho 1..=256; buffer validado antes de tocar o hardware
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_INS, [0x1F7, USER_DATA, 256, 0, 0, 0])), -13);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_INS, [0x1F0, USER_DATA, 0, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_INS, [0x1F0, USER_DATA, 257, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_INS, [0x1F0, 0x1000, 256, 0, 0, 0])), E_FAULT);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_OUTS, [0x1F0, 0x1000, 256, 0, 0, 0])), E_FAULT);
        assert_eq!(env.dev.io_log.len(), n, "ponteiro invalido: hardware intocado");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_INS, [0x1F0, USER_DATA, 256, 0, 0, 0])), 0);
        assert_eq!(get(&mut env, &drv, USER_DATA, 4), [0xEF, 0xBE, 0xEF, 0xBE]);
        assert_eq!(env.dev.io_log.len(), n + 256);
        put(&mut env, &drv, USER_DATA, &[1, 2, 3, 4]);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_IO_OUTS, [0x1F0, USER_DATA, 2, 0, 0, 0])), 0);
        assert_eq!(&env.dev.io_log[n + 256..], &[(0x1F0, 2, 0x0201, true), (0x1F0, 2, 0x0403, true)]);
    }

    #[test]
    fn c19_disk_controllers_by_class_only_for_the_disk_driver() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let nvme = crate::platform::pci::bdf(1, 0, 0);
        env.dev.pci.insert((nvme, 0), 0x0116_1179); // Toshiba BG3 (fora da lista: entra pela classe)
        env.dev.pci.insert((nvme, 0x08), 0x0108_0200);
        let mut gui = env.spawn(1);
        gui.caps = CAP_PCI | CAP_DMA; // a interface tem as duas (Wi-Fi), mas nao CAP_DISKHW
        let mut disk = env.spawn(2);
        disk.caps = CAP_IO | CAP_PCI | CAP_DMA | CAP_DISKHW;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_PCI_BUSMASTER, [nvme as u64, 1, 0, 0, 0, 0])), -13);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_MMIO_MAP, [nvme as u64, 0, 0, 0, 0, 0])), -13);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_PCI_WAKE, [nvme as u64, 0, 0, 0, 0, 0])), -13);
        assert!(matches!(sys(&mut env, &mut vfs, &mut disk, &mut con, SYS_PCI_BUSMASTER, [nvme as u64, 1, 0, 0, 0, 0]), SysResult::Busmaster { on: true, .. }));
        assert!(matches!(sys(&mut env, &mut vfs, &mut disk, &mut con, SYS_MMIO_MAP, [nvme as u64, 0, 0, 0, 0, 0]), SysResult::MmioMap { bar: 0, .. }));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut disk, &mut con, SYS_MMIO_MAP, [nvme as u64, 2, 0, 0, 0, 0])), -13, "so a BAR0");
        // leitura da configuracao (o Instalador lista o controlador) continua liberada
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_PCI_CFG, [nvme as u64, 8, 0, 0, 0, 0])), 0x0108_0200);
        assert_eq!(crate::proc::tree::CAP_MASK & CAP_DISKHW, 0, "nenhum spawn delega CAP_DISKHW");
    }

    #[test]
    fn dma_syscalls_need_cap_dma_and_only_reach_dma_devices() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut pci_only = env.spawn(1);
        pci_only.caps = CAP_PCI;
        let mut nic = env.spawn(2);
        nic.caps = CAP_PCI | CAP_DMA;
        let e1000 = crate::platform::pci::bdf(0, 3, 0);
        env.dev.pci.insert((e1000, 0), 0x100E_8086);
        let vga = crate::platform::pci::bdf(0, 2, 0);
        env.dev.pci.insert((vga, 0), 0x1111_1234);
        for (nr, a) in [(SYS_DMA_ALLOC, [1, 0, 0, 0, 0, 0]), (SYS_PCI_BUSMASTER, [e1000 as u64, 1, 0, 0, 0, 0])] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut pci_only, &mut con, nr, a)), -13, "CAP_PCI nao basta, nr {nr}");
        }
        assert!(matches!(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_PCI_BUSMASTER, [e1000 as u64, 1, 0, 0, 0, 0]), SysResult::Busmaster { bdf, on: true } if bdf == e1000));
        assert!(matches!(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_PCI_BUSMASTER, [e1000 as u64, 0, 0, 0, 0, 0]), SysResult::Busmaster { on: false, .. }));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_PCI_BUSMASTER, [vga as u64, 1, 0, 0, 0, 0])), -13, "VGA nao tem DMA");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_PCI_BUSMASTER, [e1000 as u64, 2, 0, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_PCI_BUSMASTER, [crate::platform::pci::bdf(0, 9, 0) as u64, 1, 0, 0, 0, 0])), -19);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_DMA_ALLOC, [1, 0x10, 0, 0, 0, 0])), -22, "ponteiro de saida invalido");
        // C3.126: memoria compartilhada com o pai: mesma regra de capability e de ponteiro do dma_alloc
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut pci_only, &mut con, SYS_SHM_ALLOC, [4, 0, 0, 0, 0, 0])), -13, "shm exige CAP_DMA");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_SHM_ALLOC, [4, 0x10, 0, 0, 0, 0])), -22, "shm: ponteiro de saida invalido");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_SHM_ALLOC, [u64::MAX, 0, 0, 0, 0, 0])), -22, "shm: paginas fora de u32");
        // C3.130: interrupcao de dispositivo: CAP_PCI e CAP_DMA juntos, so dispositivo da lista, prazo com teto
        for nr in [SYS_IRQ_ATTACH, SYS_IRQ_WAIT] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut pci_only, &mut con, nr, [1, 0, 0, 0, 0, 0])), -13, "irq sem CAP_DMA, nr {nr}");
        }
        assert!(matches!(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_IRQ_ATTACH, [e1000 as u64, 0, 0, 0, 0, 0]), SysResult::IrqAttach { bdf } if bdf == e1000));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_IRQ_ATTACH, [crate::platform::pci::bdf(0, 9, 0) as u64, 0, 0, 0, 0, 0])), -19, "dispositivo ausente");
        assert!(matches!(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_IRQ_WAIT, [5, 0, 0, 0, 0, 0]), SysResult::IrqWait { ms: 5 }));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut nic, &mut con, SYS_IRQ_WAIT, [1001, 0, 0, 0, 0, 0])), -22, "prazo acima de 1 s");
    }

    #[test]
    fn pci_syscalls_need_cap_pci_and_only_reach_listed_devices_and_bars() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut plain = env.spawn(1);
        let mut drv = env.spawn(2);
        drv.caps = CAP_PCI;
        let vga = crate::platform::pci::bdf(0, 2, 0);
        env.dev.pci.insert((vga, 0), 0x1111_1234);          // 1234:1111
        let other = crate::platform::pci::bdf(0, 3, 0);
        env.dev.pci.insert((other, 0), 0x1234_10DE);        // fora da lista
        env.dev.pci.insert((vga, 0x40), 0xCAFE_F00D);
        // sem CAP_PCI nada funciona, nem revela se o dispositivo existe
        for (nr, a) in [(SYS_PCI_FIND, [0x1234, 0x1111, 0, 0, 0, 0]), (SYS_PCI_CFG, [vga as u64, 0, 0, 0, 0, 0]), (SYS_MMIO_MAP, [vga as u64, 2, 0, 0, 0, 0])] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, nr, a)), -13, "sem CAP_PCI nr {nr}");
        }
        // find
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_FIND, [0x1234, 0x1111, 0, 0, 0, 0])), vga as i64);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_FIND, [0x1234, 0x1111, 1, 0, 0, 0])), -19, "so ha um");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_FIND, [0x10DE, 0x1234, 0, 0, 0, 0])), -13, "fora da lista = EACCES, mesmo existindo");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_FIND, [0x1_0000, 0x1111, 0, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_FIND, [0x1234, 0x1111, 8, 0, 0, 0])), -22);
        // cfg: so leitura, alinhada, dentro de 256 bytes, so de dispositivo da lista
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_CFG, [vga as u64, 0x40, 0, 0, 0, 0])), 0xCAFE_F00D);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_CFG, [vga as u64, 0x41, 0, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_CFG, [vga as u64, 256, 0, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_CFG, [other as u64, 0, 0, 0, 0, 0])), -13);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_CFG, [crate::platform::pci::bdf(0, 9, 0) as u64, 0, 0, 0, 0, 0])), -19);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_PCI_CFG, [0x1_0000, 0, 0, 0, 0, 0])), -22);
        let writes0 = env.dev.pci.len();
        // mmio_map: so as BARs da lista (a 0 do VGA e o framebuffer do kernel)
        assert_eq!(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_MMIO_MAP, [vga as u64, 2, 0, 0, 0, 0]).is_mmio(vga, 2), true);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_MMIO_MAP, [vga as u64, 0, 0, 0, 0, 0])), -13);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_MMIO_MAP, [vga as u64, 6, 0, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_MMIO_MAP, [other as u64, 0, 0, 0, 0, 0])), -13);
        assert_eq!(env.dev.pci.len(), writes0, "o despacho nunca escreve na configuracao PCI");
    }
    #[test]
    fn pci_command_audit_reads_only_fixed_command_for_unlisted_present_devices() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut plain = env.spawn(1);
        let mut diag = env.spawn(2);
        diag.caps = CAP_PCI;
        let qca = crate::platform::pci::bdf(1, 0, 0);
        let unknown = crate::platform::pci::bdf(0, 4, 0);
        env.dev.pci.insert((qca, 0), 0x003E_168C);
        env.dev.pci.insert((qca, 4), 0x0002);
        env.dev.pci.insert((unknown, 0), 0x9D31_8086);
        env.dev.pci.insert((unknown, 4), 0x0007);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, SYS_PCI_COMMAND_AUDIT, [qca as u64, 0, 0, 0, 0, 0])), -13, "exige CAP_PCI");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut diag, &mut con, SYS_PCI_COMMAND_AUDIT, [qca as u64, 0, 0, 0, 0, 0])), 0x0002, "QCA continua com bus-master desligado");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut diag, &mut con, SYS_PCI_COMMAND_AUDIT, [unknown as u64, 0, 0, 0, 0, 0])), 0x0007, "COMMAND fixo legível sem abrir offsets arbitrários");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut diag, &mut con, SYS_PCI_COMMAND_AUDIT, [crate::platform::pci::bdf(0, 9, 0) as u64, 0, 0, 0, 0, 0])), -19, "função ausente");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut diag, &mut con, SYS_PCI_COMMAND_AUDIT, [0x1_0000, 0, 0, 0, 0, 0])), -22, "BDF fora do formato");
        assert_eq!(env.dev.pci.get(&(unknown, 4)), Some(&0x0007), "nenhuma escrita PCI");
    }

    impl SysResult { fn is_mmio(&self, b: u16, n: u8) -> bool { matches!(self, SysResult::MmioMap { bdf, bar } if *bdf == b && *bar == n) } }

    #[test]
    fn drv_wait_needs_cap_io_and_file_calls_are_classified() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut plain = env.spawn(52);
        plain.caps = CAP_FS | CAP_IPC;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut plain, &mut con, SYS_DRV_WAIT, [0, USER_DATA, 0, 0, 0, 0])), -13);
        let mut drv = env.spawn(53);
        drv.caps = CAP_IO;
        assert!(matches!(sys(&mut env, &mut vfs, &mut drv, &mut con, SYS_DRV_WAIT, [7, USER_DATA, 0, 0, 0, 0]), SysResult::DrvWait { status: 7, buf: USER_DATA }));
        for nr in [SYS_WRITE, SYS_READ, SYS_OPEN, SYS_CLOSE, SYS_LSEEK, SYS_STAT, SYS_FSTAT, SYS_READDIR, SYS_MKDIR, SYS_UNLINK, SYS_RMDIR] { assert!(is_fs_call(nr), "{nr}"); }
        for nr in [SYS_EXIT, SYS_GETPID, SYS_SEND, SYS_RECV, SYS_SPAWN, SYS_POWER, SYS_CAPS, SYS_TIME_MS, SYS_IO_IN, SYS_DRV_WAIT, SYS_SLEEP_MS] { assert!(!is_fs_call(nr), "{nr}"); }
        // C3.174: o Kernel Kit tem faixa propria e nao se mistura com as chamadas de arquivo
        for nr in SYS_CREATE_SEM..=SYS_TIME_SOURCE { assert!(is_kit_call(nr) && !is_fs_call(nr), "{nr}"); }
        assert!(!is_kit_call(SYS_APP_SURFACE_VALIDATE) && !is_kit_call(SYS_TIME_SOURCE + 1));
    }

    #[test]
    fn c3188_only_the_parent_with_the_screen_releases_an_app_surface_and_only_inside_the_window() {
        let (mut env, mut vfs) = (Env::new(), Vfs::new());
        let mut con = Sink(std::vec![]);
        let mut app = env.spawn(60);
        app.caps = CAP_FS | CAP_IPC | CAP_APP_SURFACE;
        let base = crate::ipc::shm::SHM_BASE;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut app, &mut con, SYS_APP_SURFACE_RELEASE, [base, 0, 0, 0, 0, 0])), -13, "sem CAP_FB nao larga nada");
        let mut gui = env.spawn(61);
        gui.caps = CAP_FS | CAP_IPC | CAP_FB | CAP_SPAWN;
        assert!(matches!(sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_APP_SURFACE_RELEASE, [base + 4096, 0, 0, 0, 0, 0]), SysResult::AppSurfaceRelease { va } if va == base + 4096));
        for bad in [0, base - 4096, base + 1, base + crate::ipc::shm::SHM_SIZE] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut gui, &mut con, SYS_APP_SURFACE_RELEASE, [bad, 0, 0, 0, 0, 0])), -22, "{bad:#x}");
        }
        assert!(!is_kit_call(SYS_APP_SURFACE_RELEASE) && !is_fs_call(SYS_APP_SURFACE_RELEASE));
    }

    #[test]
    fn c228_sandbox_so_alcanca_cache() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        vfs.mkdir("/cache").unwrap();
        vfs.mkdir("/config").unwrap();
        let mut con = Sink(std::vec![]);
        let mut web = env.spawn_ipc(30, 2, CAP_IPC | CAP_SANDBOX | CAP_APP_SURFACE, send_bit(1));
        let o = |len: usize| [USER_DATA, len as u64, (O_WRITE | O_CREATE) as u64, 0, 0, 0];
        // dentro de /cache: cria, grava, apaga
        put(&mut env, &web, USER_DATA, b"/cache/r1.bin");
        let fd = ret(sys(&mut env, &mut vfs, &mut web, &mut con, SYS_OPEN, o(13)));
        assert!(fd >= 0, "abre em /cache: {fd}");
        put(&mut env, &web, USER_DATA + 256, b"ok");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut web, &mut con, SYS_WRITE, [fd as u64, USER_DATA + 256, 2, 0, 0, 0])), 2);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut web, &mut con, SYS_CLOSE, [fd as u64, 0, 0, 0, 0, 0])), 0);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut web, &mut con, SYS_UNLINK, [USER_DATA, 13, 0, 0, 0, 0])), 0);
        // fora de /cache, ou tentando sair dela: negado
        for p in [&b"/config/wifi.cfg"[..], b"/cache/../config/wifi.cfg", b"/cache/./x", b"/cachex/a", b"/cache//x", b"/", b"/downloads/a.txt"] {
            put(&mut env, &web, USER_DATA, p);
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut web, &mut con, SYS_OPEN, o(p.len()))), E_ACCES, "{}", core::str::from_utf8(p).unwrap());
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut web, &mut con, SYS_STAT, [USER_DATA, p.len() as u64, USER_DATA + 512, 0, 0, 0])), E_ACCES);
        }
        assert!(vfs.stat("/config/wifi.cfg").is_err(), "nada foi criado fora de /cache");
        assert!(crate::kobj::sandbox_path_ok("/cache/q9.bin") && !crate::kobj::sandbox_path_ok("/cache/") && !crate::kobj::sandbox_path_ok("/cache/a/../../x"));
    }

    #[test]
    fn capabilities_block_file_syscalls_and_ipc_independently() {
        let mut env = Env::new();
        let mut disk = NextFs::format(MemDisk::new(4096)).unwrap();
        let mut vfs = Vfs::new();
        vfs.mount("/", &mut disk).unwrap();
        vfs.mkdir("/segredo").unwrap();
        let mut con = Sink(std::vec![]);

        // sem CAP_FS (so IPC): nenhuma syscall de caminho funciona, e nada muda no disco
        let mut sh = env.spawn_ipc(20, 2, CAP_IPC, send_bit(1));
        put(&mut env, &sh, USER_DATA, b"/segredo");
        let a = [USER_DATA, 8, 0, 0, 0, 0];
        let o = [USER_DATA, 8, O_READ as u64, 0, 0, 0];
        for (name, nr, args) in [("open", SYS_OPEN, o), ("stat", SYS_STAT, [USER_DATA, 8, USER_DATA + 64, 0, 0, 0]),
            ("readdir", SYS_READDIR, [USER_DATA, 8, USER_DATA + 64, 0, 4, 0]), ("mkdir", SYS_MKDIR, a),
            ("unlink", SYS_UNLINK, a), ("rmdir", SYS_RMDIR, a)] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut sh, &mut con, nr, args)), E_ACCES, "{name} sem CAP_FS");
        }
        let mut ents = [DirEntry::EMPTY; 4];
        assert_eq!(vfs.readdir("/", 0, &mut ents), Ok(1), "o disco nao foi alterado");
        // o que nao depende de CAP_FS continua funcionando
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut sh, &mut con, SYS_GETPID, [0; 6])), 20);
        put(&mut env, &sh, USER_DATA + 128, b"console");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut sh, &mut con, SYS_WRITE, [1, USER_DATA + 128, 7, 0, 0, 0])), 7);
        assert_eq!(con.0, b"console");

        // so FS (sem CAP_IPC) e FS+IPC com ipc_id 0: send/recv negados
        let mut fsonly = env.spawn(21);
        fsonly.caps = CAP_FS;
        let mut noid = env.spawn(22);
        noid.caps = CAP_ALL; noid.send_mask = u32::MAX; // ipc_id == 0
        for p in [&mut fsonly, &mut noid] {
            assert_eq!(ret(sys(&mut env, &mut vfs, p, &mut con, SYS_SEND, [1, 1, USER_DATA, 1, 0, 0])), E_ACCES);
            assert_eq!(ret(sys(&mut env, &mut vfs, p, &mut con, SYS_RECV, [USER_DATA, RECV_NOWAIT, 0, 0, 0, 0])), E_ACCES);
        }
        // sem nenhuma capability
        let mut none = env.spawn(23);
        none.caps = 0;
        put(&mut env, &none, USER_DATA, b"/x");
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut none, &mut con, SYS_OPEN, [USER_DATA, 2, (O_WRITE | O_CREATE) as u64, 0, 0, 0])), E_ACCES);
        assert_eq!(vfs.stat("/x"), Err(VfsError::NotFound));
    }

    // helper de teste: cria /shared com conteudo
    trait Seed { fn write_all_for_test(&mut self); }
    impl Seed for Vfs<'_> {
        fn write_all_for_test(&mut self) {
            let mut t = FdTable::new();
            let fd = self.open(&mut t, "/shared", OpenFlags::CREATE_WRITE).unwrap();
            self.write(&mut t, fd, b"conteudo compartilhado").unwrap();
            self.close(&mut t, fd).unwrap();
        }
    }

    // ---- dispositivos: framebuffer, entrada, tempo

    #[test]
    fn fb_info_requires_cap_fb_and_checks_the_pointer() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut p = env.spawn(1);
        let out = USER_DATA;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_FB_INFO, [out, 0, 0, 0, 0, 0])), -13, "sem CAP_FB");
        p.caps |= CAP_FB;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_FB_INFO, [out, 0, 0, 0, 0, 0])), 0);
        let b = get(&mut env, &p, out, 32);
        assert_eq!(u64::from_le_bytes(b[0..8].try_into().unwrap()), crate::proc::image::FB_BASE);
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()), 1024);
        assert_eq!(u32::from_le_bytes(b[12..16].try_into().unwrap()), 768);
        assert_eq!(u32::from_le_bytes(b[16..20].try_into().unwrap()), 4096);
        assert_eq!(&b[20..24], &[32, 16, 8, 0]);
        assert!(b[24..].iter().all(|&x| x == 0));
        for bad in [0u64, 0x10_0000, USER_CODE, USER_DATA + 2 * 4096 - 8, u64::MAX - 3] {
            assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_FB_INFO, [bad, 0, 0, 0, 0, 0])), E_FAULT, "ptr {bad:#x}");
        }
        env.dev.fb = None;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_FB_INFO, [out, 0, 0, 0, 0, 0])), ENODEV);
    }

    #[test]
    fn input_poll_requires_cap_validates_first_and_caps_the_batch() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut p = env.spawn(1);
        for i in 0..40u16 { env.dev.events.push_back(Event::key(i, true)); }
        let out = USER_DATA;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_INPUT_POLL, [out, 8, 0, 0, 0, 0])), -13, "sem CAP_INPUT");
        assert_eq!(env.dev.events.len(), 40, "negado => nada consumido");
        p.caps |= CAP_INPUT;
        // ponteiro ruim: erro e NENHUM evento perdido
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_INPUT_POLL, [USER_CODE, 8, 0, 0, 0, 0])), E_FAULT);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_INPUT_POLL, [USER_DATA + 2 * 4096 - 8, 2, 0, 0, 0, 0])), E_FAULT);
        assert_eq!(env.dev.events.len(), 40);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_INPUT_POLL, [out, 0, 0, 0, 0, 0])), -22, "max = 0");
        // pede 1000, recebe no maximo 32
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_INPUT_POLL, [out, 1000, 0, 0, 0, 0])), 32);
        let raw = get(&mut env, &p, out, 16);
        assert_eq!(&raw[..8], &Event::key(0, true).to_wire());
        assert_eq!(&raw[8..], &Event::key(1, true).to_wire());
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_INPUT_POLL, [out, 32, 0, 0, 0, 0])), 8);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_INPUT_POLL, [out, 32, 0, 0, 0, 0])), 0, "fila vazia nao bloqueia");
    }

    #[test]
    fn time_and_sleep_semantics() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut p = env.spawn(1);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_TIME_MS, [0; 6])), 1234, "tempo nao exige capability");
        assert!(matches!(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_SLEEP_MS, [50, 0, 0, 0, 0, 0]), SysResult::Sleep(50)));
        assert!(matches!(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_SLEEP_MS, [0; 6]), SysResult::Sleep(0)));
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_SLEEP_MS, [MAX_SLEEP_MS + 1, 0, 0, 0, 0, 0])), -22);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_SLEEP_MS, [u64::MAX, 0, 0, 0, 0, 0])), -22);
    }

    #[test]
    fn wall_time_returns_rtc_seconds_or_enodev() {
        let mut env = Env::new();
        let mut vfs = Vfs::new();
        let mut con = Sink(std::vec![]);
        let mut p = env.spawn(1);
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WALL_TIME, [0; 6])), 1_793_795_415);
        env.dev.wall = None;
        assert_eq!(ret(sys(&mut env, &mut vfs, &mut p, &mut con, SYS_WALL_TIME, [0; 6])), ENODEV);
    }

    #[test]
    fn new_capabilities_do_not_leak_into_cap_all_or_defaults() {
        assert_eq!(CAP_ALL & (CAP_FB | CAP_INPUT), 0);
        assert_eq!(Process::new(1, "x", 0).caps & (CAP_FB | CAP_INPUT), 0);
    }
}

#[cfg(test)]
mod abi_catalog_tests {
    use std::vec::Vec;

    /// C15: os programas Ring 3 embutidos (`user.S`) declaram os números com `.equ SYS_*`.
    /// Todo número citado ali tem de existir no catálogo único `fer_abi::syscall` com o
    /// mesmo valor (um número divergente faria o autoteste chamar a syscall errada).
    #[test]
    fn user_s_numbers_match_the_fer_abi_catalog() {
        let src = include_str!("user.S");
        let mut checked = Vec::new();
        for line in src.lines() {
            let line = line.trim();
            let Some(rest) = line.strip_prefix(".equ SYS_") else { continue };
            let mut parts = rest.split(',');
            let name = parts.next().unwrap().trim();
            let value: u64 = parts.next().unwrap().split_whitespace().next().unwrap().parse().unwrap();
            let full = std::format!("SYS_{name}");
            let want = fer_abi::syscall::ALL.iter().find(|(n, _)| *n == full)
                .unwrap_or_else(|| panic!("{full} usado no user.S não existe no catálogo"));
            assert_eq!(want.1, value, "{full}: user.S diz {value}, catálogo diz {}", want.1);
            checked.push(full);
        }
        assert!(checked.len() >= 20, "poucas constantes conferidas: {}", checked.len());
    }

    #[test]
    fn kernel_reexports_the_catalog() {
        assert_eq!(super::SYS_EXIT, fer_abi::syscall::SYS_EXIT);
        assert_eq!(super::CAP_APP_SURFACE, fer_abi::syscall::CAP_APP_SURFACE);
        assert!(super::is_kit_call(super::SYS_TIME_SOURCE));
    }
}
