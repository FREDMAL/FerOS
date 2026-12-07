//! Processos: espaco de enderecos proprio (PML4 por processo), tabela de descritores
//! propria, capabilities e contexto salvo (para bloquear em `recv` e retomar depois).
use crate::proc::image::{self, Image, ImageMeta, PERM_W, PERM_X};
use crate::boot::mbinfo::FbInfo;
use crate::mem::paging::{map_checked, map_fb_4k, destroy_user_space, translate, MapError, Perm, PhysMem, ENTRIES, PAGE_SIZE};
use crate::mem::uaccess::{USER_BASE, USER_END};
use crate::syscall::CAP_FS;
use crate::fs::vfs::{FdTable, VfsError};

/// Layout virtual de todo processo de usuario (dentro de PML4[1]).
pub const USER_CODE: u64 = USER_BASE + 0x40_0000;
pub const USER_DATA: u64 = USER_BASE + 0x50_0000;
pub const USER_DATA_PAGES: usize = 2;
pub const USER_STACK_TOP: u64 = USER_BASE + 0x80_0000;
pub const USER_STACK_PAGES: usize = 4; // pagina abaixo da pilha fica desmapeada (guarda)
pub const MAX_IMAGE_PAGES: usize = 8;

/// Constroi um espaco de enderecos: PML4[0] compartilha a identidade do kernel
/// (supervisor-only); PML4[1] recebe codigo (R-X), dados (RW-) e pilha (RW-),
/// todos com U/S=1, W^X e NX. Em erro libera tudo que alocou.
pub fn build_address_space<M: PhysMem>(mem: &mut M, kernel_root: u64, image: &[u8]) -> Result<u64, VfsError> {
    if image.is_empty() || image.len() > MAX_IMAGE_PAGES * PAGE_SIZE as usize { return Err(VfsError::InvalidArgument); }
    let root = mem.alloc_frame().ok_or(VfsError::NoMemory)?;
    mem.table_write(root, 0, mem.table_read(kernel_root, 0));
    let res = (|| -> Result<(), MapError> {
        for (i, chunk) in image.chunks(PAGE_SIZE as usize).enumerate() {
            let f = mem.alloc_frame().ok_or(MapError::NoMemory)?;
            mem.write_bytes(f, chunk);
            if let Err(e) = map_checked(mem, root, USER_CODE + i as u64 * PAGE_SIZE, f, Perm::USER_RX.model()) { mem.free_frame(f); return Err(e); }
        }
        for (base, pages) in [(USER_DATA, USER_DATA_PAGES), (USER_STACK_TOP - (USER_STACK_PAGES as u64 * PAGE_SIZE), USER_STACK_PAGES)] {
            for p in 0..pages as u64 {
                let f = mem.alloc_frame().ok_or(MapError::NoMemory)?;
                if let Err(e) = map_checked(mem, root, base + p * PAGE_SIZE, f, Perm::USER_RW.model()) { mem.free_frame(f); return Err(e); }
            }
        }
        Ok(())
    })();
    match res {
        Ok(()) => Ok(root),
        Err(e) => {
            destroy_user_space(mem, root);
            Err(if e == MapError::NoMemory { VfsError::NoMemory } else { VfsError::InvalidArgument })
        }
    }
}

/// Espaco de enderecos de um programa em formato `Image` (userland em Rust): segmentos com
/// W^X, heap RW, pilha RW com pagina de guarda (a de baixo fica desmapeada) e, se `fb` for
/// dado, o framebuffer mapeado como memoria de dispositivo (RW, NX, nunca liberada).
/// Em erro libera tudo que alocou.
pub fn build_image_space<M: PhysMem>(mem: &mut M, kernel_root: u64, img: &Image, fb: Option<&FbInfo>) -> Result<u64, VfsError> {
    let meta = ImageMeta { entry: img.entry, heap_pages: img.heap_pages, stack_pages: img.stack_pages, segs: img.segs, nsegs: img.nsegs, file_len: img.data.len() as u64 };
    build_image_space_inner(mem, kernel_root, &meta, |_, off, out| {
        let start = usize::try_from(off).map_err(|_| VfsError::InvalidArgument)?;
        let end = start.checked_add(out.len()).ok_or(VfsError::InvalidArgument)?;
        let src = img.data.get(start..end).ok_or(VfsError::InvalidArgument)?;
        out.copy_from_slice(src);
        Ok(())
    }, fb)
}

/// Carrega os segmentos diretamente do espaco de usuario do processo-pai, sem copiar o pacote inteiro para memoria do kernel.
pub fn build_image_space_from_user<M: PhysMem>(mem: &mut M, kernel_root: u64, meta: &ImageMeta, parent_root: u64, source: u64, fb: Option<&FbInfo>) -> Result<u64, VfsError> {
    build_image_space_inner(mem, kernel_root, meta, |physical, offset, out| {
        let address = source.checked_add(offset).ok_or(VfsError::Fault)?;
        read_user_image_bytes(physical, parent_root, address, out)
    }, fb)
}

fn read_user_image_bytes<M: PhysMem>(mem: &M, root: u64, address: u64, out: &mut [u8]) -> Result<(), VfsError> {
    let end = address.checked_add(out.len() as u64).ok_or(VfsError::Fault)?;
    if address < USER_BASE || end > USER_END { return Err(VfsError::Fault); }
    let mut done = 0usize;
    while done < out.len() {
        let va = address + done as u64;
        let t = translate(mem, root, va).ok_or(VfsError::Fault)?;
        if !t.perm.user { return Err(VfsError::Fault); }
        let take = (out.len() - done).min((PAGE_SIZE - va % PAGE_SIZE) as usize);
        mem.read_bytes(t.phys, &mut out[done..done + take]);
        done += take;
    }
    Ok(())
}

fn build_image_space_inner<M, F>(mem: &mut M, kernel_root: u64, img: &ImageMeta, mut read: F, fb: Option<&FbInfo>) -> Result<u64, VfsError>
where M: PhysMem, F: FnMut(&M, u64, &mut [u8]) -> Result<(), VfsError> {
    let root = mem.alloc_frame().ok_or(VfsError::NoMemory)?;
    mem.table_write(root, 0, mem.table_read(kernel_root, 0));
    let res = (|| -> Result<(), VfsError> {
        for seg in img.segments() {
            let perm = if seg.perm & PERM_X != 0 { Perm::USER_RX } else if seg.perm & PERM_W != 0 { Perm::USER_RW } else { Perm::USER_RO };
            for page in 0..seg.pages() {
                let frame = mem.alloc_frame().ok_or(VfsError::NoMemory)?;
                let page_off = page * PAGE_SIZE;
                let take = (seg.file_len as u64).saturating_sub(page_off).min(PAGE_SIZE) as usize;
                if take > 0 {
                    let mut page_data = [0u8; PAGE_SIZE as usize];
                    if let Err(e) = read(mem, seg.file_off as u64 + page_off, &mut page_data[..take]) {
                        mem.free_frame(frame);
                        return Err(e);
                    }
                    mem.write_bytes(frame, &page_data[..take]);
                }
                if let Err(e) = map_checked(mem, root, seg.vaddr + page * PAGE_SIZE, frame, perm.model()) {
                    mem.free_frame(frame);
                    return Err(if e == MapError::NoMemory { VfsError::NoMemory } else { VfsError::InvalidArgument });
                }
            }
        }
        let heap = heap_pages_for(img.heap_pages as u64, mem.free_frames(), img.stack_pages as u64);
        let rw_ranges = [
            (image::HEAP_BASE, heap),
            (image::STACK_TOP - img.stack_pages as u64 * PAGE_SIZE, img.stack_pages as u64),
        ];
        for (base, pages) in rw_ranges {
            for page in 0..pages {
                let frame = mem.alloc_frame().ok_or(VfsError::NoMemory)?;
                if base == image::HEAP_BASE && page == 0 { mem.write_bytes(frame, &heap.to_le_bytes()); }
                if let Err(e) = map_checked(mem, root, base + page * PAGE_SIZE, frame, Perm::USER_RW.model()) {
                    mem.free_frame(frame);
                    return Err(if e == MapError::NoMemory { VfsError::NoMemory } else { VfsError::InvalidArgument });
                }
            }
        }
        if let Some(fb) = fb {
            for page in 0..crate::mem::paging::fb_map_pages(fb.pages()) {
                map_fb_4k(mem, root, image::FB_BASE + page * PAGE_SIZE, fb.addr + page * PAGE_SIZE, Perm::USER_RW)
                    .map_err(|e| if e == MapError::NoMemory { VfsError::NoMemory } else { VfsError::InvalidArgument })?;
            }
        }
        Ok(())
    })();
    match res {
        Ok(()) => Ok(root),
        Err(e) => { destroy_user_space(mem, root); Err(e) }
    }
}

