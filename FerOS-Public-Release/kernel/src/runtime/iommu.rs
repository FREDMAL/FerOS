//! C22.8: o IOMMU (VT-d) ligado no kernel: cada dispositivo com driver em Ring 3 (NVMe do disk-svc, xHCI do usb-svc,
//! HDA do audio-svc, placa de rede do net-svc) só enxerga as páginas de DMA do seu driver. Os outros dispositivos
//! (vídeo, pontes, os com regiões RMRR do firmware) ficam em passagem direta, como sem IOMMU.
//!
//! Ligado com `fer.iommu=1` (padrão desligado até o teste no Surface: um erro aqui deixa o disco NVMe sem DMA).
//! Ganchos: `dma_alloc` -> [`note_alloc`]; `pci_busmaster` -> [`attach`]/[`detach`]; fim de processo -> [`process_died`]
//! (antes de os frames voltarem ao kernel).
use super::platform::KernelDevices;
use super::*;
use crate::mem::kernel_space::KernelFrames;
use crate::platform::dmar;
use crate::platform::pci::PciCfg;
use crate::platform::vtd::{self, Caps, Vtd, VtdRegs};

pub(super) static DMAR_MAP: Global<Option<dmar::Map>> = Global::new(None);

struct Unit { base: u64, caps: Caps }
struct State { vtd: Vtd, units: [Option<Unit>; dmar::MAX_UNITS], rmrr: [(u16, bool); dmar::MAX_RMRR], faults: u32 }
static STATE: Global<Option<State>> = Global::new(None);

struct Mmio(u64);
impl VtdRegs for Mmio {
    fn r32(&mut self, off: usize) -> u32 { unsafe { core::ptr::read_volatile((self.0 + off as u64) as *const u32) } }
    fn w32(&mut self, off: usize, v: u32) { unsafe { core::ptr::write_volatile((self.0 + off as u64) as *mut u32, v) } }
    fn now_ms(&mut self) -> u64 { now_ms_any() }
}
/// Relógio que anda mesmo antes do escalonador (o IOMMU liga no boot, com o PIT contando).
fn now_ms_any() -> u64 { crate::arch::x86_64::smp_hw::now_ms_tsc().max(now_ms()) }

fn bdf(bus: u8, dev: u8, func: u8) -> u16 { (bus as u16) << 8 | (dev as u16) << 3 | func as u16 }

/// Tabelas mudaram: caches das unidades ligadas limpos (e, sem coerência, as linhas da CPU no meio físico).
fn flush(st: &mut State) {
    if st.units.iter().flatten().any(|u| !u.caps.coherent) { unsafe { core::arch::asm!("wbinvd", options(nostack)); } }
    for u in st.units.iter().flatten() {
        if let Err(e) = vtd::invalidate(&mut Mmio(u.base), &u.caps) { kprintln!("[IOMMU] invalidacao falhou em {:#x}: {:?}", u.base, e); }
    }
}

