//! C22.9: **repouso profundo dos processadores** (MWAIT com dica de C-state).
//!
//! Até aqui o ocioso usava `hlt`. No Kaby Lake o `hlt` leva o núcleo só a C1/C1E. Como nenhum núcleo passa de C1, o
//! pacote também não desce para os estados fundos (PC6, PC8 e abaixo), e o tablet sem ventoinha esquentava parado.
//! Com `MWAIT` e a dica certa o núcleo vai a C6 (desliga e guarda o estado), e o pacote pode descer junto.
//!
//! Regras (as mesmas do `intel_idle` do Linux):
//! - só em processador Intel com MONITOR/MWAIT (CPUID.01H:ECX[3]) e com a extensão de interrupção (CPUID.05H:ECX[1]);
//! - mais fundo que C1 só com ARAT (CPUID.06H:EAX[2]): sem ele, o timer da APIC para em C3 ou abaixo, e o tique
//!   sob demanda nunca acordaria o processador;
//! - a dica vem da tabela de subestados do CPUID.05H:EDX: se o processador não lista o estado, usa o mais fundo que
//!   ele lista abaixo do pedido.
//! `fer.cstate=1` volta ao `hlt`; `fer.cstate=2` usa MWAIT em C1. `fer.cstate=3|6|7|8|10` escolhe o mais fundo; o padrão é 6, o C6 do núcleo.
//! O pacote decide sozinho até onde desce. Os contadores de residência do pacote vão para o Monitor (`SYS_CPU_IDLE`),
//! só nos modelos em que esses MSRs existem: ler um MSR que não existe derruba o kernel.
use core::arch::x86_64::__cpuid;
use core::sync::atomic::{AtomicU32, Ordering};

pub const F_MWAIT: u32 = 1 << 0;
pub const F_ARAT: u32 = 1 << 1;
/// Contadores de residência do pacote C2, C3, C6 e C7.
pub const F_RES: u32 = 1 << 2;
/// Contadores C8, C9 e C10 (só nos modelos de baixo consumo, U/Y).
pub const F_RES_LOW: u32 = 1 << 3;
pub const F_OFF: u32 = 1 << 4;

/// Dica do MWAIT em uso; `u32::MAX` = `hlt`.
static HINT: AtomicU32 = AtomicU32::new(u32::MAX);
static FLAGS: AtomicU32 = AtomicU32::new(0);
static LEAF5_EDX: AtomicU32 = AtomicU32::new(0);

/// MSRs de residência do pacote: C2, C3, C6, C7, C8, C9, C10.
const PKG_RES: [u32; 7] = [0x60D, 0x3F8, 0x3F9, 0x3FA, 0x630, 0x631, 0x632];

pub use crate::sched::cstate::pick_hint;

