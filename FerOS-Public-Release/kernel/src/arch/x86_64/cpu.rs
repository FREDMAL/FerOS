//! x86_64: portas de E/S, MSRs, GDT + TSS, IDT, SYSCALL/SYSRET e entrada em Ring 3.
//! C3.129: SMP. Cada processador tem a sua GDT, TSS, IST1 e um bloco `PerCpu` apontado por `GS` (o stub de SYSCALL
//! acha a pilha do kernel ali, com SWAPGS). No kernel IF=0, exceto no `hlt` do ocioso.
use core::arch::{asm, global_asm};
use core::ptr::{addr_of, addr_of_mut};

global_asm!(include_str!("trap.S"), options(att_syntax));

// ------------------------------------------------------------------ E/S e MSRs
pub unsafe fn outb(port: u16, v: u8) { unsafe { asm!("out dx, al", in("dx") port, in("al") v, options(nomem, nostack)); }}
pub unsafe fn outw(port: u16, v: u16) { unsafe { asm!("out dx, ax", in("dx") port, in("ax") v, options(nomem, nostack)); }}
pub unsafe fn outl(port: u16, v: u32) { unsafe { asm!("out dx, eax", in("dx") port, in("eax") v, options(nomem, nostack)); }}
pub unsafe fn inl(port: u16) -> u32 { unsafe { let v: u32; asm!("in eax, dx", in("dx") port, out("eax") v, options(nomem, nostack)); v }}
pub unsafe fn inw(port: u16) -> u16 { unsafe { let v: u16; asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack)); v }}
pub unsafe fn inb(port: u16) -> u8 { unsafe { let v: u8; asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack)); v }}
pub unsafe fn rdmsr(msr: u32) -> u64 { unsafe {
    let (lo, hi): (u32, u32);
    asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags));
    ((hi as u64) << 32) | lo as u64
}}
pub unsafe fn wrmsr(msr: u32, v: u64) { unsafe {
    asm!("wrmsr", in("ecx") msr, in("eax") v as u32, in("edx") (v >> 32) as u32, options(nomem, nostack, preserves_flags));
}}
pub unsafe fn read_cr2() -> u64 { unsafe { let v; asm!("mov {}, cr2", out(reg) v, options(nomem, nostack)); v }}
pub unsafe fn read_cr4() -> u64 { unsafe { let v; asm!("mov {}, cr4", out(reg) v, options(nomem, nostack)); v }}
pub unsafe fn write_cr4(v: u64) { unsafe { asm!("mov cr4, {}", in(reg) v, options(nomem, nostack)); }}
pub unsafe fn read_cr0() -> u64 { unsafe { let v; asm!("mov {}, cr0", out(reg) v, options(nomem, nostack)); v }}
pub unsafe fn write_cr0(v: u64) { unsafe { asm!("mov cr0, {}", in(reg) v, options(nomem, nostack)); }}
pub unsafe fn write_cr3(v: u64) { unsafe { asm!("mov cr3, {}", in(reg) v, options(nostack)); }}

pub const MSR_EFER: u32 = 0xC000_0080;
pub const MSR_STAR: u32 = 0xC000_0081;
pub const MSR_LSTAR: u32 = 0xC000_0082;
pub const MSR_FMASK: u32 = 0xC000_0084;
pub const EFER_SCE: u64 = 1 << 0;
pub const EFER_NXE: u64 = 1 << 11;
pub const CR4_SMEP: u64 = 1 << 20;

// ------------------------------------------------------------ pilhas e estado
/// Pilha precedida de uma pagina de guarda (desmapeada em `mm::init_kernel_paging`).
#[repr(C, align(4096))]
struct GuardedStack<const N: usize> { guard: [u8; 4096], stack: [u8; N] }
static mut KERNEL_STACK: GuardedStack<32768> = GuardedStack { guard: [0; 4096], stack: [0; 32768] };
/// Pilhas privilegiadas de entrada (TSS.RSP0 e SYSCALL_KERNEL_RSP).
/// Uma por processo e uma para o driver persistente.
const TASK_STACK_SIZE: usize = 32768;
const TASK_STACK_COUNT: usize = crate::sched::engine::MAX_PROCS + 1; // ultimo slot reservado ao driver
static mut TASK_STACKS: [GuardedStack<TASK_STACK_SIZE>; TASK_STACK_COUNT] =
    [const { GuardedStack { guard: [0; 4096], stack: [0; TASK_STACK_SIZE] } }; TASK_STACK_COUNT];

/// Pilhas de continuacao de `enter_ctx`, distintas das pilhas de entrada IRQ/syscall.
/// A continuacao fica aqui suspensa enquanto o processo executa em Ring 3.
static mut TASK_CONT_STACKS: [GuardedStack<TASK_STACK_SIZE>; TASK_STACK_COUNT] =
    [const { GuardedStack { guard: [0; 4096], stack: [0; TASK_STACK_SIZE] } }; TASK_STACK_COUNT];

/// Pilha Rust de execucao do kernel para cada tarefa. O callback que chama
/// `enter_ctx` roda aqui, fazendo SAVED_CALLER_RSP_BY_TASK privado por tarefa.
static mut TASK_RUN_STACKS: [GuardedStack<TASK_STACK_SIZE>; TASK_STACK_COUNT] =
    [const { GuardedStack { guard: [0; 4096], stack: [0; TASK_STACK_SIZE] } }; TASK_STACK_COUNT];

/// Topos das pilhas de continuacao, indexados por CURRENT_TASK_SLOT e lidos por trap.S.
#[unsafe(no_mangle)]
pub static mut TASK_CONT_STACK_TOPS: [u64; TASK_STACK_COUNT] = [0; TASK_STACK_COUNT];

static mut IST1_STACK: GuardedStack<8192> = GuardedStack { guard: [0; 4096], stack: [0; 8192] };
pub const KERNEL_STACK_SIZE: usize = 32768;

/// C3.129: pilha principal de cada AP (o laco do escalonador dele roda aqui) e a IST1 dele (#DF/NMI/#MC).
const AP_COUNT: usize = crate::sched::smp::MAX_CPUS - 1;
pub const AP_STACK_SIZE: usize = 65536;
static mut AP_STACKS: [GuardedStack<AP_STACK_SIZE>; AP_COUNT] = [const { GuardedStack { guard: [0; 4096], stack: [0; AP_STACK_SIZE] } }; AP_COUNT];
static mut AP_IST1_STACKS: [GuardedStack<8192>; AP_COUNT] = [const { GuardedStack { guard: [0; 4096], stack: [0; 8192] } }; AP_COUNT];
/// Topo da pilha principal do AP `cpu` (1..MAX_CPUS).
pub fn ap_stack_top(cpu: usize) -> u64 {
    assert!((1..crate::sched::smp::MAX_CPUS).contains(&cpu));
    unsafe { addr_of!(AP_STACKS[cpu - 1].stack) as u64 + AP_STACK_SIZE as u64 }
}

