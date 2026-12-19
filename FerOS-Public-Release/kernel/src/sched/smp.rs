//! C3.129: o kernel nos **4 threads** (SMP). Até a C3.128 só o processador de boot (BSP) trabalhava; os outros três
//! threads do Pentium 4415Y ficavam parados desde o firmware.
//!
//! Desenho (o mesmo caminho que o Linux 2.0 e o FreeBSD 5 usaram para sair do single-core):
//! * **Trava global do kernel** (`BigLock`): código do kernel roda com ela; Ring 3 roda sem ela. Então processos
//!   rodam **em paralelo** nos 4 threads (GUI desenhando, rede fazendo TLS, FerMedia decodificando), e o kernel continua
//!   com a mesma lógica de um processador só, sem corrida nas tabelas globais.
//! * Cada processador tem a sua pilha, TSS, GDT, IST, estado de syscall (via `GS`), timer e quantum.
//! * Um processo roda em no máximo um processador por vez (`Sched` marca quem está rodando).
//!
//! Este arquivo só tem regras PURAS (testadas no host): leitura da MADT, escolha da página do trampolim, a trava
//! recursiva com fila (ticket), a calibração do timer da APIC e a leitura da linha do kernel.
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Teto de processadores que o Fer liga. C3.133: 32 (era 8). As mascaras por processador sao `u32`: 32 cabe exato.
pub const MAX_CPUS: usize = 32;

/// Vetores da APIC local (acima dos 32 da CPU e dos 16 do PIC remapeado em 0x20..0x2F).
pub const VEC_TIMER: u8 = 0xF0;
/// "Acorde": tira um processador ocioso do `hlt` porque apareceu trabalho.
pub const VEC_KICK: u8 = 0xF1;
/// Pare: outro processador entrou em pânico.
pub const VEC_HALT: u8 = 0xF2;
pub const VEC_SPURIOUS: u8 = 0xFF;

/// Processadores listados na MADT (tabela "APIC" do ACPI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Madt {
    /// Endereço físico da APIC local (com o "override" de 64 bits aplicado).
    pub lapic_addr: u64,
    /// IDs de APIC dos processadores HABILITADOS, na ordem da tabela, sem repetição.
    pub ids: [u32; MAX_CPUS],
    pub n: usize,
    /// Habilitados que passaram do teto `MAX_CPUS`.
    pub over_cap: usize,
    /// Entradas desabilitadas (o firmware lista slots vazios).
    pub disabled: usize,
}

/// Lê a MADT inteira (`t` = a tabela com cabeçalho). `None` se a assinatura, o tamanho ou a soma não baterem.
pub fn parse_madt(t: &[u8]) -> Option<Madt> {
    if t.len() < 44 || &t[..4] != b"APIC" { return None; }
    let len = u32::from_le_bytes(t[4..8].try_into().ok()?) as usize;
    if len < 44 || len > t.len() { return None; }
    if t[..len].iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 { return None; }
    let mut m = Madt { lapic_addr: u32::from_le_bytes(t[36..40].try_into().ok()?) as u64, ids: [0; MAX_CPUS], n: 0, over_cap: 0, disabled: 0 };
    let add = |m: &mut Madt, id: u32, flags: u32| {
        if flags & 1 == 0 { m.disabled += 1; return; }
        if m.ids[..m.n].contains(&id) { return; }
        if m.n < MAX_CPUS { m.ids[m.n] = id; m.n += 1; } else { m.over_cap += 1; }
    };
    let mut p = 44usize;
    while p + 2 <= len {
        let (ty, l) = (t[p], t[p + 1] as usize);
        if l < 2 || p + l > len { return None; }
        let e = &t[p..p + l];
        match ty {
            0 if l >= 8 => {
                let id = e[3] as u32;
                if id != 0xFF { add(&mut m, id, u32::from_le_bytes(e[4..8].try_into().ok()?)); }
            }
            9 if l >= 16 => add(&mut m, u32::from_le_bytes(e[4..8].try_into().ok()?), u32::from_le_bytes(e[8..12].try_into().ok()?)),
            5 if l >= 12 => m.lapic_addr = u64::from_le_bytes(e[4..12].try_into().ok()?),
            _ => {}
        }
        p += l;
    }
    Some(m)
}