/// Frames livres que ficam para os outros processos (servicos, tabelas de paginas) quando um heap grande e cortado.
pub const HEAP_RESERVE_FRAMES: u64 = 24_576; // 96 MiB (net-svc, disk-svc, DMA do Wi-Fi/som/USB, tabelas)

/// Paginas de heap que um processo recebe: o pedido, cortado para deixar `HEAP_RESERVE_FRAMES` livres — mas nunca
/// abaixo do heap de sempre (`BASE_HEAP_PAGES`): sem memoria nem para isso, a criacao falha como antes.
pub fn heap_pages_for(want: u64, free: Option<usize>, stack: u64) -> u64 {
    let Some(free) = free else { return want };
    let room = (free as u64).saturating_sub(HEAP_RESERVE_FRAMES + stack + 64);
    want.min(room.max(want.min(image::BASE_HEAP_PAGES as u64)))
}

/// Resultado de rodar um processo ate parar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunResult {
    /// Terminou com `exit(code)`, `0..=255`.
    Exited(u8),
    /// Morto pelo kernel por causa de uma excecao de CPU em Ring 3 (numero do vetor).
    Faulted(u8),
}

const FAULT_RAW_BASE: i64 = 1000;
/// Retorno de `enter_ctx` quando o processo BLOQUEOU (nao terminou). Fica fora das faixas
/// de `Exited` (`>= 0`) e `Faulted` (`<= -1000`).
pub const RAW_BLOCKED: i64 = -1;
/// Retorno de `enter_ctx` quando o processo pediu para DORMIR (`sleep_ms`).
pub const RAW_SLEEP: i64 = -2;
/// Retorno de `enter_ctx` quando o processo pediu `spawn`/`cap_revoke` (o kernel executa e retoma).
pub const RAW_TREE: i64 = -3;
/// Retorno de `enter_ctx` quando o processo pediu uma syscall de arquivo (executada FORA da syscall, no laco).
pub const RAW_FS: i64 = -4;
/// Retorno de `enter_ctx` quando o driver de disco entregou um resultado e espera o proximo pedido.
pub const RAW_DRV: i64 = -5;
/// C3.123: retorno de `enter_ctx` quando o PIT preemptou o processo em Ring 3 (quantum vencido). O quadro de usuario ficou
/// no banco por slot (`arch::save_user_trap_frame`); o laco do escalonador o converte em `UserCtx` e escolhe o proximo.
pub const RAW_PREEMPT: i64 = -6;
/// C3.134: retorno de `enter_ctx` quando uma THREAD (nao a principal) terminou com `thread_exit`. O codigo ficou no
/// processo dono (`Process::thread_codes`); so o slot dela e liberado.
pub const RAW_THREAD_EXIT: i64 = -7;
/// C3.148: o driver de disco suspendeu o contexto Ring 3 aguardando uma IRQ ATA.
pub const RAW_DRV_IRQ_WAIT: i64 = -8;
/// C3.134: quantas saidas de thread ainda nao recolhidas (`thread_join`) um processo guarda.
pub const THREAD_CODES: usize = 16;

impl RunResult {
    /// Codificacao usada entre o codigo assembly de retorno ao kernel e o Rust.
    pub fn from_raw(raw: i64) -> Self {
        if raw >= 0 { RunResult::Exited((raw & 0xff) as u8) }
        else { RunResult::Faulted((-(raw + FAULT_RAW_BASE)) as u8) }
    }
    pub fn to_raw(self) -> i64 {
        match self { RunResult::Exited(c) => c as i64, RunResult::Faulted(v) => -(FAULT_RAW_BASE + v as i64) }
    }
}

/// C3.183: argumento de partida (`rdi`) de uma interface recriada pelo kernel depois de cair. Bit 63 = marca; bits
/// 40..47 = vez; bit 16 = falta (senao saida); bits 0..7 = vetor da falta ou codigo de saida. Lido pelo `nxrt::rt::start_arg`.
pub const GUI_RESTART_MARK: u64 = 1 << 63;
pub fn gui_restart_arg(n: u32, res: RunResult) -> u64 {
    let (fault, code) = match res { RunResult::Exited(c) => (0u64, c as u64), RunResult::Faulted(v) => (1, v as u64) };
    GUI_RESTART_MARK | (n as u64 & 0xFF) << 40 | fault << 16 | code
}

#[cfg(test)]
mod c3183_tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    #[test]
    fn the_restart_argument_carries_the_count_and_the_reason() {
        assert_eq!(gui_restart_arg(1, RunResult::Exited(101)), GUI_RESTART_MARK | 1 << 40 | 101, "panico: saida 101");
        assert_eq!(gui_restart_arg(2, RunResult::Faulted(32)), GUI_RESTART_MARK | 2 << 40 | 1 << 16 | 32, "watchdog");
        assert_eq!(gui_restart_arg(3, RunResult::Faulted(14)) & 0xFF, 14, "falta de pagina");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcState { Ready, Running, Blocked, Done(RunResult) }

impl ProcState {
    /// C16: o estado do mecanismo no vocabulario do modelo C6 (`proc::lifecycle::ProcessState`). O mecanismo nao tem
    /// `Created`: o processo ja nasce pronto (o `Created -> Ready` do modelo acontece dentro de `Process::new`).
    pub const fn lifecycle(self) -> crate::proc::lifecycle::ProcessState {
        use crate::proc::lifecycle::ProcessState as M;
        match self {
            ProcState::Ready => M::Ready,
            ProcState::Running => M::Running,
            ProcState::Blocked => M::Blocked,
            ProcState::Done(_) => M::Terminated,
        }
    }
}

/// C16: transicoes de estado feitas pelo mecanismo que o modelo C6 aceita / recusa. O mecanismo continua sendo a
/// autoridade (a troca sempre acontece); uma recusa e um defeito a corrigir e aparece no relatorio `[MODELO]`.
pub static LIFECYCLE_TRANSITIONS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static LIFECYCLE_REJECTED: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// Ultima recusa: `(de << 8) | para`, com os valores `ProcessState as u32` (0 = nenhuma).
pub static LIFECYCLE_LAST_REJECTED: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Registradores salvos de um processo de usuario. Layout `repr(C)` usado por `enter_ctx`
/// (trap.S): NAO reordene sem atualizar os deslocamentos la.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct UserCtx {
    pub rax: u64, pub rbx: u64, pub rcx: u64, pub rdx: u64,
    pub rsi: u64, pub rdi: u64, pub rbp: u64,
    pub r8: u64, pub r9: u64, pub r10: u64, pub r11: u64,
    pub r12: u64, pub r13: u64, pub r14: u64, pub r15: u64,
    pub rip: u64, pub rsp: u64, pub rflags: u64,
}
const _: () = {
    assert!(core::mem::size_of::<UserCtx>() == 144);
    assert!(core::mem::offset_of!(UserCtx, rip) == 120);
    assert!(core::mem::offset_of!(UserCtx, rsp) == 128);
    assert!(core::mem::offset_of!(UserCtx, rflags) == 136);
};

/// RFLAGS de usuario: IF=1 (o timer precisa interromper Ring 3), bit 1 sempre 1.
pub const USER_RFLAGS: u64 = 0x202;
/// Bits de RFLAGS que o usuario pode carregar entre syscalls: CF PF AF ZF SF DF OF.
const USER_FLAGS_MASK: u64 = 0xCD5;
/// Tamanho da instrucao `syscall` (0F 05).
const SYSCALL_INSN_LEN: u64 = 2;

/// Registradores salvos pelo stub `syscall_entry` (ordem da pilha: ver trap.S).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SyscallFrame {
    pub r15: u64, pub r14: u64, pub r13: u64, pub r12: u64, pub rbp: u64, pub rbx: u64, pub r9: u64, pub r8: u64,
    pub r10: u64, pub rdx: u64, pub rsi: u64, pub rdi: u64, pub rcx: u64, pub r11: u64, pub rax: u64,
}
const _: () = {
    assert!(core::mem::size_of::<SyscallFrame>() == 15 * 8);
    assert!(core::mem::offset_of!(SyscallFrame, r15) == 0);
    assert!(core::mem::offset_of!(SyscallFrame, rbx) == 5 * 8);
    assert!(core::mem::offset_of!(SyscallFrame, r10) == 8 * 8);
    assert!(core::mem::offset_of!(SyscallFrame, rcx) == 12 * 8);
    assert!(core::mem::offset_of!(SyscallFrame, rax) == 14 * 8);
};