/// Liga o IOMMU com o mapa da DMAR. Só unidades que cobrem "todos os outros" dispositivos (a do vídeo fica como está).
pub fn init() {
    let Some(map) = (unsafe { *DMAR_MAP.get() }) else { kprintln!("[IOMMU] fer.iommu=1, mas a maquina nao tem DMAR (sem VT-d): nada a ligar"); return };
    if map.truncated { kprintln!("[IOMMU] mapa da DMAR incompleto: traducao NAO ligada"); return; }
    let mut units: [Option<Unit>; dmar::MAX_UNITS] = [const { None }; dmar::MAX_UNITS];
    let mut levels = 4u8;
    let mut cfg = KernelDevices;
    for (i, u) in map.units[..map.n_units].iter().enumerate() {
        // a unidade só do vídeo (Intel: "gfx DRHD") fica como está: o vídeo continua sem IOMMU
        let devs = map.scopes[..map.n_scopes].iter().filter(|s| s.unit as usize == i && s.kind == 1);
        let only_video = !u.include_all && devs.clone().count() > 0 && devs.clone().all(|s| cfg.cfg_read(bdf(s.bus, s.dev, s.func), 0x08) >> 24 == 0x03);
        if u.segment != 0 || only_video { kprintln!("[IOMMU] unidade {:#x}: so o video (ou outro segmento); fica desligada", u.base); continue; }
        if !unsafe { crate::mem::kernel_space::map_kernel_mmio_rw(u.base) } { kprintln!("[IOMMU] unidade {:#x}: registradores fora do alcance; fica desligada", u.base); continue; }
        match vtd::caps(&mut Mmio(u.base)) {
            Ok(c) if c.passthrough => { levels = levels.min(c.levels); units[i] = Some(Unit { base: u.base, caps: c }); }
            Ok(_) => kprintln!("[IOMMU] unidade {:#x} sem passagem direta (ECAP.PT): fica desligada", u.base),
            Err(e) => kprintln!("[IOMMU] unidade {:#x}: {:?}", u.base, e),
        }
    }
    if units.iter().all(|u| u.is_none()) { kprintln!("[IOMMU] nenhuma unidade utilizavel: traducao NAO ligada"); return; }
    let mut mem = KernelFrames;
    let Ok(mut v) = Vtd::new(&mut mem, levels) else { kprintln!("[IOMMU] sem memoria para as tabelas"); return };
    // todo dispositivo PCI presente começa em passagem direta (só os isolados mudam depois)
    let mut n = 0;
    for bus in 0..=255u8 {
        for dev in 0..32u8 {
            for func in 0..8u8 {
                let b = bdf(bus, dev, func);
                let id = cfg.cfg_read(b, 0);
                if id & 0xFFFF == 0xFFFF { if func == 0 { break; } continue; }
                if v.passthrough(&mut mem, b).is_ok() { n += 1; }
                if func == 0 && cfg.cfg_read(b, 0x0C) >> 16 & 0x80 == 0 { break; } // não é multifunção
            }
        }
    }
    let mut rmrr = [(0u16, false); dmar::MAX_RMRR];
    for (k, r) in map.rmrr[..map.n_rmrr].iter().enumerate() { rmrr[k] = (bdf(r.bus, r.dev, r.func), true); }
    let mut ok = 0;
    for u in units.iter().flatten() {
        match vtd::enable(&mut Mmio(u.base), &u.caps, v.root) {
            Ok(()) => { ok += 1; kprintln!("[IOMMU] unidade {:#x} LIGADA (VT-d {}.{}, tabelas de {} niveis, {})", u.base, u.caps.version >> 4 & 0xF, u.caps.version & 0xF, u.caps.levels, if u.caps.coherent { "coerente" } else { "sem coerencia: wbinvd" }); }
            Err(e) => kprintln!("[IOMMU] unidade {:#x} nao ligou: {:?}", u.base, e),
        }
    }
    if ok == 0 { return; }
    kprintln!("[IOMMU] traducao LIGADA: {} dispositivo(s) em passagem direta; cada driver com DMA ganha um dominio so com as paginas dele", n);
    unsafe { *STATE.get() = Some(State { vtd: v, units, rmrr, faults: 0 }); }
}

pub fn enabled() -> bool { unsafe { STATE.get().is_some() } }

/// `dma_alloc` deu certo: as páginas entram nos domínios do processo.
pub(super) fn note_alloc(pid: u32, pa: u64, pages: u32) {
    let Some(st) = (unsafe { STATE.get().as_mut() }) else { return };
    match st.vtd.note_alloc(&mut KernelFrames, pid, pa, pages) {
        Ok(()) => {
            flush(st);
            for d in st.vtd.domains.iter().flatten().filter(|d| d.owner == pid) {
                kprintln!("[IOMMU] {:02x}:{:02x}.{} enxerga +{} paginas de DMA do pid {} em {:#x} (total {})", d.bdf >> 8, (d.bdf >> 3) & 31, d.bdf & 7, pages, pid, pa, d.pages);
            }
        }
        Err(e) => kprintln!("[IOMMU] pid {}: {} paginas de DMA em {:#x} nao anotadas ({:?}); o dispositivo nao as alcanca", pid, pages, pa, e),
    }
}