/// Página de 4 KiB abaixo de 1 MiB para o código de partida dos APs (o SIPI só aponta para lá: vetor = página >> 12).
/// Tem de estar inteira dentro de RAM livre (`ram`) e fora de tudo em `reserved` (MBI, módulos, EFI Runtime). Fica
/// fora da página 0 (tabela de interrupções do modo real e área do BIOS). Prefere 0x8000, a clássica.
pub fn pick_trampoline(ram: &[(u64, u64)], reserved: &[(u64, u64)]) -> Option<u64> {
    let ok = |p: u64| {
        let e = p + 0x1000;
        ram.iter().any(|&(a, b)| a <= p && e <= b) && !reserved.iter().any(|&(a, b)| a < e && p < b)
    };
    let mut p = 0x8000u64;
    while p < 0x9F000 { if ok(p) { return Some(p); } p += 0x1000; }
    let mut p = 0x7000u64;
    while p >= 0x1000 { if ok(p) { return Some(p); } p -= 0x1000; }
    None
}

/// Contagem inicial do timer da APIC para `target_hz`, dado que ele desceu `counted` em `ticks` interrupções do PIT a
/// `pit_hz`. Nunca zero (zero para o timer) nem tão pequena que o processador só trate interrupção.
pub fn lapic_initial_count(counted: u64, ticks: u64, pit_hz: u32, target_hz: u32) -> Option<u32> {
    if ticks == 0 || target_hz == 0 { return None; }
    let per_s = counted.checked_mul(pit_hz as u64)? / ticks;
    let c = per_s / target_hz as u64;
    if c < 1000 { return None; }
    Some(c.min(u32::MAX as u64) as u32)
}

/// C27.4: enderecos dos IOAPICs da MADT (entradas do tipo 1), ate quatro, so na janela que o kernel mapeia (1 a 4 GiB).
pub fn ioapic_bases(t: &[u8]) -> [Option<u32>; 4] {
    let mut out = [None; 4];
    if t.len() < 44 || &t[..4] != b"APIC" { return out; }
    let len = (u32::from_le_bytes([t[4], t[5], t[6], t[7]]) as usize).min(t.len());
    let (mut p, mut n) = (44usize, 0);
    while p + 2 <= len && n < out.len() {
        let (ty, l) = (t[p], t[p + 1] as usize);
        if l < 2 || p + l > len { break; }
        if ty == 1 && l >= 12 {
            let a = u32::from_le_bytes([t[p + 4], t[p + 5], t[p + 6], t[p + 7]]);
            if a >= 1 << 30 && a % 0x400 == 0 { out[n] = Some(a); n += 1; }
        }
        p += l;
    }
    out
}

/// C27.4: frequencia fixa do timer de energia do ACPI.
pub const PM_TIMER_HZ: u64 = 3_579_545;

/// C27.4: de duas leituras do timer do ACPI (`p0`, `p1`, com a volta em `mask`), do TSC que passou e do que o timer da
/// APIC desceu: `(TSC em kHz, contagens da APIC por ms)`. `None` = numeros impossiveis.
pub fn pm_calibration(p0: u32, p1: u32, mask: u32, tsc: u64, apic: u64) -> Option<(u64, u32)> {
    let dp = (p1.wrapping_sub(p0) & mask) as u128;
    if dp < 1000 { return None; }
    let per_ms = |c: u64| (c as u128 * PM_TIMER_HZ as u128 / (dp * 1000)) as u64;
    let (khz, count) = (per_ms(tsc), per_ms(apic));
    if !(100_000..=20_000_000).contains(&khz) || count < 1000 { return None; }
    Some((khz, count.min(u32::MAX as u64) as u32))
}

/// C27.4: TSC em kHz pelo CPUID.15H (`eax` denominador, `ebx` numerador, `ecx` cristal em Hz). Skylake/Kaby Lake informam a
/// razao mas nao o cristal, que neles e de 24 MHz (a mesma tabela do Linux). 0 = nao da para saber.
pub fn tsc_khz_from_crystal(eax: u32, ebx: u32, ecx: u32, crystal_24mhz: bool) -> u64 {
    let hz = if ecx != 0 { ecx as u64 } else if crystal_24mhz { 24_000_000 } else { 0 };
    if eax == 0 || ebx == 0 || hz == 0 { return 0; }
    hz * ebx as u64 / eax as u64 / 1000
}