/// Resultado da verificacao do quadro que sera carregado por `enter_ctx`/`iretq`.
/// Os limites usam o espaco canonico inferior de 48 bits; nao substitui a
/// verificacao de mapeamento/permissoes das paginas do processo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserEntryAudit {
    pub rip_is_user_canonical: bool,
    pub rsp_is_user_canonical: bool,
    pub flags_have_user_policy: bool,
}

impl UserEntryAudit {
    pub const fn is_valid(self) -> bool {
        self.rip_is_user_canonical && self.rsp_is_user_canonical && self.flags_have_user_policy
    }
}

impl UserCtx {
    /// Audita os valores que serao empilhados para `iretq`.
    pub const fn audit_user_entry(&self) -> UserEntryAudit {
        const USER_LIMIT: u64 = 0x0000_8000_0000_0000;
        const USER_FLAG_MASK: u64 = USER_FLAGS_MASK | USER_RFLAGS;
        UserEntryAudit {
            rip_is_user_canonical: self.rip != 0 && self.rip < USER_LIMIT,
            rsp_is_user_canonical: self.rsp != 0 && self.rsp < USER_LIMIT,
            flags_have_user_policy: self.rflags & USER_RFLAGS == USER_RFLAGS
                && self.rflags & !USER_FLAG_MASK == 0,
        }
    }

    /// Captura um contexto interrompido em Ring 3. Usado pela futura rotina de
    /// preempcao; nao deve ser chamado para frames originados no Ring 0, pois
    /// nesses casos o CPU nao empilha RSP/SS no formato completo.
    pub fn from_trap_frame(f: &crate::arch::x86_64::cpu::TrapFrame) -> Option<Self> {
        if !f.from_user() { return None; }
        Some(Self {
            rax: f.rax, rbx: f.rbx, rcx: f.rcx, rdx: f.rdx,
            rsi: f.rsi, rdi: f.rdi, rbp: f.rbp,
            r8: f.r8, r9: f.r9, r10: f.r10, r11: f.r11,
            r12: f.r12, r13: f.r13, r14: f.r14, r15: f.r15,
            rip: f.rip, rsp: f.rsp,
            // Nunca permitir IOPL/NT/VM/AC herdados do user context.
            rflags: (f.rflags & USER_FLAGS_MASK) | USER_RFLAGS,
        })
    }

    /// Processo novo: registradores zerados (nada do kernel vaza), RIP/RSP dados.
    pub fn fresh(rip: u64, rsp: u64) -> Self {
        Self { rip, rsp, rflags: USER_RFLAGS, ..Self::default() }
    }

    /// Contexto para REEXECUTAR a instrucao `syscall` que bloqueou. `rax` ainda e o numero
    /// da chamada e os argumentos continuam em RDI/RSI/RDX/R10/R8/R9, entao refazer a
    /// chamada equivale a "tentar de novo" quando houver mensagem. RCX/R11 sao os valores
    /// que a propria instrucao `syscall` teria produzido. Os flags sao saneados.
    pub fn retry_syscall(f: &SyscallFrame, user_rsp: u64) -> Self {
        let rip = f.rcx.wrapping_sub(SYSCALL_INSN_LEN);
        Self {
            rax: f.rax, rbx: f.rbx, rcx: rip + SYSCALL_INSN_LEN, rdx: f.rdx,
            rsi: f.rsi, rdi: f.rdi, rbp: f.rbp,
            r8: f.r8, r9: f.r9, r10: f.r10, r11: f.r11,
            r12: f.r12, r13: f.r13, r14: f.r14, r15: f.r15,
            rip, rsp: user_rsp,
            rflags: (f.r11 & USER_FLAGS_MASK) | USER_RFLAGS,
        }
    }
}

impl UserCtx {
    /// Contexto para CONTINUAR depois da instrucao `syscall` com `ret` em RAX (ex.: `sleep`).
    pub fn resume_after_syscall(f: &SyscallFrame, user_rsp: u64, ret: u64) -> Self {
        Self {
            rax: ret, rbx: f.rbx, rcx: f.rcx, rdx: f.rdx,
            rsi: f.rsi, rdi: f.rdi, rbp: f.rbp,
            r8: f.r8, r9: f.r9, r10: f.r10, r11: f.r11,
            r12: f.r12, r13: f.r13, r14: f.r14, r15: f.r15,
            rip: f.rcx, rsp: user_rsp,
            rflags: (f.r11 & USER_FLAGS_MASK) | USER_RFLAGS,
        }
    }
}

/// Area do `fxsave`/`fxrstor` (x87 + SSE). O kernel e compilado sem SSE e nunca toca em XMM,
/// entao basta salvar/restaurar nas trocas de processo (nao ha preempcao entre syscalls).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct FxArea(pub [u8; 512]);

const _: () = {
    assert!(core::mem::size_of::<FxArea>() == 512);
    assert!(core::mem::align_of::<FxArea>() == 16);
};

impl FxArea {
    /// Estado de reset do FPU/SSE: FCW = 0x037F (excecoes mascaradas), MXCSR = 0x1F80.
    pub const fn reset() -> Self {
        let mut b = [0u8; 512];
        b[0] = 0x7F; b[1] = 0x03;
        b[24] = 0x80; b[25] = 0x1F;
        Self(b)
    }
}

/// Continuação privilegiada associada a um processo.
///
/// `kernel_rsp`, `irq_frame` e `FxArea` pertencem ao processo. A captura é
/// explícita e só deve ocorrer quando o kernel possui acesso exclusivo ao Process;
/// o dispatcher IRQ não toma emprestado PROCS globalmente.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContinuationPhase {
    #[default]
    Empty,
    Captured,
}

/// Continuação privilegiada associada a um processo.
///
/// C3.8 explicita o ciclo de vida do snapshot. `Captured` significa apenas que
/// frame e RSP passaram nas validações estruturais; NÃO significa que a pilha
/// Ring0, os locks, os empréstimos Rust ou o estado do scheduler sejam retomáveis.
#[derive(Clone, Copy, Debug, Default)]
pub struct KernelContinuation {
    /// RSP da pilha Ring0 do processo no ponto de interrupção.
    pub kernel_rsp: u64,
    /// Cópia do frame completo empilhado pelo CPU ao interromper Ring 3.
    pub irq_frame: Option<crate::arch::x86_64::cpu::TrapFrame>,
    /// Compatibilidade com consumidores anteriores; deve concordar com `phase`.
    pub valid: bool,
    /// Estado explícito do snapshot, evitando interpretar dados antigos como atuais.
    pub phase: ContinuationPhase,
    /// Número monotônico de capturas/invalidações deste objeto.
    pub generation: u64,
}

impl KernelContinuation {
    /// Captura uma interrupção de usuário. Uma captura recusada invalida qualquer
    /// snapshot anterior, para que ele nunca seja confundido com o evento atual.
    pub fn capture_user_irq(&mut self, frame: &crate::arch::x86_64::cpu::TrapFrame, kernel_rsp: u64) -> bool {
        let canonical = (kernel_rsp >> 48 == 0) || (kernel_rsp >> 48 == 0xFFFF);
        let user_rsp_canonical = (frame.rsp >> 48 == 0) || (frame.rsp >> 48 == 0xFFFF);
        if !frame.from_user() || frame.ss & 3 != 3 || frame.rflags & 0x2 == 0
            || !user_rsp_canonical || kernel_rsp == 0 || kernel_rsp & 7 != 0 || !canonical {
            self.clear();
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.kernel_rsp = kernel_rsp;
        self.irq_frame = Some(*frame);
        self.valid = true;
        self.phase = ContinuationPhase::Captured;
        true
    }

    /// Confirma coerência dos metadados antes de qualquer consumidor os considerar.
    /// Esta validação não autoriza, por si só, retornar a Ring0 por este RSP.
    pub fn is_captured(&self) -> bool {
        if self.phase != ContinuationPhase::Captured || !self.valid || self.generation == 0 {
            return false;
        }
        let frame = match self.irq_frame.as_ref() {
            Some(frame) => frame,
            None => return false,
        };
        let canonical = (self.kernel_rsp >> 48 == 0) || (self.kernel_rsp >> 48 == 0xFFFF);
        self.kernel_rsp != 0 && self.kernel_rsp & 7 == 0 && canonical
            && frame.from_user() && frame.ss & 3 == 3 && frame.rflags & 0x2 != 0
    }

    /// Invalida a continuação quando o processo termina ou seu contexto é descartado.
    pub fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.kernel_rsp = 0;
        self.irq_frame = None;
        self.valid = false;
        self.phase = ContinuationPhase::Empty;
    }
}