// ------------------------------------------------------------------- por CPU
/// Bloco por processador apontado por `GS` no kernel. Os 5 primeiros campos sao lidos pelo `trap.S` por deslocamento
/// fixo (`%gs:8` pilha do kernel, `%gs:16` RSP do usuario, `%gs:24` slot da tarefa, `%gs:32` indice da CPU).
#[repr(C, align(64))]
pub struct PerCpu { self_ptr: u64, kernel_rsp: u64, user_rsp: u64, task_slot: u64, index: u64, apic_id: u64, _pad: [u64; 2] }
const _: () = {
    assert!(core::mem::offset_of!(PerCpu, kernel_rsp) == 8);
    assert!(core::mem::offset_of!(PerCpu, user_rsp) == 16);
    assert!(core::mem::offset_of!(PerCpu, task_slot) == 24);
    assert!(core::mem::offset_of!(PerCpu, index) == 32);
};
static mut PERCPU: [PerCpu; crate::sched::smp::MAX_CPUS] = [const { PerCpu { self_ptr: 0, kernel_rsp: 0, user_rsp: 0, task_slot: 0, index: 0, apic_id: 0, _pad: [0; 2] } }; crate::sched::smp::MAX_CPUS];
static PERCPU_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
pub const MSR_GS_BASE: u32 = 0xC000_0101;
pub const MSR_KERNEL_GS_BASE: u32 = 0xC000_0102;

/// Indice deste processador (0 = BSP). Antes de `init_gdt_tss` so existe o BSP.
#[inline]
pub fn cpu() -> usize {
    if !PERCPU_READY.load(core::sync::atomic::Ordering::Relaxed) { return 0; }
    let v: u64;
    unsafe { asm!("mov {}, qword ptr gs:[32]", out(reg) v, options(nostack, readonly, preserves_flags)); }
    v as usize
}

/// Liga o `GS` deste processador ao seu bloco (no kernel: GS_BASE = bloco; KERNEL_GS_BASE = valor do usuario = 0).
unsafe fn bind_percpu(cpu: usize) { unsafe {
    let p = addr_of_mut!(PERCPU[cpu]);
    (*p).self_ptr = p as u64;
    (*p).index = cpu as u64;
    wrmsr(MSR_GS_BASE, p as u64);
    wrmsr(MSR_KERNEL_GS_BASE, 0);
}}
unsafe fn percpu_mut() -> *mut PerCpu { unsafe { addr_of_mut!(PERCPU[cpu()]) }}
const PAINT: u64 = 0xA5A5_A5A5_A5A5_A5A5;

// Cada pilha e um objeto separado: uma pagina de guarda + 32 KiB utilizaveis.
// A assertiva protege a aritmetica de enderecos usada pelo mapa de paginas.
const _: () = {
    assert!(core::mem::size_of::<GuardedStack<TASK_STACK_SIZE>>() == 4096 + TASK_STACK_SIZE);
};