/// Quantos processadores ligar: `fer.smp=0` ou `fer.smp=1` = só o BSP; `fer.smp=N` = no máximo N; sem nada = todos.
pub fn cpus_wanted(has: impl Fn(&str) -> bool) -> usize {
    const WORDS: [&str; 9] = ["fer.smp=0", "fer.smp=1", "fer.smp=2", "fer.smp=3", "fer.smp=4", "fer.smp=5", "fer.smp=6", "fer.smp=7", "fer.smp=8"];
    for (n, w) in WORDS.iter().enumerate() { if has(w) { return n.max(1); } }
    for (n, w) in [(12, "fer.smp=12"), (16, "fer.smp=16"), (24, "fer.smp=24"), (32, "fer.smp=32")] { if has(w) { return n; } }
    MAX_CPUS
}

/// Trava global do kernel: recursiva (o mesmo processador pode pegar de novo, como no driver de disco que roda em Ring 3
/// DENTRO de uma syscall) e com fila por senha (ticket), para nenhum processador esperar para sempre.
/// C3.135: trava fina (uma por estrutura: serial, frames, entrada, ...). As syscalls rodam com as interrupcoes
/// desligadas (FMASK) e nenhum tratador de interrupcao pega estas travas, entao nao ha auto-impasse com uma IRQ.
pub struct Spin { locked: AtomicBool, contended: AtomicU32 }
pub struct SpinGuard<'a>(&'a Spin);
impl Spin {
    pub const fn new() -> Self { Self { locked: AtomicBool::new(false), contended: AtomicU32::new(0) } }
    #[inline]
    fn try_take(&self) -> bool { self.locked.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() }
    pub fn lock(&self) -> SpinGuard<'_> {
        if !self.try_take() {
            self.contended.fetch_add(1, Ordering::Relaxed);
            loop {
                while self.locked.load(Ordering::Relaxed) { core::hint::spin_loop(); }
                if self.try_take() { break; }
            }
        }
        SpinGuard(self)
    }
    /// Tenta por ate `spins` voltas: `None` = segue sem a trava (so para o console: um panico com a trava na mao, ou o
    /// texto de diagnostico de um processador travado, nao pode calar a serial para sempre).
    pub fn lock_bounded(&self, spins: u32) -> Option<SpinGuard<'_>> {
        for _ in 0..spins { if self.try_take() { return Some(SpinGuard(self)); } core::hint::spin_loop(); }
        self.contended.fetch_add(1, Ordering::Relaxed);
        None
    }
    pub fn contended(&self) -> u32 { self.contended.load(Ordering::Relaxed) }
}
impl Drop for SpinGuard<'_> { fn drop(&mut self) { self.0.locked.store(false, Ordering::Release); } }

pub struct BigLock {
    next: AtomicU32,
    serving: AtomicU32,
    /// `cpu + 1` do dono; 0 = livre.
    owner: AtomicU32,
    /// Profundidade: só o dono lê e escreve.
    depth: AtomicU32,
    /// Quantas vezes alguém teve de esperar (diagnóstico).
    contended: AtomicU32,
}

impl BigLock {
    pub const fn new() -> Self {
        Self { next: AtomicU32::new(0), serving: AtomicU32::new(0), owner: AtomicU32::new(0), depth: AtomicU32::new(0), contended: AtomicU32::new(0) }
    }
    pub fn held_by(&self, cpu: usize) -> bool { self.owner.load(Ordering::Acquire) == cpu as u32 + 1 }
    /// C18: processador dono agora (`None` = livre), para o diagnostico de latencia.
    pub fn owner_cpu(&self) -> Option<usize> { match self.owner.load(Ordering::Acquire) { 0 => None, c => Some(c as usize - 1) } }
    pub fn depth(&self) -> u32 { self.depth.load(Ordering::Relaxed) }
    pub fn contended(&self) -> u32 { self.contended.load(Ordering::Relaxed) }