// `__cpuid` é seguro nos compiladores novos e `unsafe` nos antigos: o bloco fica para os dois
#[allow(unused_unsafe)]
pub fn init(depth: u32) {
    let v = unsafe { __cpuid(0) };
    let intel = v.ebx == u32::from_le_bytes(*b"Genu") && v.edx == u32::from_le_bytes(*b"ineI") && v.ecx == u32::from_le_bytes(*b"ntel");
    if !intel || v.eax < 6 { kprintln!("[CPU] repouso: hlt (processador sem CPUID de energia Intel)"); return; }
    let l1 = unsafe { __cpuid(1) };
    let (family, model) = ((l1.eax >> 8) & 0xF, ((l1.eax >> 4) & 0xF) | ((l1.eax >> 12) & 0xF0));
    let l5 = unsafe { __cpuid(5) };
    let arat = unsafe { __cpuid(6) }.eax & (1 << 2) != 0;
    let mut f = 0;
    if l1.ecx & (1 << 3) != 0 && l5.ecx & 0b11 == 0b11 { f |= F_MWAIT; }
    if arat { f |= F_ARAT; }
    // residência do pacote: Skylake/Kaby Lake (U/Y também têm C8 a C10)
    if family == 6 && matches!(model, 0x4E | 0x5E | 0x8E | 0x9E) { f |= F_RES; }
    if family == 6 && matches!(model, 0x4E | 0x8E) { f |= F_RES_LOW; }
    LEAF5_EDX.store(l5.edx, Ordering::Relaxed);
    if depth <= 1 { f |= F_OFF; }
    // os estados fundos só nos modelos conhecidos (Skylake/Kaby Lake: as dicas da tabela são as do `intel_idle`); nos
    // outros, `hlt` (ou MWAIT C1 se pedido com fer.cstate=2)
    let known = family == 6 && matches!(model, 0x4E | 0x5E | 0x8E | 0x9E);
    let hint = if f & F_MWAIT == 0 { None } else if depth > 2 && !known { None } else { pick_hint(depth, l5.edx, arat) };
    FLAGS.store(f, Ordering::Relaxed);
    if let Some(h) = hint { HINT.store(h, Ordering::Relaxed); }
    match hint {
        Some(h) => kprintln!("[CPU] repouso: MWAIT dica {:#x} (pedido C{}, CPUID.05H:EDX {:#010x}, ARAT {}, modelo {:#x})", h, depth, l5.edx, arat, model),
        None => kprintln!("[CPU] repouso: hlt (pedido C{}, MWAIT {}, CPUID.05H:EDX {:#010x}, ARAT {}, modelo {:#x})", depth, f & F_MWAIT != 0, l5.edx, arat, model),
    }
}

/// Repousa até uma interrupção ou até alguém escrever em `*watch` (o sinal de "acorde" deste processador).
/// Chamado com as interrupções desligadas; volta com elas desligadas.
pub fn idle(watch: *const u8) {
    let h = HINT.load(Ordering::Relaxed);
    if h == u32::MAX { unsafe { crate::arch::x86_64::cpu::idle_once(); } return; }
    // SEGURANCA: MONITOR/MWAIT existem (F_MWAIT); `watch` aponta para um AtomicBool estático deste processador
    unsafe {
        core::arch::asm!("monitor", in("rax") watch, in("ecx") 0u32, in("edx") 0u32, options(nostack, preserves_flags));
        if core::ptr::read_volatile(watch) != 0 { return; }
        // `sti` só vale depois da instrução seguinte: uma interrupção pendente acorda o MWAIT (nada se perde)
        core::arch::asm!("sti; mwait; cli", in("eax") h, in("ecx") 0u32, options(nostack));
    }
}

/// C25: modelo conhecido (Skylake/Kaby Lake): os MSRs de residência do pacote e de energia (RAPL) existem.
pub fn known_model() -> bool { FLAGS.load(Ordering::Relaxed) & F_RES != 0 }

/// Para o Monitor: `[modo (0 hlt, 1 mwait), dica, flags, CPUID.05H:EDX]` e a residência do pacote (ciclos do TSC).
pub fn wire() -> [u8; 80] {
    let mut w = [0u8; 80];
    let h = HINT.load(Ordering::Relaxed);
    let f = FLAGS.load(Ordering::Relaxed);
    w[0..4].copy_from_slice(&((h != u32::MAX) as u32).to_le_bytes());
    w[4..8].copy_from_slice(&(if h == u32::MAX { 0 } else { h }).to_le_bytes());
    w[8..12].copy_from_slice(&f.to_le_bytes());
    w[12..16].copy_from_slice(&LEAF5_EDX.load(Ordering::Relaxed).to_le_bytes());
    w[16..24].copy_from_slice(&unsafe { core::arch::x86_64::_rdtsc() }.to_le_bytes());
    for (i, &msr) in PKG_RES.iter().enumerate() {
        let ok = if i < 4 { f & F_RES != 0 } else { f & F_RES_LOW != 0 };
        // SEGURANCA: só nos modelos em que o MSR existe (F_RES / F_RES_LOW)
        let v = if ok { unsafe { crate::arch::x86_64::cpu::rdmsr(msr) } } else { 0 };
        w[24 + i * 8..32 + i * 8].copy_from_slice(&v.to_le_bytes());
    }
    w
}