/// O driver `pid` ligou o bus-master de `b`: o dispositivo passa a enxergar só as páginas dele.
pub(super) fn attach(pid: u32, b: u16) {
    let Some(st) = (unsafe { STATE.get().as_mut() }) else { return };
    if st.rmrr.iter().any(|r| r.1 && r.0 == b) { kprintln!("[IOMMU] {:02x}:{:02x}.{} tem regiao do firmware (RMRR): fica em passagem direta", b >> 8, (b >> 3) & 31, b & 7); return; }
    match st.vtd.isolate(&mut KernelFrames, b, pid) {
        Ok(did) => {
            flush(st);
            let pages = st.vtd.domains.iter().flatten().find(|d| d.bdf == b).map_or(0, |d| d.pages);
            kprintln!("[IOMMU] {:02x}:{:02x}.{} isolado: dominio {} do pid {} ({} paginas de DMA visiveis)", b >> 8, (b >> 3) & 31, b & 7, did, pid, pages);
        }
        Err(e) => kprintln!("[IOMMU] {:02x}:{:02x}.{} nao isolado ({:?})", b >> 8, (b >> 3) & 31, b & 7, e),
    }
}

/// Bus-master desligado: o domínio de `b` fica vazio (o processo continua com as páginas anotadas).
pub(super) fn detach(pid: u32, b: u16) {
    let Some(st) = (unsafe { STATE.get().as_mut() }) else { return };
    if st.vtd.domains.iter().flatten().any(|d| d.bdf == b && d.owner == pid) {
        // dono "0": nenhuma página; o próximo `attach` repõe as do dono
        let _ = st.vtd.isolate(&mut KernelFrames, b, 0);
        flush(st);
    }
}

/// Fim do processo, ANTES de devolver os frames: seus dispositivos ficam bloqueados.
pub(super) fn process_died(pid: u32, name: &str) {
    let Some(st) = (unsafe { STATE.get().as_mut() }) else { return };
    let n = st.vtd.drop_owner(&mut KernelFrames, pid);
    if n > 0 { flush(st); kprintln!("[IOMMU] '{}' (pid {}) terminou: {} dispositivo(s) bloqueado(s) ate o proximo driver", name, pid, n); }
}

/// Falhas de DMA registradas pelas unidades (um dispositivo tentou ler/gravar fora do domínio). Chamado de tempos
/// em tempos; devolve quantas falhas novas.
pub(super) fn poll_faults() -> u32 {
    let Some(st) = (unsafe { STATE.get().as_mut() }) else { return 0 };
    let mut new = 0;
    for u in st.units.iter().flatten() {
        let mut r = Mmio(u.base);
        let fsts = r.r32(vtd::R_FSTS);
        if fsts & 0x7F == 0 { continue; }
        let cap = r.r64(vtd::R_CAP);
        let fro = ((cap >> 24) & 0x3FF) as usize * 16;
        let nfr = ((cap >> 40) & 0xFF) as usize + 1;
        for k in 0..nfr.min(8) {
            let off = fro + k * 16;
            let hi = r.r64(off + 8);
            if hi >> 63 == 0 { continue; }
            let lo = r.r64(off);
            let sid = (hi & 0xFFFF) as u16;
            if st.faults < 20 {
                kprintln!("[IOMMU] DMA BLOQUEADO: {:02x}:{:02x}.{} tentou {} em {:#x} (motivo {:#x})", sid >> 8, (sid >> 3) & 31, sid & 7,
                    if hi & (1 << 62) != 0 { "ler" } else { "gravar" }, lo & !0xFFF, (hi >> 32) & 0xFF);
            }
            r.w32(off + 12, 1 << 31); // limpa o registro (F, escrever 1)
            st.faults += 1;
            new += 1;
        }
        r.w32(vtd::R_FSTS, fsts & 0x7F); // limpa os bits de estado
    }
    new
}