    pub fn acquire(&self, cpu: usize) {
        if self.held_by(cpu) { self.depth.fetch_add(1, Ordering::Relaxed); return; }
        let t = self.next.fetch_add(1, Ordering::Relaxed);
        if self.serving.load(Ordering::Acquire) != t {
            self.contended.fetch_add(1, Ordering::Relaxed);
            while self.serving.load(Ordering::Acquire) != t { core::hint::spin_loop(); }
        }
        self.owner.store(cpu as u32 + 1, Ordering::Release);
        self.depth.store(1, Ordering::Relaxed);
    }

    /// Pega só se estiver livre e sem fila (ou se já for do chamador). Usado pelo timer: se a trava está ocupada, a
    /// preempção fica para o próximo tick em vez de parar o processador com as interrupções desligadas.
    pub fn try_acquire(&self, cpu: usize) -> bool {
        if self.held_by(cpu) { self.depth.fetch_add(1, Ordering::Relaxed); return true; }
        let s = self.serving.load(Ordering::Acquire);
        if self.next.compare_exchange(s, s.wrapping_add(1), Ordering::Acquire, Ordering::Relaxed).is_err() { return false; }
        self.owner.store(cpu as u32 + 1, Ordering::Release);
        self.depth.store(1, Ordering::Relaxed);
        true
    }

    pub fn release(&self, cpu: usize) {
        assert!(self.held_by(cpu), "trava global solta por quem nao e dono");
        let d = self.depth.load(Ordering::Relaxed);
        if d > 1 { self.depth.store(d - 1, Ordering::Relaxed); return; }
        self.depth.store(0, Ordering::Relaxed);
        self.owner.store(0, Ordering::Release);
        self.serving.fetch_add(1, Ordering::Release);
    }

    /// Solta de vez (antes de entrar em Ring 3 ou de dormir no `hlt`) e devolve a profundidade, para `restore`.
    pub fn release_all(&self, cpu: usize) -> u32 {
        if !self.held_by(cpu) { return 0; }
        let d = self.depth.load(Ordering::Relaxed);
        self.depth.store(1, Ordering::Relaxed);
        self.release(cpu);
        d
    }

    /// Volta à profundidade `d` (pegando a trava se preciso). Depois de `enter_ctx`: quem voltou ao kernel (syscall,
    /// interrupção) já pegou a trava uma vez; aqui a contagem é acertada para o que era antes de entrar em Ring 3.
    pub fn restore(&self, cpu: usize, d: u32) {
        if d == 0 { if self.held_by(cpu) { self.depth.store(1, Ordering::Relaxed); self.release(cpu); } return; }
        if !self.held_by(cpu) { self.acquire(cpu); }
        self.depth.store(d, Ordering::Relaxed);
    }
}

impl Default for BigLock { fn default() -> Self { Self::new() } }

