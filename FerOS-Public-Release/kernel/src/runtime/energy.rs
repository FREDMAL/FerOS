//! C25: estado de energia em execução. As regras puras ficam em `sched::energia`.
//!
//! - a dica de energia que a interface manda (`SYS_POWER_HINT`): tela apagada, bateria, modo;
//! - se existe controlador PS/2 (8042): sem ele o processador 0 não precisa conferir a cada 10 ms;
//! - quantas vezes cada processador saiu do repouso (o Monitor mostra acordadas por segundo);
//! - a energia medida pelo próprio processador (RAPL: pacote, núcleos e gráficos), só nos modelos em que esses MSRs
//!   existem (Skylake/Kaby Lake, os mesmos da residência do pacote): ler um MSR que não existe derruba o kernel.
use crate::sched::energia as en;
use crate::sched::smp::MAX_CPUS;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

static HINT: AtomicU32 = AtomicU32::new(0);
static PS2: AtomicBool = AtomicBool::new(true);
static WAKES: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
/// Quantas vezes a dica mudou (diagnóstico).
static HINT_CHANGES: AtomicU32 = AtomicU32::new(0);

const MSR_RAPL_POWER_UNIT: u32 = 0x606;
const MSR_PKG_ENERGY_STATUS: u32 = 0x611;
const MSR_PP0_ENERGY_STATUS: u32 = 0x639;
const MSR_PP1_ENERGY_STATUS: u32 = 0x641;

pub fn hint() -> u32 { HINT.load(Ordering::Relaxed) }

/// Troca a dica; devolve a anterior. O EPP segue na hora (este processador) e nos outros na próxima acordada.
pub fn set_hint(h: u32) -> u32 {
    let h = h & en::H_VALID;
    let old = HINT.swap(h, Ordering::AcqRel);
    if old != h {
        HINT_CHANGES.fetch_add(1, Ordering::Relaxed);
        super::cpufreq::set_epp(en::epp(h));
        super::cpufreq::set_cap(en::cap_to_min(h));
        super::cpufreq::set_floor(en::floor(h)); // C27.6
        if (old ^ h) & en::H_DEEP_SLEEP != 0 && en::deep_sleep(h) {
            kprintln!("[ENERGIA] sono profundo: frequencia no ponto mais eficiente, grade de {} ms, processador 0 a cada {} ms", en::GRID_DEEP_MS, en::bsp_period_ms(true, PS2.load(Ordering::Relaxed), h));
        } else if (old ^ h) & en::H_SCREEN_OFF != 0 {
            kprintln!("[ENERGIA] tela {}; EPP {:#x}, grade de acordadas {} ms", if h & en::H_SCREEN_OFF != 0 { "apagada" } else { "acesa" }, en::epp(h), if h & en::H_SCREEN_OFF != 0 { en::GRID_OFF_MS } else { en::GRID_ON_MS });
        }
    }
    old
}

pub fn set_ps2(present: bool) {
    PS2.store(present, Ordering::Relaxed);
    if !present { kprintln!("[ENERGIA] sem controlador PS/2: o processador 0 confere a cada 100 ms (antes 10)"); }
}

/// De quanto em quanto tempo (ms) o processador 0 confere o 8042 e o fim do grupo.
pub fn bsp_period_ms(group_active: bool) -> u64 { en::bsp_period_ms(group_active, PS2.load(Ordering::Relaxed), hint()) }

/// Uma saída do repouso neste processador.
#[inline]
pub fn note_wake(cpu: usize) { if cpu < MAX_CPUS { WAKES[cpu].fetch_add(1, Ordering::Relaxed); } }

/// Para o Monitor (`SYS_ENERGY`, 64 bytes): `dica u32 | flags u32 (bit 0 RAPL, bit 1 PS/2) | acordadas u64 | tsc u64 |
/// unidade u32 (bits 12:8 do MSR 0x606) | EPP u32 | pacote u64 | núcleos u64 | gráficos u64 | trocas da dica u32 | 0 u32`.
/// Os contadores de energia são os brutos de 32 bits (dão a volta; quem lê compara duas leituras).
pub fn wire() -> [u8; 64] {
    let mut w = [0u8; 64];
    let rapl = super::cidle::known_model();
    let flags = rapl as u32 | (PS2.load(Ordering::Relaxed) as u32) << 1;
    let wakes: u64 = WAKES.iter().map(|x| x.load(Ordering::Relaxed)).sum();
    w[0..4].copy_from_slice(&hint().to_le_bytes());
    w[4..8].copy_from_slice(&flags.to_le_bytes());
    w[8..16].copy_from_slice(&wakes.to_le_bytes());
    w[16..24].copy_from_slice(&unsafe { core::arch::x86_64::_rdtsc() }.to_le_bytes());
    w[28..32].copy_from_slice(&(super::cpufreq::epp() as u32).to_le_bytes());
    if rapl {
        // SEGURANCA: modelo conhecido (Skylake/Kaby Lake), onde os MSRs de RAPL existem
        let rd = |m: u32| unsafe { crate::arch::x86_64::cpu::rdmsr(m) };
        let unit = ((rd(MSR_RAPL_POWER_UNIT) >> 8) & 0x1F) as u32;
        w[24..28].copy_from_slice(&unit.to_le_bytes());
        w[32..40].copy_from_slice(&(rd(MSR_PKG_ENERGY_STATUS) & 0xFFFF_FFFF).to_le_bytes());
        w[40..48].copy_from_slice(&(rd(MSR_PP0_ENERGY_STATUS) & 0xFFFF_FFFF).to_le_bytes());
        w[48..56].copy_from_slice(&(rd(MSR_PP1_ENERGY_STATUS) & 0xFFFF_FFFF).to_le_bytes());
    }
    w[56..60].copy_from_slice(&HINT_CHANGES.load(Ordering::Relaxed).to_le_bytes());
    w
}