pub struct Process {
    pub pid: u32,
    pub name: &'static str,
    /// Frame do PML4 (valor de CR3) deste processo.
    pub root: u64,
    /// Tabela de descritores PRIVADA do processo.
    pub fds: FdTable,
    pub state: ProcState,
    /// Capabilities (`CAP_*`): quais familias de syscalls o processo pode usar.
    pub caps: u32,
    /// Endpoint IPC do processo (0 = nenhum). O kernel o usa como remetente das mensagens.
    pub ipc_id: u32,
    /// Endpoints para os quais ele pode enviar (bit n = endpoint n).
    pub send_mask: u32,
    /// Contexto salvo (valido enquanto bloqueado ou antes da primeira execucao).
    pub ctx: UserCtx,
    /// Estado de retorno da IRQ, isolado por processo (preparação C2).
    pub continuation: KernelContinuation,
    /// Quantum individual do processo; ainda não conectado à IRQ0.
    pub quantum: crate::sched::engine::QuantumBudget,
    /// Estado x87/SSE salvo entre execucoes.
    pub fx: FxArea,
    /// Duracao pedida pelo ultimo `sleep_ms` (lida pelo laco do escalonador).
    pub sleep_ms: u64,
    /// Teto de ticks de CPU por execucao antes do watchdog mata-lo.
    pub watchdog_ticks: u64,
    /// C3.123: ticks que sobraram do prazo do watchdog quando o processo foi PREEMPTADO (0 = prazo inteiro). O watchdog
    /// conta CPU sem ceder a vez, entao isso atravessa as preempcoes; dormir/bloquear zera.
    pub wd_left: u64,
    /// pid do pai (0 = processo inicial do grupo) e profundidade na arvore (raiz = 0).
    pub parent: u32,
    pub depth: u8,
    /// BARs PCI ja mapeadas no processo (`pci::mmio_map`).
    pub mmio: crate::platform::pci::MmioTable,
    /// Paginas de DMA ja entregues (janela `pci::DMA_BASE`) e dispositivos com bus-master ligado por este processo.
    pub dma_pages: u32,
    /// TODOS os dispositivos com bus-master ligado por este processo (`BM_FREE` = livre). Antes era um so
    /// (`Option<u16>`): a GUI liga HD Audio + xHCI + Wi-Fi, e ao morrer so o ULTIMO era desligado; os outros
    /// continuavam fazendo DMA em frames ja devolvidos ao alocador (corrupcao de memoria de outro processo/kernel).
    pub busmaster: [u16; BM_SLOTS],
    /// C3.134: `Some(slot)` = esta entrada e uma THREAD do processo cuja thread principal esta em `slot`: divide o espaco
    /// de enderecos, os descritores, as capabilities e o endpoint dele (o kernel usa os da principal); so o contexto, o
    /// estado x87/SSE, as pilhas do kernel e o watchdog sao proprios. `None` = thread principal (o processo).
    pub owner: Option<usize>,
    /// C3.134: identificador da thread (unico; a principal usa o pid).
    pub tid: u32,
    /// C3.134: o processo esta morrendo (saiu ou falhou) e espera as threads que rodam em outros processadores pararem
    /// antes de devolver o espaco de enderecos. Guarda o resultado.
    pub dying: Option<RunResult>,
    /// C3.134: (tid, codigo) das threads que terminaram e ainda nao foram recolhidas por `thread_join` (tid 0 = livre).
    pub thread_codes: [(u32, i64); THREAD_CODES],
}

/// Quantos dispositivos com bus-master um processo pode ter ligados ao mesmo tempo.
pub const BM_SLOTS: usize = 8;
pub const BM_FREE: u16 = 0xFFFF;

impl Process {
    /// Registra que o processo ligou (`on`) ou desligou o bus-master de `bdf`. `false` = tabela cheia
    /// (o chamador deve desligar o dispositivo de novo e recusar o pedido).
    pub fn track_busmaster(&mut self, bdf: u16, on: bool) -> bool {
        let pos = self.busmaster.iter().position(|&b| b == bdf);
        match (on, pos) {
            (true, Some(_)) => true,
            (true, None) => match self.busmaster.iter().position(|&b| b == BM_FREE) {
                Some(i) => { self.busmaster[i] = bdf; true }
                None => false,
            },
            (false, Some(i)) => { self.busmaster[i] = BM_FREE; true }
            (false, None) => true,
        }
    }

    /// Esvazia a tabela e devolve os dispositivos que ainda estavam com bus-master ligado.
    pub fn take_busmasters(&mut self) -> impl Iterator<Item = u16> + use<> {
        let t = core::mem::replace(&mut self.busmaster, [BM_FREE; BM_SLOTS]);
        t.into_iter().filter(|&b| b != BM_FREE)
    }
}

impl Process {
    /// C16: TODA troca de estado do processo passa por aqui e e conferida com `ProcessState::can_transition_to`
    /// (modelo C6). Ficar no mesmo estado nao e transicao. Devolve `true` se o modelo aceitou.
    pub fn set_state(&mut self, next: ProcState) -> bool {
        use core::sync::atomic::Ordering;
        let (from, to) = (self.state.lifecycle(), next.lifecycle());
        let ok = from == to || from.can_transition_to(to);
        if ok {
            if from != to { LIFECYCLE_TRANSITIONS.fetch_add(1, Ordering::Relaxed); }
        } else {
            LIFECYCLE_REJECTED.fetch_add(1, Ordering::Relaxed);
            LIFECYCLE_LAST_REJECTED.store((from as u32) << 8 | to as u32, Ordering::Relaxed);
        }
        self.state = next;
        ok
    }

    /// C16: o processo como `proc::Process` do modelo C6 (id, pai, espaco de enderecos = frame do PML4, estado).
    pub fn model(&self) -> crate::proc::Process {
        use crate::proc::{AddressSpaceId, ProcessId};
        let mut m = crate::proc::Process::new(
            ProcessId(u64::from(self.pid)),
            (self.parent != 0).then_some(ProcessId(u64::from(self.parent))),
            AddressSpaceId(self.root),
        );
        m.state = self.state.lifecycle();
        m.flags = self.caps;
        m
    }

    /// C16: a entrada como `proc::Thread` do modelo C6. `process` e o pid da thread principal (o proprio, se for ela).
    pub fn model_thread(&self, process: u32) -> crate::proc::Thread {
        use crate::proc::thread::{Thread, ThreadId, ThreadState};
        let state = match self.state {
            ProcState::Ready => ThreadState::Ready,
            ProcState::Running => ThreadState::Running,
            ProcState::Blocked => ThreadState::Blocked,
            ProcState::Done(_) => ThreadState::Terminated,
        };
        Thread { id: ThreadId(u64::from(self.tid)), process: crate::proc::ProcessId(u64::from(process)), state, kernel_stack: None, user_stack: None }
    }
}

/// C16: classifica uma falta de pagina de Ring 3 pelo modelo C5 (`mem::fault::classify_fault`). A VMA vem das proprias
/// tabelas do processo: o Fer mapeia tudo na criacao (sem paginacao sob demanda), entao uma pagina de usuario presente e
/// a regiao, com as permissoes da folha; endereco sem pagina e fora de qualquer regiao (`SegmentationViolation`).
/// `error` e o codigo do #PF (bit 0 presente, bit 1 escrita, bit 4 busca de instrucao).
pub fn classify_user_fault<M: PhysMem>(mem: &M, root: u64, address: u64, error: u64) -> crate::mem::fault::FaultAction {
    use crate::mem::fault::{classify_fault, FaultAccess, FaultCause, FaultContext};
    use crate::mem::vma::{Vma, VmaFlags, VmaKind};
    let access = if error & 16 != 0 { FaultAccess::Execute } else if error & 2 != 0 { FaultAccess::Write } else { FaultAccess::Read };
    let cause = if error & 1 != 0 { FaultCause::Protection } else { FaultCause::NotPresent };
    let page = address & !(PAGE_SIZE - 1);
    let vma = (USER_BASE..USER_END).contains(&address).then(|| translate(mem, root, page)).flatten().filter(|t| t.perm.user).map(|t| {
        let mut flags = VmaFlags::READ.union(VmaFlags::USER);
        if t.perm.write { flags = flags.union(VmaFlags::WRITE); }
        if t.perm.exec { flags = flags.union(VmaFlags::EXECUTE); }
        Vma { start: page, end: page + PAGE_SIZE, flags, kind: VmaKind::Anonymous, _reserved: [0; 3], backing_id: 0, backing_offset: 0 }
    });
    classify_fault(vma, FaultContext { address, access, cause, cow_mapping: false })
}