/// A trava global do kernel. O BSP a pega no boot e todo codigo do kernel roda com ela.
pub static BKL: BigLock = BigLock::new();

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}};
    use super::*;
    extern crate std;
    use std::sync::Arc;
    use std::vec::Vec;

    #[test]
    fn c27_4_relogio_pelo_timer_do_acpi_sem_o_pit() {
        // 20 ms a 1,6 GHz (TSC) e 24 MHz (timer da APIC no Kaby Lake), com o contador de 24 bits dando a volta
        let dp = (PM_TIMER_HZ / 50) as u32;
        let p0 = 0xFF_FFF0u32;
        let (khz, count) = pm_calibration(p0, (p0 + dp) & 0xFF_FFFF, 0xFF_FFFF, 32_000_000, 480_000).unwrap();
        assert!(khz.abs_diff(1_600_000) < 50 && count.abs_diff(24_000) < 2, "{khz} kHz, {count}/ms");
        assert_eq!(pm_calibration(5, 5, u32::MAX, 32_000_000, 480_000), None, "timer parado");
        assert_eq!(pm_calibration(0, dp, u32::MAX, 10, 480_000), None, "TSC impossivel");
    }

    #[test]
    fn c27_4_tsc_pelo_cpuid_15h() {
        assert_eq!(tsc_khz_from_crystal(2, 134, 0, true), 1_608_000, "Kaby Lake-Y: sem cristal no CPUID, 24 MHz da tabela");
        assert_eq!(tsc_khz_from_crystal(2, 134, 0, false), 0, "modelo desconhecido sem cristal: nao chuta");
        assert_eq!(tsc_khz_from_crystal(1, 100, 25_000_000, false), 2_500_000);
        assert_eq!(tsc_khz_from_crystal(0, 100, 25_000_000, true), 0);
    }

    #[test]
    fn c27_4_ioapics_da_madt() {
        let t = madt(&[&[0, 8, 0, 0, 1, 0, 0, 0], &[1, 12, 2, 0, 0, 0, 0xC0, 0xFE, 0, 0, 0, 0], &[1, 12, 3, 0, 0x10, 0, 0, 0, 0, 0, 0, 0]]);
        assert_eq!(ioapic_bases(&t), [Some(0xFEC0_0000), None, None, None], "endereco fora da janela fica de fora");
        assert_eq!(ioapic_bases(b"curta"), [None; 4]);
    }

    fn madt(entries: &[&[u8]]) -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(b"APIC");
        t.extend_from_slice(&[0; 4]);
        t.extend_from_slice(&[0; 28]);
        t.extend_from_slice(&0xFEE0_0000u32.to_le_bytes());
        t.extend_from_slice(&1u32.to_le_bytes());
        for e in entries { t.extend_from_slice(e); }
        let len = t.len() as u32;
        t[4..8].copy_from_slice(&len.to_le_bytes());
        let sum = t.iter().fold(0u8, |a, b| a.wrapping_add(*b));
        t[9] = t[9].wrapping_sub(sum);
        t
    }
    fn lapic(id: u8, flags: u32) -> Vec<u8> { let mut e = std::vec![0u8, 8, id, id]; e.extend_from_slice(&flags.to_le_bytes()); e }

    #[test]
    fn madt_like_the_surface_go_lists_four_threads_and_skips_empty_slots() {
        // 4415Y: 4 threads habilitados (IDs 0, 2, 1, 3) e quatro slots vazios que o firmware tambem lista
        let es: Vec<Vec<u8>> = [(0, 1), (2, 1), (1, 1), (3, 1), (4, 0), (5, 0), (6, 0), (7, 0)].iter().map(|&(i, f)| lapic(i, f)).collect();
        let refs: Vec<&[u8]> = es.iter().map(|e| e.as_slice()).collect();
        let m = parse_madt(&madt(&refs)).unwrap();
        assert_eq!((m.n, &m.ids[..4], m.disabled, m.lapic_addr), (4, &[0, 2, 1, 3][..], 4, 0xFEE0_0000));
    }

    #[test]
    fn madt_reads_x2apic_entries_the_override_and_rejects_corruption() {
        let mut x2 = std::vec![9u8, 16, 0, 0];
        x2.extend_from_slice(&300u32.to_le_bytes());
        x2.extend_from_slice(&1u32.to_le_bytes());
        x2.extend_from_slice(&0u32.to_le_bytes());
        let mut ov = std::vec![5u8, 12, 0, 0];
        ov.extend_from_slice(&0xFED0_0000u64.to_le_bytes());
        let dup = lapic(0, 1);
        let t = madt(&[&lapic(0, 1), &x2, &ov, &dup, &lapic(0xFF, 1)]);
        let m = parse_madt(&t).unwrap();
        assert_eq!((m.n, m.ids[0], m.ids[1], m.lapic_addr), (2, 0, 300, 0xFED0_0000), "id repetido e 0xFF fora; override aplicado");
        let mut bad = t.clone(); bad[50] ^= 1;
        assert!(parse_madt(&bad).is_none(), "soma errada");
        let mut short = t.clone(); short[45] = 1;
        assert!(parse_madt(&short).is_none(), "entrada com tamanho invalido");
        assert!(parse_madt(&t[..40]).is_none());
    }

    #[test]
    fn madt_caps_at_max_cpus() {
        let es: Vec<Vec<u8>> = (0..40u8).map(|i| lapic(i, 1)).collect();
        let refs: Vec<&[u8]> = es.iter().map(|e| e.as_slice()).collect();
        let m = parse_madt(&madt(&refs)).unwrap();
        assert_eq!((m.n, m.over_cap), (MAX_CPUS, 40 - MAX_CPUS));
    }

    #[test]
    fn trampoline_page_is_free_ram_below_1_mib_and_avoids_reservations() {
        let ram = [(0, 0x9F000), (0x10_0000, 0x4000_0000)];
        assert_eq!(pick_trampoline(&ram, &[]), Some(0x8000));
        assert_eq!(pick_trampoline(&ram, &[(0x8000, 0x8001)]), Some(0x9000), "MBI ou modulo em 0x8000");
        assert_eq!(pick_trampoline(&ram, &[(0x8000, 0x9F000)]), Some(0x7000), "so sobra abaixo de 0x8000");
        assert_eq!(pick_trampoline(&ram, &[(0x1000, 0x9F000)]), None);
        assert_eq!(pick_trampoline(&[(0x10_0000, 0x4000_0000)], &[]), None, "sem RAM baixa (nunca acima de 1 MiB)");
        assert_eq!(pick_trampoline(&[(0x8800, 0x20000)], &[]), Some(0x9000), "pagina inteira dentro da RAM");
    }

    #[test]
    fn timer_count_for_100_hz_and_bad_measurements() {
        // APIC a 24 MHz / 16 = 1,5 MHz: em 3 ticks de 10 ms desce 45.000 -> 15.000 por 10 ms
        assert_eq!(lapic_initial_count(45_000, 3, 100, 100), Some(15_000));
        assert_eq!(lapic_initial_count(45_000, 0, 100, 100), None);
        assert_eq!(lapic_initial_count(10, 3, 100, 100), None, "medida absurda: sem timer em vez de tempestade de IRQ");
    }

    #[test]
    fn command_line_caps_the_number_of_cpus() {
        assert_eq!(cpus_wanted(|_| false), MAX_CPUS);
        assert_eq!(cpus_wanted(|w| w == "fer.smp=0"), 1);
        assert_eq!(cpus_wanted(|w| w == "fer.smp=1"), 1);
        assert_eq!(cpus_wanted(|w| w == "fer.smp=2"), 2);
    }

    #[test]
    fn big_lock_is_recursive_and_restore_fixes_the_depth() {
        let l = BigLock::new();
        l.acquire(0);
        l.acquire(0);
        assert_eq!(l.depth(), 2);
        assert!(!l.try_acquire(1), "ocupada por outro");
        let d = l.release_all(0);
        assert_eq!((d, l.held_by(0)), (2, false));
        assert!(l.try_acquire(1));
        l.release(1);
        // volta ao kernel por syscall (pega 1x) e o laco acerta para a profundidade de antes
        l.acquire(0);
        l.restore(0, 2);
        assert_eq!(l.depth(), 2);
        l.release(0); l.release(0);
        assert!(!l.held_by(0));
        // driver: entrou em Ring 3 sem soltar (d=1), voltou com 2 -> restore(1)
        l.acquire(0); l.acquire(0); l.restore(0, 1);
        assert_eq!(l.depth(), 1);
        l.release(0);
        l.restore(0, 0);
        assert!(!l.held_by(0));
    }

    #[test]
    #[should_panic(expected = "nao e dono")]
    fn releasing_someone_elses_lock_stops_the_kernel() {
        let l = BigLock::new();
        l.acquire(0);
        l.release(1);
    }

    #[test]
    fn big_lock_excludes_four_threads_hammering_a_counter() {
        struct Shared { lock: BigLock, n: std::cell::UnsafeCell<u64> }
        unsafe impl Sync for Shared {}
        let s = Arc::new(Shared { lock: BigLock::new(), n: std::cell::UnsafeCell::new(0) });
        let hs: Vec<_> = (0..4).map(|cpu| {
            let s = s.clone();
            std::thread::spawn(move || {
                for k in 0..20_000 {
                    if k % 3 == 0 { while !s.lock.try_acquire(cpu) { core::hint::spin_loop(); } } else { s.lock.acquire(cpu); }
                    s.lock.acquire(cpu); // recursiva
                    unsafe { let v = *s.n.get(); *s.n.get() = v + 1; }
                    s.lock.release(cpu);
                    s.lock.release(cpu);
                }
            })
        }).collect();
        for h in hs { h.join().unwrap(); }
        assert_eq!(unsafe { *s.n.get() }, 80_000);
    }
}