/// Paginas de guarda: pilha geral, IST1 e pilhas de entrada, continuacao e execucao por tarefa.
pub fn guard_pages() -> [u64; TASK_STACK_COUNT * 3 + 2 + 2 * AP_COUNT] {
    let mut out = [0u64; TASK_STACK_COUNT * 3 + 2 + 2 * AP_COUNT];
    let mut k = 0;
    while k < AP_COUNT {
        out[TASK_STACK_COUNT * 3 + 2 + k] = unsafe { addr_of!(AP_STACKS[k]) as u64 };
        out[TASK_STACK_COUNT * 3 + 2 + AP_COUNT + k] = unsafe { addr_of!(AP_IST1_STACKS[k]) as u64 };
        k += 1;
    }
    out[0] = addr_of!(KERNEL_STACK) as u64;
    out[1] = addr_of!(IST1_STACK) as u64;

    let entry_base = addr_of!(TASK_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let cont_base = addr_of!(TASK_CONT_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let run_base = addr_of!(TASK_RUN_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let mut i = 0;
    while i < TASK_STACK_COUNT {
        out[i + 2] = unsafe { entry_base.add(i) as u64 };
        out[i + 2 + TASK_STACK_COUNT] = unsafe { cont_base.add(i) as u64 };
        out[i + 2 + TASK_STACK_COUNT * 2] = unsafe { run_base.add(i) as u64 };
        i += 1;
    }
    out
}

/// Seleciona as pilhas de entrada e continuacao do slot antes de entrar em Ring 3:
/// - entrada: usada por TSS.RSP0 e SYSCALL_KERNEL_RSP;
/// - continuacao: usada por enter_ctx para suspender o chamador sem ocupar a pilha de entrada.
pub unsafe fn select_task_kernel_stack(slot: usize) { unsafe {
    assert!(slot < TASK_STACK_COUNT, "slot de pilha Ring0 invalido");
    let entry_base = addr_of!(TASK_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let cont_base = addr_of!(TASK_CONT_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let entry = &*entry_base.add(slot);
    let cont = &*cont_base.add(slot);

    let entry_top = addr_of!(entry.stack) as u64 + TASK_STACK_SIZE as u64;
    let cont_top = addr_of!(cont.stack) as u64 + TASK_STACK_SIZE as u64;

    let pc = percpu_mut();
    (*pc).task_slot = slot as u64;
    (*pc).kernel_rsp = entry_top;
    addr_of_mut!(TSSS[cpu()].rsp).write_unaligned([entry_top, 0, 0]);
    addr_of_mut!(TASK_CONT_STACK_TOPS[slot]).write(cont_top);
    // A proxima entrada em Ring 3 usa o UserCtx autoritativo do processo;
    // descarta o snapshot de IRQ anterior para impedir restauracao obsoleta.
    clear_saved_user_trap_frame(slot);
}}

/// Prepara o hardware de entrada Ring 3 sem invalidar o TrapFrame salvo.
/// Retorna o quadro persistido validado para uso pelo stub `resume_saved_user_frame`.
/// O chamador deve carregar o estado FPU/SSE da tarefa antes da transferencia.
pub unsafe fn prepare_saved_user_context(slot: usize) -> Option<*mut TrapFrame> { unsafe {
    if slot >= TASK_STACK_COUNT { return None; }
    let frame = validated_user_trap_frame(slot)?;
    let entry_base = addr_of!(TASK_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let cont_base = addr_of!(TASK_CONT_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let entry = &*entry_base.add(slot);
    let cont = &*cont_base.add(slot);
    let entry_top = addr_of!(entry.stack) as u64 + TASK_STACK_SIZE as u64;
    let cont_top = addr_of!(cont.stack) as u64 + TASK_STACK_SIZE as u64;

    let pc = percpu_mut();
    (*pc).task_slot = slot as u64;
    (*pc).kernel_rsp = entry_top;
    addr_of_mut!(TSSS[cpu()].rsp).write_unaligned([entry_top, 0, 0]);
    addr_of_mut!(TASK_CONT_STACK_TOPS[slot]).write(cont_top);
    Some(frame)
}}

/// Transfere o controle para um quadro Ring 3 persistido.
/// `cr3` deve ser a raiz de paginas pertencente ao slot; nao retorna.
/// Inseguro: exige FPU/SSE ja restaurado e todas as estruturas da tarefa vivas.
pub unsafe fn resume_saved_user_context(slot: usize, cr3: u64) -> ! { unsafe {
    let frame = prepare_saved_user_context(slot)
        .expect("tentativa de restaurar TrapFrame ausente ou invalido");
    resume_saved_user_frame(frame, cr3)
}}


/// Bytes ja usados de uma pilha pintada de `PAINT` (conta o prefixo intacto a partir da base).
unsafe fn stack_peak(bottom: u64, size: usize) -> usize { unsafe {
    let mut p = bottom as *const u64;
    let mut intact = 0usize;
    while intact * 8 < size && core::ptr::read_volatile(p) == PAINT { p = p.add(1); intact += 1; }
    size - intact * 8
}}

/// Pico de uso (bytes, tamanho) da pilha que o kernel usa em chamadas de sistema.
pub fn kernel_stack_peak() -> (usize, usize) {
    (unsafe { stack_peak(addr_of!(KERNEL_STACK.stack) as u64, KERNEL_STACK_SIZE) }, KERNEL_STACK_SIZE)
}

unsafe extern "C" { static boot_stack_bottom: u8; static boot_stack_top: u8; }
/// Pico de uso (bytes, tamanho) da pilha de boot, onde roda o `rust_main` e os autotestes.
pub fn boot_stack_peak() -> (usize, usize) {
    let (b, t) = (addr_of!(boot_stack_bottom) as u64, addr_of!(boot_stack_top) as u64);
    let size = (t - b) as usize;
    (unsafe { stack_peak(b, size) }, size)
}

// C3.129: SYSCALL_KERNEL_RSP, SYSCALL_USER_RSP e CURRENT_TASK_SLOT viraram campos de `PerCpu` (lidos via %gs).
/// RSP da continuacao por slot; o RSP do chamador e guardado separadamente.
/// RSP dentro da pilha de continuacao, apontando para os registradores callee-saved.
#[unsafe(no_mangle)] pub static mut SAVED_KERNEL_RSP_BY_TASK: [u64; TASK_STACK_COUNT] = [0; TASK_STACK_COUNT];
/// RSP original do chamador Rust (pilha do scheduler), restaurado apenas ao concluir/bloquear.
#[unsafe(no_mangle)] pub static mut SAVED_CALLER_RSP_BY_TASK: [u64; TASK_STACK_COUNT] = [0; TASK_STACK_COUNT];

/// Diagnóstico estrutural da continuação usada por `resume_kernel`.
/// Não é um certificado de segurança para preempção: o chamador Rust salvo
/// continua apontando para a pilha compartilhada do scheduler.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KernelResumeAudit {
    pub slot_valid: bool,
    pub stack_layout_valid: bool,
    pub continuation_stack_ready: bool,
    pub saved_kernel_rsp_in_bounds: bool,
    pub saved_kernel_frame_in_bounds: bool,
    pub saved_kernel_rsp_aligned: bool,
    pub caller_rsp_present: bool,
    pub caller_rsp_inside_run_stack: bool,
    pub caller_return_address_in_bounds: bool,
    pub caller_rsp_abi_aligned: bool,
}

impl KernelResumeAudit {
    /// Coerencia estrutural minima para retomar a continuacao cooperativa.
    /// Isto nao habilita retomada por IRQ nem substitui a validacao de estado
    /// de CPU, CR3, TSS e FPU/SSE.
    pub const fn is_coherent_for_cooperative_resume(self) -> bool {
        self.slot_valid
            && self.stack_layout_valid
            && self.continuation_stack_ready
            && self.saved_kernel_rsp_in_bounds
            && self.saved_kernel_frame_in_bounds
            && self.saved_kernel_rsp_aligned
            && self.caller_rsp_present
            && self.caller_rsp_inside_run_stack
            && self.caller_return_address_in_bounds
            && self.caller_rsp_abi_aligned
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StackRegionAudit {
    pub bottom: u64,
    pub top: u64,
}

impl StackRegionAudit {
    #[inline]
    pub const fn is_well_formed(self) -> bool {
        self.bottom != 0 && self.top > self.bottom
    }

    /// Regioes sao intervalos semiabertos [bottom, top).
    #[inline]
    pub const fn is_disjoint(self, other: Self) -> bool {
        self.top <= other.bottom || other.top <= self.bottom
    }

    #[inline]
    pub const fn contains(self, address: u64) -> bool {
        address >= self.bottom && address < self.top
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskStackLayoutAudit {
    pub slot_valid: bool,
    pub entry: StackRegionAudit,
    pub continuation: StackRegionAudit,
    pub rust_run: StackRegionAudit,
    pub all_well_formed: bool,
    pub all_pairwise_disjoint: bool,
    pub tops_16_byte_aligned: bool,
}

/// Audita as tres pilhas utilizaveis de um slot sem modificar seus conteudos.
/// A pagina de guarda fica imediatamente antes de cada regiao e nao e incluida
/// nos intervalos utilizaveis.
pub unsafe fn audit_task_stack_layout(slot: usize) -> TaskStackLayoutAudit { unsafe {
    if slot >= TASK_STACK_COUNT { return TaskStackLayoutAudit::default(); }

    let entry_base = addr_of!(TASK_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let cont_base = addr_of!(TASK_CONT_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let run_base = addr_of!(TASK_RUN_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let entry_stack = &(*entry_base.add(slot)).stack;
    let cont_stack = &(*cont_base.add(slot)).stack;
    let run_stack = &(*run_base.add(slot)).stack;

    let entry_bottom = entry_stack.as_ptr() as u64;
    let cont_bottom = cont_stack.as_ptr() as u64;
    let run_bottom = run_stack.as_ptr() as u64;
    let entry = StackRegionAudit { bottom: entry_bottom, top: entry_bottom + TASK_STACK_SIZE as u64 };
    let continuation = StackRegionAudit { bottom: cont_bottom, top: cont_bottom + TASK_STACK_SIZE as u64 };
    let rust_run = StackRegionAudit { bottom: run_bottom, top: run_bottom + TASK_STACK_SIZE as u64 };
    let well_formed = entry.is_well_formed() && continuation.is_well_formed() && rust_run.is_well_formed();
    let disjoint = entry.is_disjoint(continuation)
        && entry.is_disjoint(rust_run)
        && continuation.is_disjoint(rust_run);
    TaskStackLayoutAudit {
        slot_valid: true,
        entry,
        continuation,
        rust_run,
        all_well_formed: well_formed,
        all_pairwise_disjoint: disjoint,
        tops_16_byte_aligned: entry.top & 0xF == 0
            && continuation.top & 0xF == 0
            && rust_run.top & 0xF == 0,
    }
}}

#[inline]
fn address_in_stack(address: u64, bottom: u64, top: u64) -> bool {
    address >= bottom && address < top
}

/// Audita os ponteiros persistidos de um slot sem alterar o estado.
/// Confere os seis registradores callee-saved em [RSP, RSP+48), o endereço de
/// retorno do chamador em [RSP, RSP+8), limites das pilhas e alinhamentos ABI.
/// É um diagnóstico da continuação cooperativa, não um mecanismo de retomada.
pub unsafe fn audit_kernel_resume_slot(slot: usize) -> KernelResumeAudit { unsafe {
    if slot >= TASK_STACK_COUNT { return KernelResumeAudit::default(); }
    let cont_base = addr_of!(TASK_CONT_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let run_base = addr_of!(TASK_RUN_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let cont = &*cont_base.add(slot);
    let run = &*run_base.add(slot);
    let cont_bottom = addr_of!(cont.stack) as u64;
    let cont_top = cont_bottom + TASK_STACK_SIZE as u64;
    let run_bottom = addr_of!(run.stack) as u64;
    let run_top = run_bottom + TASK_STACK_SIZE as u64;
    let layout = audit_task_stack_layout(slot);
    let ready = core::ptr::read_volatile(addr_of!(TASK_CONT_STACK_TOPS[slot])) == cont_top;
    let saved = core::ptr::read_volatile(addr_of!(SAVED_KERNEL_RSP_BY_TASK[slot]));
    let caller = core::ptr::read_volatile(addr_of!(SAVED_CALLER_RSP_BY_TASK[slot]));
    let saved_end = saved.checked_add(6 * core::mem::size_of::<u64>() as u64);
    let caller_end = caller.checked_add(core::mem::size_of::<u64>() as u64);
    KernelResumeAudit {
        slot_valid: true,
        stack_layout_valid: layout.all_well_formed && layout.all_pairwise_disjoint
            && layout.tops_16_byte_aligned,
        continuation_stack_ready: ready,
        saved_kernel_rsp_in_bounds: address_in_stack(saved, cont_bottom, cont_top),
        saved_kernel_frame_in_bounds: saved_end.map_or(false, |end| end <= cont_top)
            && address_in_stack(saved, cont_bottom, cont_top),
        saved_kernel_rsp_aligned: saved != 0 && saved & 0xF == 0,
        caller_rsp_present: caller != 0,
        caller_rsp_inside_run_stack: address_in_stack(caller, run_bottom, run_top),
        caller_return_address_in_bounds: caller_end.map_or(false, |end| end <= run_top)
            && address_in_stack(caller, run_bottom, run_top),
        // SysV x86_64: RSP aponta para o endereco de retorno na entrada da funcao.
        caller_rsp_abi_aligned: caller & 0xF == 8,
    }
}}

/// Banco de quadros completos interrompidos em Ring 3. Cada slot tem um quadro
/// proprio em memoria do kernel, independente da pilha temporaria usada pela ISR.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct SavedTrapFrame(TrapFrame);

static mut SAVED_TRAP_FRAMES: [SavedTrapFrame; TASK_STACK_COUNT] =
    [const { SavedTrapFrame(TrapFrame {
        r15: 0, r14: 0, r13: 0, r12: 0, r11: 0, r10: 0, r9: 0, r8: 0,
        rdi: 0, rsi: 0, rbp: 0, rbx: 0, rdx: 0, rcx: 0, rax: 0,
        vector: 0, error: 0, rip: 0, cs: 0, rflags: 0, rsp: 0, ss: 0,
    }) }; TASK_STACK_COUNT];
static mut SAVED_TRAP_FRAME_VALID: [bool; TASK_STACK_COUNT] = [false; TASK_STACK_COUNT];

#[unsafe(no_mangle)] pub static mut KERNEL_CR3: u64 = 0;

/// Copia um quadro completo originado no Ring 3 para o banco persistente do slot.
/// O endereco retornado pode ser restaurado por `isr_common` com `iretq`.
/// Chamador: ISR, com interrupcoes mascaradas e slot correspondente a tarefa ativa.
pub unsafe fn save_user_trap_frame(slot: usize, frame: *const TrapFrame) -> *mut TrapFrame { unsafe {
    assert!(slot < TASK_STACK_COUNT, "slot de TrapFrame invalido");
    assert!(!frame.is_null(), "TrapFrame nulo");
    let dst = addr_of_mut!(SAVED_TRAP_FRAMES[slot].0);
    core::ptr::copy_nonoverlapping(frame, dst, 1);
    addr_of_mut!(SAVED_TRAP_FRAME_VALID[slot]).write(true);
    dst
}}

/// Endereco do ultimo quadro persistido, se o slot ja recebeu interrupcao Ring 3.
pub unsafe fn saved_user_trap_frame(slot: usize) -> Option<*mut TrapFrame> { unsafe {
    if slot >= TASK_STACK_COUNT || !core::ptr::read_volatile(addr_of!(SAVED_TRAP_FRAME_VALID[slot])) {
        return None;
    }
    Some(addr_of_mut!(SAVED_TRAP_FRAMES[slot].0))
}}

/// Retorna apenas um quadro restauravel em Ring 3. A verificacao evita entregar
/// ao Assembly um snapshot invalido ou parcialmente inicializado.
pub unsafe fn validated_user_trap_frame(slot: usize) -> Option<*mut TrapFrame> { unsafe {
    let ptr = saved_user_trap_frame(slot)?;
    let frame = &*ptr;
    if (ptr as usize) & 0xF != 0 { return None; }
    if frame.cs & 3 != 3 || frame.ss & 3 != 3 { return None; }
    if frame.rflags & 0x2 == 0 { return None; }
    Some(ptr)
}}

/// Invalida o snapshot quando o processo e encerrado/reutilizado.
pub unsafe fn clear_saved_user_trap_frame(slot: usize) { unsafe {
    if slot < TASK_STACK_COUNT { addr_of_mut!(SAVED_TRAP_FRAME_VALID[slot]).write(false); }
}}

unsafe extern "C" {
    fn syscall_entry();
    /// Entra em Ring 3 com os registradores de `ctx`; so "retorna" quando `resume_kernel`
    /// e chamado (devolve o valor bruto: saida, falta ou `RAW_BLOCKED`).
    pub fn enter_ctx(ctx: *const crate::proc::task::UserCtx, cr3: u64) -> i64;
    pub fn resume_kernel(raw: i64) -> !;
    fn resume_saved_user_frame(frame: *mut TrapFrame, cr3: u64) -> !;
    fn call_on_stack(stack_top: u64, callback: extern "C" fn(*mut ()) -> i64, arg: *mut ()) -> i64;
    static isr_table: [u64; 33];
    static isr_extra: [u64; 7];
    /// C27.4: 223 tocos de 8 bytes (vetores 33..=255 sem dono).
    static isr_stray_stubs: u8;
}

/// Argumentos mantidos no stack do chamador enquanto o callback roda na pilha privada.
#[repr(C)]
struct EnterCtxStackArgs {
    ctx: *const crate::proc::task::UserCtx,
    cr3: u64,
    fx: *mut crate::proc::task::FxArea,
}

extern "C" fn enter_ctx_stack_callback(arg: *mut ()) -> i64 {
    let args = unsafe { &*(arg as *const EnterCtxStackArgs) };
    unsafe {
        fx_restore(args.fx);
        // C3.129: Ring 3 roda SEM a trava global; quem volta ao kernel (syscall, IRQ, falta) a pega de novo e o
        // `restore` acerta a profundidade de antes. O slot esta marcado como rodando: ninguem mexe nele.
        let me = cpu();
        let d = crate::sched::smp::BKL.release_all(me);
        let raw = enter_ctx(args.ctx, args.cr3);
        crate::sched::smp::BKL.restore(me, d);
        fx_save(args.fx);
        raw
    }
}

/// Executa o par FXRSTOR/enter_ctx/FXSAVE numa pilha Rust exclusiva do slot.
/// Assim, o RSP salvo por `enter_ctx` aponta para uma pilha kernel privada, e
/// não para a pilha compartilhada de `run_group`. O callback sempre retorna
/// antes de o scheduler continuar. Isto prepara a retomada isolada, mas não
/// habilita por si só preempção por IRQ.
pub unsafe fn enter_ctx_on_task_stack(
    slot: usize,
    ctx: *const crate::proc::task::UserCtx,
    cr3: u64,
    fx: *mut crate::proc::task::FxArea,
) -> i64 { unsafe {
    assert!(slot < TASK_STACK_COUNT, "slot de pilha Rust invalido");
    assert!(!ctx.is_null() && !fx.is_null(), "contexto/FX nulo");
    let run_base = addr_of!(TASK_RUN_STACKS) as *const GuardedStack<TASK_STACK_SIZE>;
    let run = &*run_base.add(slot);
    let top = addr_of!(run.stack) as u64 + TASK_STACK_SIZE as u64;
    let mut args = EnterCtxStackArgs { ctx, cr3, fx };
    let raw = call_on_stack(top, enter_ctx_stack_callback, &mut args as *mut _ as *mut ());
    // O RSP salvo só é válido durante o callback; invalida os ponteiros antes
    // de permitir que o slot seja reutilizado por outro fluxo.
    addr_of_mut!(SAVED_KERNEL_RSP_BY_TASK[slot]).write(0);
    addr_of_mut!(SAVED_CALLER_RSP_BY_TASK[slot]).write(0);
    raw
}}

// ------------------------------------------------------------------ GDT + TSS
#[repr(C, packed)]
struct Tss { reserved0: u32, rsp: [u64; 3], reserved1: u64, ist: [u64; 7], reserved2: u64, reserved3: u16, iomap_base: u16 }
/// C3.129: um TSS e uma GDT por processador (o TSS em uso fica "ocupado" e guarda RSP0/IST1 daquele processador).
static mut TSSS: [Tss; crate::sched::smp::MAX_CPUS] = [const { Tss { reserved0: 0, rsp: [0; 3], reserved1: 0, ist: [0; 7], reserved2: 0, reserved3: 0, iomap_base: 0 } }; crate::sched::smp::MAX_CPUS];

/// 0x08 codigo K, 0x10 dados K, 0x18 dados U (DPL3), 0x20 codigo U (DPL3), 0x28 TSS (2 slots).
const GDT_TEMPLATE: [u64; 7] = [0, 0x00AF_9A00_0000_FFFF, 0x00CF_9200_0000_FFFF, 0x00CF_F200_0000_FFFF, 0x00AF_FA00_0000_FFFF, 0, 0];
static mut GDTS: [[u64; 7]; crate::sched::smp::MAX_CPUS] = [GDT_TEMPLATE; crate::sched::smp::MAX_CPUS];

#[repr(C, packed)]
struct TablePtr { limit: u16, base: u64 }

/// BSP: pinta as pilhas, carrega GDT/TSS do processador 0 e liga o `GS` ao bloco por CPU.
pub unsafe fn init_gdt_tss() { unsafe {
    let kbase = addr_of_mut!(KERNEL_STACK.stack) as *mut u64;
    for i in 0..KERNEL_STACK_SIZE / 8 { core::ptr::write_volatile(kbase.add(i), PAINT); }
    let ktop = addr_of!(KERNEL_STACK.stack) as u64 + 32768;
    let itop = addr_of!(IST1_STACK.stack) as u64 + 8192;
    // Pinta todas as pilhas dedicadas para permitir medir uso e detectar proximidade da guarda.
    let task_base = addr_of_mut!(TASK_STACKS) as *mut GuardedStack<TASK_STACK_SIZE>;
    for slot in 0..TASK_STACK_COUNT {
        let stack = addr_of_mut!((*task_base.add(slot)).stack) as *mut u64;
        for i in 0..TASK_STACK_SIZE / 8 { core::ptr::write_volatile(stack.add(i), PAINT); }
    }
    load_gdt_tss(0, ktop, itop);
    bind_percpu(0);
    (*addr_of_mut!(PERCPU[0])).kernel_rsp = ktop;
    PERCPU_READY.store(true, core::sync::atomic::Ordering::Release);
}}

/// AP: GDT/TSS proprios (RSP0 = topo da pilha principal; IST1 = a do AP) e `GS` no seu bloco.
pub unsafe fn init_gdt_tss_ap(cpu: usize) { unsafe {
    let top = ap_stack_top(cpu);
    let itop = addr_of!(AP_IST1_STACKS[cpu - 1].stack) as u64 + 8192;
    load_gdt_tss(cpu, top, itop);
    bind_percpu(cpu);
    (*addr_of_mut!(PERCPU[cpu])).kernel_rsp = top;
}}

unsafe fn load_gdt_tss(cpu: usize, rsp0: u64, ist1: u64) { unsafe {
    let tss = addr_of_mut!(TSSS[cpu]);
    addr_of_mut!((*tss).rsp).write_unaligned([rsp0, 0, 0]);          // RSP0: excecoes vindas do Ring 3
    addr_of_mut!((*tss).ist).write_unaligned([ist1, 0, 0, 0, 0, 0, 0]); // IST1: #DF, NMI, #MC
    addr_of_mut!((*tss).iomap_base).write_unaligned(core::mem::size_of::<Tss>() as u16); // sem bitmap => Ring 3 sem E/S
    let base = tss as u64;
    let limit = core::mem::size_of::<Tss>() as u64 - 1;
    let low = (limit & 0xffff) | ((base & 0xff_ffff) << 16) | (0x89u64 << 40) | (((limit >> 16) & 0xf) << 48) | (((base >> 24) & 0xff) << 56);
    let gdt = addr_of_mut!(GDTS[cpu]);
    (*gdt)[5] = low;
    (*gdt)[6] = base >> 32;
    let ptr = TablePtr { limit: (core::mem::size_of::<[u64; 7]>() - 1) as u16, base: gdt as u64 };
    asm!(
        "lgdt [{p}]",
        "push 0x08",
        "lea {t}, [rip + 2f]",
        "push {t}",
        "retfq",
        "2:",
        "mov ax, 0x10",
        "mov ds, ax",
        "mov es, ax",
        "mov ss, ax",
        "xor eax, eax",
        "mov fs, ax",
        "mov gs, ax",
        "mov ax, 0x28",
        "ltr ax",
        p = in(reg) &ptr, t = out(reg) _, out("rax") _,
    );
}}

// ------------------------------------------------------------------------ IDT
#[repr(C)]
#[derive(Clone, Copy)]
struct IdtEntry { off_lo: u16, sel: u16, ist: u8, attr: u8, off_mid: u16, off_hi: u32, zero: u32 }
static mut IDT: [IdtEntry; 256] = [IdtEntry { off_lo: 0, sel: 0, ist: 0, attr: 0, off_mid: 0, off_hi: 0, zero: 0 }; 256];

pub unsafe fn init_idt() { unsafe {
    for v in 0..33usize {
        let h = isr_table[v];
        let ist = if v == 2 || v == 8 || v == 18 { 1 } else { 0 };
        IDT[v] = IdtEntry { off_lo: h as u16, sel: 0x08, ist, attr: 0x8E, off_mid: (h >> 16) as u16, off_hi: (h >> 32) as u32, zero: 0 };
    }
    // C27.4: todo vetor tem porta; os sem dono so dao o fim de interrupcao e contam (ver `exceptions::stray`)
    for v in 33..256usize {
        let h = addr_of!(isr_stray_stubs) as u64 + (v as u64 - 33) * 8;
        IDT[v] = IdtEntry { off_lo: h as u16, sel: 0x08, ist: 0, attr: 0x8E, off_mid: (h >> 16) as u16, off_hi: (h >> 32) as u32, zero: 0 };
    }
    // C3.129: APIC local (timer dos APs, "acorde", "pare" e espuria)
    // C3.130: e a interrupcao de dispositivo (MSI)
    for (k, v) in [crate::sched::smp::VEC_TIMER, crate::sched::smp::VEC_KICK, crate::sched::smp::VEC_HALT, crate::sched::smp::VEC_SPURIOUS, crate::arch::x86_64::msi::VEC_DEVICE, 0x2e, 0x2f].iter().enumerate() {
        let h = isr_extra[k];
        IDT[*v as usize] = IdtEntry { off_lo: h as u16, sel: 0x08, ist: 0, attr: 0x8E, off_mid: (h >> 16) as u16, off_hi: (h >> 32) as u32, zero: 0 };
    }
    load_idt();
}}

/// Carrega a IDT (compartilhada por todos os processadores).
pub unsafe fn load_idt() { unsafe {
    let ptr = TablePtr { limit: (core::mem::size_of::<[IdtEntry; 256]>() - 1) as u16, base: addr_of!(IDT) as u64 };
    asm!("lidt [{}]", in(reg) &ptr, options(readonly, nostack));
}}

/// Remapeia o PIC legado para os vetores 0x20..0x2F e libera SOMENTE a IRQ0 (PIT).
/// Interrupcoes so chegam com o CPU em Ring 3 (IF=1 so existe la; no kernel IF=0).
pub unsafe fn init_pic_pit(hz: u32) { unsafe {
    outb(0x21, 0xFF); outb(0xA1, 0xFF);
    outb(0x20, 0x11); outb(0xA0, 0x11); // ICW1
    outb(0x21, 0x20); outb(0xA1, 0x28); // ICW2: offsets
    outb(0x21, 0x04); outb(0xA1, 0x02); // ICW3
    outb(0x21, 0x01); outb(0xA1, 0x01); // ICW4
    // IRQ0 (PIT), IRQ2 (cascade) e IRQ14 (ATA primario). Todas as demais ficam mascaradas.
    // A IRQ14 e habilitada apenas para registrar conclusoes; o driver valida o status em Ring 3.
    outb(0x21, 0xFA); outb(0xA1, 0xBF);
    let div = (1_193_182 / hz).clamp(1, 65535) as u16;
    outb(0x43, 0x36); // canal 0, lo/hi, modo 3 (onda quadrada)
    outb(0x40, div as u8); outb(0x40, (div >> 8) as u8);
}}
pub unsafe fn eoi_master() { unsafe { outb(0x20, 0x20); }}
pub unsafe fn eoi_ata_slave() { unsafe { outb(0xA0, 0x20); outb(0x20, 0x20); }}

// -------------------------------------------------------------------- SYSCALL
pub unsafe fn init_syscall() { unsafe {
    wrmsr(MSR_EFER, rdmsr(MSR_EFER) | EFER_SCE | EFER_NXE);
    // STAR[47:32]=0x08 (CS do kernel; SS=0x10). STAR[63:48]=0x13: SYSRET => SS=0x1b, CS=0x23.
    wrmsr(MSR_STAR, (0x13u64 << 48) | (0x08u64 << 32));
    wrmsr(MSR_LSTAR, syscall_entry as *const () as usize as u64);
    // Limpa IF, DF, TF, NT e AC ao entrar no kernel.
    wrmsr(MSR_FMASK, (1 << 9) | (1 << 10) | (1 << 8) | (1 << 14) | (1 << 18));
}}

/// Liga NXE e, se o CPU suportar, SMEP (kernel nunca executa paginas de usuario).
pub unsafe fn enable_cpu_protections() -> (bool, bool) { unsafe {
    wrmsr(MSR_EFER, rdmsr(MSR_EFER) | EFER_NXE);
    let smep = core::arch::x86_64::__cpuid(0).eax >= 7 && core::arch::x86_64::__cpuid_count(7, 0).ebx & (1 << 7) != 0;
    if smep { write_cr4(read_cr4() | CR4_SMEP); }
    (rdmsr(MSR_EFER) & EFER_NXE != 0, smep)
}}

/// Programa a PAT para que o indice 4 (bit PAT da pagina, PCD=0, PWT=0) seja WRITE-COMBINING. Devolve se a CPU tem PAT.
/// Os demais indices ficam como o padrao do Intel (WB, WT, UC-, UC).
pub unsafe fn enable_pat_wc() -> bool { unsafe {
    if core::arch::x86_64::__cpuid(1).edx & (1 << 16) == 0 { return false; }
    wrmsr(0x277, 0x0007_0401_0007_0406);
    true
}}

/// Liga x87/SSE para o Ring 3: CR0.EM=0, CR0.MP=1, CR4.OSFXSR=1, CR4.OSXMMEXCPT=1.
/// O proprio kernel continua sem SSE (alvo `x86_64-unknown-none`): nunca usa XMM.
pub unsafe fn enable_sse() -> bool { unsafe {
    if core::arch::x86_64::__cpuid(1).edx & (1 << 25) == 0 || core::arch::x86_64::__cpuid(1).edx & (1 << 24) == 0 { return false; } // SSE e FXSR
    write_cr0((read_cr0() & !(1 << 2)) | (1 << 1));
    write_cr4(read_cr4() | (1 << 9) | (1 << 10));
    true
}}

/// Salva/restaura o estado x87+SSE (512 bytes, alinhado em 16).
pub unsafe fn fx_save(area: *mut crate::proc::task::FxArea) { unsafe { asm!("fxsave64 [{}]", in(reg) area, options(nostack)); }}
pub unsafe fn fx_restore(area: *mut crate::proc::task::FxArea) { unsafe { asm!("fxrstor64 [{}]", in(reg) area, options(nostack)); }}

/// Espera a proxima interrupcao (tick do PIT) com interrupcoes habilitadas so durante o `hlt`.
/// C27.4: fim de interrupcao da linha `irq` do PIC so se ele a marca em servico. Uma espuria (7 ou 15) nao e marcada e
/// nao pode levar EOI; a 15 espuria ainda passou pela linha 2 do mestre, que precisa do dela.
pub unsafe fn pic_eoi_if_in_service(irq: u8) { unsafe {
    let cmd = if irq >= 8 { 0xA0u16 } else { 0x20 };
    outb(cmd, 0x0B); // OCW3: ler o registrador "em servico"
    if inb(cmd) & (1 << (irq & 7)) != 0 { outb(cmd, 0x20); }
    if irq >= 8 { outb(0x20, 0x20); }
}}
pub unsafe fn idle_once() { unsafe { asm!("sti; hlt; cli", options(nomem, nostack)); }}
/// C27.2: abre a janela de interrupção por um instante, sem dormir (`hlt` dormiria para sempre se nenhuma chegasse; aqui
/// quem chama confere um prazo pelo TSC a cada volta).
pub unsafe fn enable_interrupts_and_pause() { unsafe {
    // um laço curto com as interrupções ligadas (no QEMU sem KVM a interrupção só entra entre blocos de código: um
    // `sti; pause; cli` seguido cabia num bloco só e nunca deixava o tique entrar)
    asm!("sti", "mov {n:e}, 256", "2:", "pause", "dec {n:e}", "jnz 2b", "cli", n = out(reg) _, options(nomem, nostack));
}}

// ------------------------------------------------------------- quadros de trap
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TrapFrame {
    pub r15: u64, pub r14: u64, pub r13: u64, pub r12: u64, pub r11: u64, pub r10: u64, pub r9: u64, pub r8: u64,
    pub rdi: u64, pub rsi: u64, pub rbp: u64, pub rbx: u64, pub rdx: u64, pub rcx: u64, pub rax: u64,
    pub vector: u64, pub error: u64, pub rip: u64, pub cs: u64, pub rflags: u64, pub rsp: u64, pub ss: u64,
}

// ABI contract shared with trap.S: the CPU frame is present in full when an IRQ
// arrives from Ring 3. Keep these offsets synchronized with isr_common pushes.
const _: () = {
    assert!(core::mem::size_of::<TrapFrame>() == 22 * 8);
    assert!(core::mem::offset_of!(TrapFrame, r15) == 0);
    assert!(core::mem::offset_of!(TrapFrame, rax) == 14 * 8);
    assert!(core::mem::offset_of!(TrapFrame, vector) == 15 * 8);
    assert!(core::mem::offset_of!(TrapFrame, rip) == 17 * 8);
    assert!(core::mem::offset_of!(TrapFrame, rsp) == 20 * 8);
};

impl TrapFrame {
    /// True only for an interrupt/exception that interrupted user mode.
    #[inline]
    pub const fn from_user(&self) -> bool { self.cs & 3 == 3 }
}

#[allow(unused_imports)]
pub use crate::proc::task::SyscallFrame;

pub const EXCEPTION_NAMES: [&str; 33] = [
    "#DE divide error", "#DB debug", "NMI", "#BP breakpoint", "#OF overflow", "#BR bound range", "#UD invalid opcode",
    "#NM device n/a", "#DF double fault", "coprocessor overrun", "#TS invalid TSS", "#NP segment not present",
    "#SS stack fault", "#GP general protection", "#PF page fault", "reserved", "#MF x87", "#AC alignment check",
    "#MC machine check", "#XM SIMD", "#VE virtualization", "#CP control protection", "reserved", "reserved",
    "reserved", "reserved", "reserved", "reserved", "#HV hypervisor", "#VC vmm comm", "#SX security", "reserved",
    "IRQ0 timer (watchdog)",
];

/// RSP de usuario no momento do SYSCALL em curso (valido dentro do tratador de syscall).
pub fn syscall_user_rsp() -> u64 { unsafe { core::ptr::read_volatile(addr_of!((*percpu_mut()).user_rsp)) } }
/// C3.129: guarda/le o ID da APIC deste processador (diagnostico e IPIs).
pub fn set_apic_id(id: u32) { unsafe { (*percpu_mut()).apic_id = id as u64; } }
pub fn apic_id_of(cpu: usize) -> u32 { unsafe { (*addr_of!(PERCPU[cpu])).apic_id as u32 } }

/// Desliga a maquina pelas portas ACPI/PM de emuladores (QEMU, Bochs, VirtualBox). Em hardware real
/// isso exigiria interpretar as tabelas ACPI (nao implementado): ai o kernel apenas para a CPU.
pub fn power_off() -> ! {
    unsafe {
        outw(0x604, 0x2000);  // QEMU (PIIX4 PM)
        outw(0xB004, 0x2000); // Bochs / QEMU antigo
        outw(0x4004, 0x3400); // VirtualBox
    }
    halt_forever()
}

/// Reinicia: pulso de reset pelo controlador 8042; se nao funcionar, provoca triple fault (IDT vazia).
pub fn reboot() -> ! {
    unsafe {
        for _ in 0..100_000 { if inb(0x64) & 2 == 0 { break; } }
        outb(0x64, 0xFE);
        let null_idt = [0u8; 10];
        asm!("lidt [{0}]; int3", in(reg) null_idt.as_ptr(), options(noreturn));
    }
}

pub fn halt_forever() -> ! {
    loop { unsafe { asm!("cli; hlt", options(nomem, nostack)); } }
}

/// C3.129: estado de controle do BSP copiado nos APs (mesmas protecoes, SSE, PAT e EFER).
#[derive(Clone, Copy, Default)]
pub struct CpuControl { pub cr0: u64, pub cr4: u64, pub efer: u64, pub pat: u64 }
pub unsafe fn read_control() -> CpuControl { unsafe {
    CpuControl { cr0: read_cr0(), cr4: read_cr4(), efer: rdmsr(MSR_EFER), pat: if core::arch::x86_64::__cpuid(1).edx & (1 << 16) != 0 { rdmsr(0x277) } else { 0 } }
}}
pub unsafe fn write_control(c: CpuControl) { unsafe {
    wrmsr(MSR_EFER, c.efer);
    if c.pat != 0 { wrmsr(0x277, c.pat); }
    write_cr4(c.cr4);
    write_cr0(c.cr0);
}}


#[cfg(test)]
mod continuation_audit_tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    #[test]
    fn cooperative_resume_audit_requires_all_stack_and_abi_invariants() {
        let good = KernelResumeAudit {
            slot_valid: true,
            stack_layout_valid: true,
            continuation_stack_ready: true,
            saved_kernel_rsp_in_bounds: true,
            saved_kernel_frame_in_bounds: true,
            saved_kernel_rsp_aligned: true,
            caller_rsp_present: true,
            caller_rsp_inside_run_stack: true,
            caller_return_address_in_bounds: true,
            caller_rsp_abi_aligned: true,
        };
        assert!(good.is_coherent_for_cooperative_resume());
        assert!(!KernelResumeAudit::default().is_coherent_for_cooperative_resume());
        let mut bad = good;
        bad.saved_kernel_frame_in_bounds = false;
        assert!(!bad.is_coherent_for_cooperative_resume());
        bad = good;
        bad.caller_rsp_abi_aligned = false;
        assert!(!bad.is_coherent_for_cooperative_resume());
        bad = good;
        bad.stack_layout_valid = false;
        assert!(!bad.is_coherent_for_cooperative_resume());
    }

    #[test]
    fn resume_audit_rejects_missing_return_address_or_unready_continuation() {
        let mut audit = KernelResumeAudit {
            slot_valid: true,
            stack_layout_valid: true,
            continuation_stack_ready: true,
            saved_kernel_rsp_in_bounds: true,
            saved_kernel_frame_in_bounds: true,
            saved_kernel_rsp_aligned: true,
            caller_rsp_present: true,
            caller_rsp_inside_run_stack: true,
            caller_return_address_in_bounds: true,
            caller_rsp_abi_aligned: true,
        };
        audit.caller_return_address_in_bounds = false;
        assert!(!audit.is_coherent_for_cooperative_resume());
        audit.caller_return_address_in_bounds = true;
        audit.continuation_stack_ready = false;
        assert!(!audit.is_coherent_for_cooperative_resume());
    }

    #[test]
    fn stack_regions_use_half_open_bounds_and_allow_adjacent_regions() {
        let left = StackRegionAudit { bottom: 0x1000, top: 0x2000 };
        let right = StackRegionAudit { bottom: 0x2000, top: 0x3000 };
        assert!(left.is_well_formed());
        assert!(right.is_well_formed());
        assert!(left.is_disjoint(right));
        assert!(left.contains(0x1000));
        assert!(left.contains(0x1FFF));
        assert!(!left.contains(0x2000));
    }

    #[test]
    fn stack_regions_reject_overlap_and_empty_or_reversed_ranges() {
        let a = StackRegionAudit { bottom: 0x1000, top: 0x2100 };
        let overlap = StackRegionAudit { bottom: 0x2000, top: 0x3000 };
        let empty = StackRegionAudit { bottom: 0x3000, top: 0x3000 };
        let reversed = StackRegionAudit { bottom: 0x4000, top: 0x3000 };
        assert!(!a.is_disjoint(overlap));
        assert!(!empty.is_well_formed());
        assert!(!reversed.is_well_formed());
    }

    #[test]
    fn real_task_slot_has_three_disjoint_aligned_stacks() {
        let audit = unsafe { audit_task_stack_layout(0) };
        assert!(audit.slot_valid);
        assert!(audit.all_well_formed);
        assert!(audit.all_pairwise_disjoint);
        assert!(audit.tops_16_byte_aligned);
        assert_eq!(audit.entry.top - audit.entry.bottom, TASK_STACK_SIZE as u64);
        assert_eq!(audit.continuation.top - audit.continuation.bottom, TASK_STACK_SIZE as u64);
        assert_eq!(audit.rust_run.top - audit.rust_run.bottom, TASK_STACK_SIZE as u64);
    }

    #[test]
    fn invalid_task_slot_has_no_stack_layout() {
        let audit = unsafe { audit_task_stack_layout(TASK_STACK_COUNT) };
        assert_eq!(audit, TaskStackLayoutAudit::default());
    }

    #[test]
    fn stack_range_is_half_open_and_rejects_zero_or_top() {
        assert!(!address_in_stack(0, 0x1000, 0x2000));
        assert!(address_in_stack(0x1000, 0x1000, 0x2000));
        assert!(address_in_stack(0x1FFF, 0x1000, 0x2000));
        assert!(!address_in_stack(0x2000, 0x1000, 0x2000));
        assert!(!address_in_stack(0x0FFF, 0x1000, 0x2000));
    }
}