/// C16: monta a tabela do modelo C6 (`proc::table::ProcessTable`) com as threads principais vivas. Um pid repetido ou
/// mais processos que a tabela cabe sao erro do mecanismo e voltam em `Err`.
pub fn model_table<'a, const N: usize>(procs: impl Iterator<Item = &'a Process>) -> Result<crate::proc::table::ProcessTable<N>, crate::proc::table::ProcessTableError> {
    let mut table = crate::proc::table::ProcessTable::new();
    for p in procs.filter(|p| p.owner.is_none() && !matches!(p.state, ProcState::Done(_))) {
        table.insert(p.model())?;
    }
    Ok(table)
}

impl Process {
    /// Privilegio minimo por padrao: so arquivos, sem IPC.
    pub fn new(pid: u32, name: &'static str, root: u64) -> Self {
        Self {
            pid, name, root, fds: FdTable::new(), state: ProcState::Ready,
            caps: CAP_FS, ipc_id: 0, send_mask: 0, ctx: UserCtx::default(),
            continuation: KernelContinuation::default(), quantum: crate::sched::engine::QuantumBudget::new(),
            fx: FxArea::reset(), sleep_ms: 0, watchdog_ticks: 100, wd_left: 0, parent: 0, depth: 0, mmio: crate::platform::pci::MMIO_EMPTY, dma_pages: 0, busmaster: [BM_FREE; BM_SLOTS],
            owner: None, tid: pid, dying: None, thread_codes: [(0, 0); THREAD_CODES],
        }
    }

    /// Captura atomicamente (do ponto de vista do dono do Process) o frame de IRQ
    /// e o estado x87/SSE fornecido pelo chamador. O chamador deve estar em contexto
    /// exclusivo do processo; nao chamar com PROCS mutavelmente emprestado na ISR.
    pub fn capture_user_irq_context(
        &mut self,
        frame: &crate::arch::x86_64::cpu::TrapFrame,
        kernel_rsp: u64,
        fx_state: &FxArea,
    ) -> bool {
        if !self.continuation.capture_user_irq(frame, kernel_rsp) {
            self.fx = FxArea::reset();
            return false;
        }
        self.fx = *fx_state;
        true
    }

    /// Invalida metadados de IRQ ao descartar ou reinicializar o contexto do processo.
    pub fn clear_irq_context(&mut self) {
        self.continuation.clear();
        self.fx = FxArea::reset();
    }
}

/// Entradas PML4 compartilhadas com o kernel nao pertencem ao processo.
pub const SHARED_PML4_SLOTS: usize = 1;
const _: () = assert!(SHARED_PML4_SLOTS < ENTRIES);

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    use crate::mem::paging::testmem::Arena;
    use crate::mem::paging::{map_4k, translate, Perm, PRESENT, WRITE};

    #[test]
    fn user_entry_audit_accepts_valid_lower_canonical_context() {
        let ctx = UserCtx::fresh(0x0040_0000, 0x0000_7FFF_FFFF_F000);
        let audit = ctx.audit_user_entry();
        assert!(audit.is_valid());
        assert!(audit.rip_is_user_canonical);
        assert!(audit.rsp_is_user_canonical);
        assert!(audit.flags_have_user_policy);
    }

    #[test]
    fn user_entry_audit_rejects_null_or_kernel_half_addresses() {
        let mut ctx = UserCtx::fresh(0x0040_0000, 0x700000);
        ctx.rip = 0;
        assert!(!ctx.audit_user_entry().is_valid());
        ctx.rip = 0xFFFF_8000_0000_0000;
        assert!(!ctx.audit_user_entry().rip_is_user_canonical);
        ctx.rip = 0x0040_0000;
        ctx.rsp = 0x0000_8000_0000_0000;
        assert!(!ctx.audit_user_entry().rsp_is_user_canonical);
    }

    #[test]
    fn user_entry_audit_rejects_privileged_or_interrupt_disabled_flags() {
        let mut ctx = UserCtx::fresh(0x0040_0000, 0x700000);
        ctx.rflags |= 3 << 12; // IOPL=3
        assert!(!ctx.audit_user_entry().flags_have_user_policy);
        ctx.rflags = 0x2; // IF=0
        assert!(!ctx.audit_user_entry().flags_have_user_policy);
        ctx.rflags = USER_RFLAGS | (1 << 17); // VM
        assert!(!ctx.audit_user_entry().flags_have_user_policy);
    }

    #[test]
    fn trap_frame_conversion_preserves_registers_and_sanitizes_flags() {
        let mut frame = crate::arch::x86_64::cpu::TrapFrame::default();
        frame.cs = 0x23;
        frame.rip = 0x400000;
        frame.rsp = 0x700000;
        frame.rflags = u64::MAX;
        frame.rax = 0xA1;
        frame.rbx = 0xB2;
        frame.r12 = 0xC3;
        let ctx = UserCtx::from_trap_frame(&frame).unwrap();
        assert_eq!(ctx.rax, 0xA1);
        assert_eq!(ctx.rbx, 0xB2);
        assert_eq!(ctx.r12, 0xC3);
        assert_eq!(ctx.rip, frame.rip);
        assert_eq!(ctx.rsp, frame.rsp);
        assert_eq!(ctx.rflags, (u64::MAX & USER_FLAGS_MASK) | USER_RFLAGS);
        assert!(ctx.audit_user_entry().is_valid());
    }

    #[test]
    fn syscall_resume_conversion_keeps_return_and_argument_registers() {
        let frame = SyscallFrame {
            r15: 15, r14: 14, r13: 13, r12: 12, rbp: 5, rbx: 3, r9: 9, r8: 8,
            r10: 10, rdx: 2, rsi: 6, rdi: 7, rcx: 0x401002, r11: u64::MAX, rax: 1,
        };
        let resumed = UserCtx::resume_after_syscall(&frame, 0x700000, 0x55);
        assert_eq!(resumed.rax, 0x55);
        assert_eq!(resumed.rdi, 7);
        assert_eq!(resumed.rsi, 6);
        assert_eq!(resumed.rdx, 2);
        assert_eq!(resumed.r10, 10);
        assert_eq!(resumed.r8, 8);
        assert_eq!(resumed.r9, 9);
        assert_eq!(resumed.rip, frame.rcx);
        assert_eq!(resumed.rflags, (frame.r11 & USER_FLAGS_MASK) | USER_RFLAGS);
        assert!(resumed.audit_user_entry().is_valid());
    }

    #[test]
    fn kernel_continuation_captures_only_valid_user_irq_frames() {
        let mut f = crate::arch::x86_64::cpu::TrapFrame::default();
        f.cs = 0x23; f.ss = 0x1B; f.rip = 0x400000; f.rsp = 0x700000; f.rflags = USER_RFLAGS;
        let mut c = KernelContinuation::default();
        assert!(c.capture_user_irq(&f, 0xFFFF_8000_0000_1000));
        assert!(c.valid);
        assert_eq!(c.phase, ContinuationPhase::Captured);
        assert!(c.is_captured());
        assert_eq!(c.kernel_rsp, 0xFFFF_8000_0000_1000);
        assert_eq!(c.irq_frame.unwrap().rip, f.rip);
        let generation = c.generation;
        c.clear();
        assert!(c.generation > generation);
        assert_eq!(c.phase, ContinuationPhase::Empty);
        assert!(!c.valid);
        assert!(!c.is_captured());
        assert!(c.irq_frame.is_none());
    }

    #[test]
    fn kernel_continuation_rejects_kernel_or_malformed_stack_frames() {
        let mut f = crate::arch::x86_64::cpu::TrapFrame::default();
        let mut c = KernelContinuation::default();
        f.cs = 0x08;
        assert!(!c.capture_user_irq(&f, 0xFFFF_8000_0000_1000));
        f.cs = 0x23;
        assert!(!c.capture_user_irq(&f, 0));
        assert!(!c.capture_user_irq(&f, 0xFFFF_8000_0000_1003));
        assert!(!c.valid);
    }

    #[test]
    fn rejected_capture_invalidates_previous_snapshot() {
        let mut f = crate::arch::x86_64::cpu::TrapFrame::default();
        f.cs = 0x23; f.ss = 0x1B; f.rip = 0x400000; f.rsp = 0x700000; f.rflags = USER_RFLAGS;
        let mut c = KernelContinuation::default();
        assert!(c.capture_user_irq(&f, 0xFFFF_8000_0000_1000));
        assert!(c.is_captured());
        f.cs = 0x08; // evento seguinte veio do kernel: snapshot anterior nao pode sobreviver
        assert!(!c.capture_user_irq(&f, 0xFFFF_8000_0000_2000));
        assert_eq!(c.phase, ContinuationPhase::Empty);
        assert!(!c.valid);
        assert!(c.irq_frame.is_none());
        assert!(!c.is_captured());
    }

    #[test]
    fn continuation_generation_changes_on_capture_and_clear() {
        let mut f = crate::arch::x86_64::cpu::TrapFrame::default();
        f.cs = 0x23; f.ss = 0x1B; f.rip = 0x400000; f.rsp = 0x700000; f.rflags = USER_RFLAGS;
        let mut c = KernelContinuation::default();
        let initial = c.generation;
        assert!(c.capture_user_irq(&f, 0xFFFF_8000_0000_1000));
        let captured = c.generation;
        assert!(captured > initial);
        assert!(c.capture_user_irq(&f, 0xFFFF_8000_0000_2000));
        assert!(c.generation > captured);
        c.clear();
        assert!(!c.is_captured());
    }

    fn kernel(m: &mut Arena) -> u64 {
        let r = m.alloc_frame().unwrap();
        let pdpt = m.alloc_frame().unwrap();
        m.table_write(r, 0, pdpt | PRESENT | WRITE);
        r
    }

    #[test]
    fn busmaster_table_tracks_every_device_not_just_the_last() {
        let mut p = Process::new(1, "t", 0);
        assert!(p.track_busmaster(0x0010, true));   // HD Audio
        assert!(p.track_busmaster(0x00A0, true));   // xHCI
        assert!(p.track_busmaster(0x0100, true));   // Wi-Fi
        assert!(p.track_busmaster(0x00A0, true));   // repetido: nao duplica
        assert!(p.track_busmaster(0x0010, false));  // desligado pelo proprio processo
        let mut left: std::vec::Vec<u16> = p.take_busmasters().collect();
        left.sort();
        assert_eq!(left, [0x00A0, 0x0100], "ao morrer, TODOS os que ficaram ligados sao desligados");
        assert_eq!(p.take_busmasters().count(), 0);
        for i in 0..BM_SLOTS as u16 { assert!(p.track_busmaster(i, true)); }
        assert!(!p.track_busmaster(0x200, true), "tabela cheia: recusa em vez de esquecer");
    }

    #[test]
    fn address_space_layout_and_wx() {
        let mut m = Arena::new(64);
        let k = kernel(&mut m);
        let img = [0x90u8; 5000]; // 2 paginas
        let root = build_address_space(&mut m, k, &img).unwrap();
        let code = translate(&m, root, USER_CODE).unwrap().perm;
        assert_eq!(code, Perm::USER_RX);
        assert_eq!(translate(&m, root, USER_CODE + 4096).unwrap().perm, Perm::USER_RX);
        assert_eq!(translate(&m, root, USER_CODE + 2 * 4096), None);
        assert_eq!(translate(&m, root, USER_DATA).unwrap().perm, Perm::USER_RW);
        assert_eq!(translate(&m, root, USER_STACK_TOP - 1).unwrap().perm, Perm::USER_RW);
        let guard = USER_STACK_TOP - (USER_STACK_PAGES as u64 + 1) * 4096;
        assert_eq!(translate(&m, root, guard), None); // pagina de guarda
        assert_eq!(translate(&m, root, USER_STACK_TOP), None);
        // nenhuma pagina gravavel e executavel (W^X)
        for va in (USER_CODE..USER_STACK_TOP).step_by(4096) {
            if let Some(t) = translate(&m, root, va) { assert!(!(t.perm.write && t.perm.exec)); }
        }
    }

    #[test]
    fn processes_do_not_share_user_frames() {
        let mut m = Arena::new(96);
        let k = kernel(&mut m);
        let a = build_address_space(&mut m, k, &[1u8; 64]).unwrap();
        let b = build_address_space(&mut m, k, &[2u8; 64]).unwrap();
        for va in [USER_CODE, USER_DATA, USER_STACK_TOP - 4096] {
            let (pa, pb) = (translate(&m, a, va).unwrap().phys, translate(&m, b, va).unwrap().phys);
            assert_ne!(pa & !4095, pb & !4095);
        }
        let mut x = [0u8; 1];
        m.read_bytes(translate(&m, a, USER_CODE).unwrap().phys, &mut x);
        assert_eq!(x[0], 1);
        m.read_bytes(translate(&m, b, USER_CODE).unwrap().phys, &mut x);
        assert_eq!(x[0], 2);
        // ambos enxergam a mesma identidade do kernel (PML4[0]) mas ela nao e de usuario
        assert_eq!(m.table_read(a, 0), m.table_read(k, 0));
    }

    #[test]
    fn failed_build_leaks_nothing_and_teardown_frees_everything() {
        let mut m = Arena::new(40);
        let k = kernel(&mut m);
        let baseline = m.free_count();
        let root = build_address_space(&mut m, k, &[0u8; 4096]).unwrap();
        destroy_user_space(&mut m, root);
        assert_eq!(m.free_count(), baseline);
        // pool minusculo: falha por falta de memoria e devolve tudo
        let mut small = Arena::new(6);
        let k2 = kernel(&mut small);
        let before = small.free_count();
        assert_eq!(build_address_space(&mut small, k2, &[0u8; 4096]), Err(VfsError::NoMemory));
        assert_eq!(small.free_count(), before);
        assert_eq!(build_address_space(&mut m, k, &[]), Err(VfsError::InvalidArgument));
        assert_eq!(build_address_space(&mut m, k, &[0u8; 9 * 4096]), Err(VfsError::InvalidArgument));
    }

    #[test]
    fn blocked_raw_is_outside_exit_and_fault_ranges() {
        for r in [RunResult::Exited(0), RunResult::Exited(255), RunResult::Faulted(0), RunResult::Faulted(255)] {
            assert_ne!(r.to_raw(), RAW_BLOCKED);
            assert_ne!(r.to_raw(), RAW_SLEEP);
            assert_ne!(r.to_raw(), RAW_TREE);
            assert_ne!(r.to_raw(), RAW_FS);
            assert_ne!(r.to_raw(), RAW_DRV);
        }
        let raws = [RAW_BLOCKED, RAW_SLEEP, RAW_TREE, RAW_FS, RAW_DRV, RAW_PREEMPT, RAW_THREAD_EXIT, RAW_DRV_IRQ_WAIT];
        for (i, a) in raws.iter().enumerate() { assert!(*a < 0 && *a > -FAULT_RAW_BASE); for b in &raws[i + 1..] { assert_ne!(a, b); } }
        assert!(RAW_BLOCKED < 0 && RAW_BLOCKED > -FAULT_RAW_BASE);
        assert!(RAW_SLEEP < 0 && RAW_SLEEP > -FAULT_RAW_BASE && RAW_SLEEP != RAW_BLOCKED);
        assert!(RAW_TREE < 0 && RAW_TREE > -FAULT_RAW_BASE && RAW_TREE != RAW_BLOCKED && RAW_TREE != RAW_SLEEP);
        assert!(RAW_DRV_IRQ_WAIT < 0 && RAW_DRV_IRQ_WAIT > -FAULT_RAW_BASE);
    }

    #[test]
    fn fresh_context_leaks_nothing_and_has_if_set() {
        let c = UserCtx::fresh(USER_CODE, USER_STACK_TOP);
        assert_eq!((c.rip, c.rsp, c.rflags), (USER_CODE, USER_STACK_TOP, 0x202));
        let zeroed = UserCtx { rip: 0, rsp: 0, rflags: 0, ..c };
        assert_eq!(zeroed, UserCtx::default());
    }

    #[test]
    fn trap_frame_is_captured_without_privileged_flags() {
        let f = crate::arch::x86_64::cpu::TrapFrame {
            r15: 15, r14: 14, r13: 13, r12: 12, r11: 11, r10: 10, r9: 9, r8: 8,
            rdi: 7, rsi: 6, rbp: 5, rbx: 4, rdx: 3, rcx: 2, rax: 1,
            vector: 32, error: 0, rip: USER_CODE + 0x44, cs: 0x23,
            rflags: 0x246 | (3 << 12) | (1 << 21), rsp: USER_STACK_TOP - 8, ss: 0x1b,
        };
        let c = UserCtx::from_trap_frame(&f).expect("frame de Ring 3");
        assert_eq!((c.rax, c.rbx, c.rcx, c.rdx), (1, 4, 2, 3));
        assert_eq!((c.r8, c.r9, c.r10, c.r11), (8, 9, 10, 11));
        assert_eq!((c.r12, c.r13, c.r14, c.r15), (12, 13, 14, 15));
        assert_eq!((c.rip, c.rsp), (USER_CODE + 0x44, USER_STACK_TOP - 8));
        assert_eq!(c.rflags & (3 << 12), 0, "IOPL removido");
        assert_eq!(c.rflags & (1 << 21), 0, "ID removido");
        assert_eq!(c.rflags & 0x202, 0x202);
    }

    #[test]
    fn trap_frame_from_kernel_is_not_a_user_context() {
        let f = crate::arch::x86_64::cpu::TrapFrame { cs: 0x08, ..Default::default() };
        assert!(UserCtx::from_trap_frame(&f).is_none());
    }

    #[test]
    fn retry_context_reexecutes_the_blocking_syscall() {
        let f = SyscallFrame {
            rax: 15, rdi: 0xAAAA, rsi: 0, rdx: 3, r10: 4, r8: 5, r9: 6,
            rbx: 11, rbp: 12, r12: 13, r13: 14, r14: 15, r15: 16,
            rcx: USER_CODE + 0x102, // endereco da instrucao seguinte ao syscall
            r11: 0x246 | (1 << 21) | (3 << 12), // ZF PF IF | ID | IOPL=3 (lixo)
        };
        let c = UserCtx::retry_syscall(&f, USER_STACK_TOP - 64);
        assert_eq!(c.rip, USER_CODE + 0x100, "volta exatamente para a instrucao syscall");
        assert_eq!(c.rcx, USER_CODE + 0x102, "RCX = o que a instrucao syscall produziria");
        assert_eq!(c.rax, 15, "numero da syscall preservado para a nova tentativa");
        assert_eq!((c.rdi, c.rsi, c.rdx, c.r10, c.r8, c.r9), (0xAAAA, 0, 3, 4, 5, 6));
        assert_eq!((c.rbx, c.rbp, c.r12, c.r13, c.r14, c.r15), (11, 12, 13, 14, 15, 16));
        assert_eq!(c.rsp, USER_STACK_TOP - 64);
        assert_eq!(c.rflags & (3 << 12), 0, "IOPL nunca e herdado do usuario");
        assert_eq!(c.rflags & (1 << 21), 0, "so flags aritmeticos e DF sobrevivem");
        assert_eq!(c.rflags & 0x202, 0x202, "IF=1 e bit 1 sempre");
        assert_eq!(c.rflags & 0x44, 0x44, "ZF e PF preservados");
    }

    #[test]
    fn new_process_has_least_privilege() {
        let p = Process::new(1, "x", 0);
        assert_eq!(p.caps, CAP_FS);
        assert_eq!((p.ipc_id, p.send_mask), (0, 0));
    }

    #[test]
    fn run_result_encoding_roundtrips() {
        for r in [RunResult::Exited(0), RunResult::Exited(255), RunResult::Faulted(14), RunResult::Faulted(13)] {
            assert_eq!(RunResult::from_raw(r.to_raw()), r);
        }
    }

    // ---- espaco de enderecos de imagem (userland Rust)
    fn fb_1024() -> FbInfo { FbInfo { addr: 0xFD00_0000, pitch: 4096, width: 1024, height: 768, bpp: 32, red_pos: 16, green_pos: 8, blue_pos: 0 } }

    #[test]
    fn image_space_maps_segments_heap_stack_and_framebuffer_with_wx() {
        let blob = crate::proc::image::testimg::build(&[0xCC; 5000], b"hello", 100, 6, 4);
        let img = image::parse(&blob).unwrap();
        let mut m = Arena::new(2000);
        let k = kernel(&mut m);
        let root = build_image_space(&mut m, k, &img, Some(&fb_1024())).unwrap();
        // texto: RX, conteudo copiado; segunda pagina parcial preenchida com zeros
        let t = translate(&m, root, image::IMG_BASE).unwrap();
        assert_eq!((t.perm.write, t.perm.exec, t.perm.user), (false, true, true));
        let mut x = [0u8; 1];
        m.read_bytes(translate(&m, root, image::IMG_BASE + 4999).unwrap().phys, &mut x);
        assert_eq!(x[0], 0xCC);
        m.read_bytes(translate(&m, root, image::IMG_BASE + 5000).unwrap().phys, &mut x);
        assert_eq!(x[0], 0, "alem do arquivo vem zero");
        // dados: RW NX; .bss zerado
        let d = translate(&m, root, image::IMG_BASE + 0x10_0000).unwrap();
        assert_eq!((d.perm.write, d.perm.exec), (true, false));
        let mut h = [0xFFu8; 5];
        m.read_bytes(d.phys, &mut h);
        assert_eq!(&h, b"hello");
        // heap: 6 paginas, a sétima nao existe
        for p in 0..6 { assert!(translate(&m, root, image::HEAP_BASE + p * 4096).is_some()); }
        assert!(translate(&m, root, image::HEAP_BASE + 6 * 4096).is_none());
        // pilha: 4 paginas e a de baixo (guarda) desmapeada
        for p in 1..=4 { assert!(translate(&m, root, image::STACK_TOP - p * 4096).is_some()); }
        assert!(translate(&m, root, image::STACK_TOP - 5 * 4096).is_none(), "pagina de guarda");
        assert!(translate(&m, root, image::STACK_TOP).is_none());
        // framebuffer: fisico real, RW, nao executavel, sem cache (host: sem PAT), 768 paginas exatas
        let f = translate(&m, root, image::FB_BASE + 767 * 4096 + 8).unwrap();
        assert_eq!(f.phys, 0xFD00_0000 + 767 * 4096 + 8);
        assert_eq!((f.perm.write, f.perm.exec, f.perm.user), (true, false, true));
        assert!(translate(&m, root, image::FB_BASE + 768 * 4096).is_none());
        // nada de usuario na identidade do kernel
        assert_eq!(m.table_read(root, 0), m.table_read(k, 0));
        // desmontar devolve todos os frames do pool sem tocar no framebuffer
        let before = m.free_count();
        destroy_user_space(&mut m, root);
        assert!(m.free_count() > before);
    }

    #[test]
    fn image_space_streams_fer_segments_from_parent_user_memory() {
        let mut blob = crate::proc::image::testimg::build(&[0xAB; 32], b"from-vfs", 0, 4, 4);
        blob[..8].copy_from_slice(&image::FER_MAGIC);
        let table_len = image::HEADER_SIZE + 2 * image::SEG_SIZE;
        let meta = image::parse_metadata(&blob[..table_len], blob.len() as u64).unwrap();
        let mut m = Arena::new(512);
        let k = kernel(&mut m);
        let parent = m.alloc_frame().unwrap();
        let kernel_pml4 = m.table_read(k, 0);
        m.table_write(parent, 0, kernel_pml4);
        let source = USER_BASE + 0x0100_0000;
        for (page, chunk) in blob.chunks(PAGE_SIZE as usize).enumerate() {
            let frame = m.alloc_frame().unwrap();
            map_4k(&mut m, parent, source + page as u64 * PAGE_SIZE, frame, Perm::USER_RW).unwrap();
            let phys = translate(&m, parent, source + page as u64 * PAGE_SIZE).unwrap().phys;
            m.write_bytes(phys, chunk);
        }
        let child = build_image_space_from_user(&mut m, k, &meta, parent, source, None).unwrap();
        let text = translate(&m, child, image::IMG_BASE).unwrap();
        let mut first = [0u8; 4];
        m.read_bytes(text.phys, &mut first);
        assert_eq!(first, [0xAB; 4]);
        let data = translate(&m, child, image::IMG_BASE + 0x10_0000).unwrap();
        let mut payload = [0u8; 8];
        m.read_bytes(data.phys, &mut payload);
        assert_eq!(&payload, b"from-vfs");
        destroy_user_space(&mut m, child);
        destroy_user_space(&mut m, parent);
    }

    #[test]
    fn image_space_without_fb_cap_has_no_framebuffer_and_leaks_nothing() {
        let blob = crate::proc::image::testimg::build(&[0x90; 16], b"d", 0, 2, 4);
        let img = image::parse(&blob).unwrap();
        let mut m = Arena::new(200);
        let k = kernel(&mut m);
        let baseline = m.free_count();
        let root = build_image_space(&mut m, k, &img, None).unwrap();
        assert!(translate(&m, root, image::FB_BASE).is_none());
        destroy_user_space(&mut m, root);
        assert_eq!(m.free_count(), baseline);
    }

    #[test]
    fn image_space_out_of_memory_rolls_back_every_frame() {
        let blob = crate::proc::image::testimg::build(&[0x90; 16], b"d", 0, 40, 4);
        let img = image::parse(&blob).unwrap();
        for n in [4usize, 10, 30, 45] { // falta de memoria em pontos diferentes da montagem
            let mut m = Arena::new(n);
            let k = kernel(&mut m);
            let baseline = m.free_count();
            assert_eq!(build_image_space(&mut m, k, &img, None), Err(VfsError::NoMemory), "pool {n}");
            assert_eq!(m.free_count(), baseline, "pool {n}: vazamento");
        }
    }

    #[test]
    fn resume_after_syscall_continues_after_the_instruction_with_the_result() {
        let f = SyscallFrame { rax: 19, rdi: 5, rbx: 11, r12: 13, rcx: USER_CODE + 0x102, r11: 0x246 | (3 << 12), ..Default::default() };
        let c = UserCtx::resume_after_syscall(&f, USER_STACK_TOP - 16, 0);
        assert_eq!((c.rip, c.rax, c.rcx), (USER_CODE + 0x102, 0, USER_CODE + 0x102));
        assert_eq!((c.rbx, c.r12, c.rdi), (11, 13, 5), "registradores preservados");
        assert_eq!(c.rflags & (3 << 12), 0);
        assert_eq!(c.rflags & 0x202, 0x202);
    }

    #[test]
    fn fx_reset_state_masks_all_fpu_and_simd_exceptions() {
        let fx = FxArea::reset();
        assert_eq!(core::mem::align_of::<FxArea>(), 16, "fxsave exige alinhamento de 16");
        assert_eq!(u16::from_le_bytes([fx.0[0], fx.0[1]]), 0x037F);
        assert_eq!(u32::from_le_bytes(fx.0[24..28].try_into().unwrap()), 0x1F80);
        assert!(fx.0[28..].iter().all(|&b| b == 0));
        assert_eq!(Process::new(1, "x", 0).fx.0, fx.0, "todo processo nasce com o estado limpo (nada vaza)");
    }

    #[test]
    fn big_heaps_are_trimmed_to_what_the_pool_can_give_but_never_below_the_old_size() {
        assert_eq!(heap_pages_for(131_072, None, 64), 131_072, "sem saber o livre: o pedido");
        assert_eq!(heap_pages_for(131_072, Some(300_000), 64), 131_072, "cabe");
        assert_eq!(heap_pages_for(131_072, Some(120_000), 64), 120_000 - HEAP_RESERVE_FRAMES - 64 - 64);
        assert_eq!(heap_pages_for(131_072, Some(40_000), 64), image::BASE_HEAP_PAGES as u64, "nunca menos que o antigo");
        assert_eq!(heap_pages_for(1024, Some(30_000), 64), 1024, "pedido pequeno não muda");
    }

    // ---- C16: ligacao com o modelo C6 (lifecycle/process/table/thread) ----

    #[test]
    fn c16_mechanism_transitions_are_accepted_by_the_lifecycle_model() {
        let mut p = Process::new(7, "t", 0x5000);
        // caminho normal do escalonador: roda, cede, bloqueia em recv, acorda, roda, morre
        for next in [ProcState::Running, ProcState::Ready, ProcState::Running, ProcState::Blocked, ProcState::Ready, ProcState::Running] {
            assert!(p.set_state(next), "{:?}", next);
        }
        assert!(p.set_state(ProcState::Running), "ficar no mesmo estado nao e transicao");
        assert!(p.set_state(ProcState::Done(RunResult::Exited(0))));
        assert_eq!(p.state.lifecycle(), crate::proc::ProcessState::Terminated);
        // morto nao volta: o modelo recusa, mas o mecanismo continua mandando (e o relatorio acusa)
        assert!(!p.set_state(ProcState::Ready));
        assert_eq!(p.state, ProcState::Ready);
        assert!(LIFECYCLE_REJECTED.load(core::sync::atomic::Ordering::Relaxed) >= 1);
        assert_ne!(LIFECYCLE_LAST_REJECTED.load(core::sync::atomic::Ordering::Relaxed), 0);
        // blocked -> running direto nao existe no modelo (tem de passar por pronto)
        let mut q = Process::new(8, "q", 0x6000);
        assert!(q.set_state(ProcState::Running) && q.set_state(ProcState::Blocked));
        assert!(!q.set_state(ProcState::Running));
    }

    #[test]
    fn c16_process_and_thread_model_views() {
        let mut p = Process::new(9, "app", 0x7000);
        p.parent = 3;
        p.caps = 0x11;
        let m = p.model();
        assert_eq!((m.id, m.parent, m.address_space, m.state, m.flags),
            (crate::proc::ProcessId(9), Some(crate::proc::ProcessId(3)), crate::proc::AddressSpaceId(0x7000), crate::proc::ProcessState::Ready, 0x11));
        p.parent = 0;
        assert_eq!(p.model().parent, None, "processo inicial do grupo nao tem pai no modelo");
        let mut t = Process::new(9, "app", 0x7000);
        t.owner = Some(0);
        t.tid = 40;
        t.set_state(ProcState::Running);
        let th = t.model_thread(9);
        assert_eq!((th.id, th.process, th.state), (crate::proc::ThreadId(40), crate::proc::ProcessId(9), crate::proc::ThreadState::Running));
    }

    #[test]
    fn c16_model_table_holds_live_main_threads_and_rejects_duplicate_pids() {
        let a = Process::new(1, "a", 0x1000);
        let mut b = Process::new(2, "b", 0x2000);
        let mut thread_of_b = Process::new(2, "b", 0x2000);
        thread_of_b.owner = Some(1);
        thread_of_b.tid = 77;
        let mut dead = Process::new(3, "dead", 0x3000);
        dead.state = ProcState::Done(RunResult::Exited(0));
        let t = model_table::<8>([&a, &b, &thread_of_b, &dead].into_iter()).unwrap();
        assert_eq!(t.len(), 2);
        assert!(t.get(crate::proc::ProcessId(2)).is_some() && t.get(crate::proc::ProcessId(3)).is_none());
        b.pid = 1;
        assert_eq!(model_table::<8>([&a, &b].into_iter()).err(), Some(crate::proc::table::ProcessTableError::DuplicateId));
        assert_eq!(model_table::<1>([&a, &thread_of_b, &Process::new(5, "c", 0)].into_iter()).err(), Some(crate::proc::table::ProcessTableError::Full));
    }

    #[test]
    fn c16_user_page_faults_are_classified_by_the_fault_model() {
        use crate::mem::fault::FaultAction;
        let mut m = Arena::new(64);
        let root = m.alloc_frame().unwrap();
        let (ro, rx) = (m.alloc_frame().unwrap(), m.alloc_frame().unwrap());
        let base = USER_BASE + 0x10_0000;
        map_4k(&mut m, root, base, ro, Perm::USER_RO).unwrap();
        map_4k(&mut m, root, base + 0x1000, rx, Perm::USER_RX).unwrap();
        // escrita em pagina so de leitura: protecao
        assert_eq!(classify_user_fault(&m, root, base + 8, 0b111), FaultAction::ProtectionViolation);
        // executar dado (NX): protecao
        assert_eq!(classify_user_fault(&m, root, base + 8, 0b10101), FaultAction::ProtectionViolation);
        // ler codigo presente (nao deveria faltar, mas o modelo diria "zero sob demanda" se faltasse)
        assert_eq!(classify_user_fault(&m, root, base + 0x1000, 0b100), FaultAction::DemandZero);
        // sem pagina (a guarda abaixo da pilha, ponteiro nulo, metade do kernel): fora de regiao
        assert_eq!(classify_user_fault(&m, root, base + 0x5000, 0b110), FaultAction::SegmentationViolation);
        assert_eq!(classify_user_fault(&m, root, 0, 0b100), FaultAction::SegmentationViolation);
        assert_eq!(classify_user_fault(&m, root, 0xFFFF_8000_0000_0000, 0b100), FaultAction::SegmentationViolation);
    }
}
