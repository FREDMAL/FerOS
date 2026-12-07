//! C3.173 — testes de ponta a ponta do driver contra o simulador (`sim.rs`): descoberta, troca de resolucao sem modeset,
//! modeset completo na ordem do i915, volta ao firmware, troca de CDCLK, desligar/religar o painel e EDID com extensoes.
use crate::aux::Aux;
use crate::driver::{self, Driver, ModeKind, PciInfo};
use crate::edid;
use crate::modeset::Outcome;
use crate::scanout::Fit;
use crate::sim::Sim;
use crate::skl::*;
use crate::timing::Timing;
use crate::{Mmio, NATIVE_SURF};
use std::vec::Vec;

fn panel_timing() -> Timing {
    Timing { clock_khz: 145_200, h_active: 1800, h_sync_start: 1848, h_sync_end: 1880, h_total: 1960, v_active: 1200, v_sync_start: 1203, v_sync_end: 1213, v_total: 1235, hsync_pos: true, vsync_pos: false, interlaced: false }
}

fn pci() -> PciInfo {
    PciInfo { bdf: 0x10, id: 0x591E_8086, cmd: 0x0007, class: 0x0300_0002, subsys: 0x0000_0000, bars: [0xDE00_0004, 0, 0xC000_000C, 0, 0xF001, 0], gmch: 0x2C1, bsm: 0x7B00_0001, asls: 0x7A00_0000 }
}

fn edid_with(ext: &[[u8; 128]]) -> Vec<u8> {
    let mut v = edid::build_base(&panel_timing(), "SURFACE PANEL", "SHP", 0x14E0, true, ext.len() as u8).to_vec();
    for e in ext { v.extend_from_slice(e); }
    v
}

fn cta(ts: &[Timing]) -> [u8; 128] {
    let mut e = [0u8; 128];
    e[0] = 0x02; e[1] = 3; e[2] = 4;
    for (i, t) in ts.iter().enumerate() { e[4 + 18 * i..22 + 18 * i].copy_from_slice(&edid::dtd(t, 0, 0)); }
    let s = e[..127].iter().fold(0u8, |a, v| a.wrapping_add(*v));
    e[127] = 0u8.wrapping_sub(s);
    e
}

fn boot(sim: &mut Sim) -> Driver {
    let mut aux = Aux::port_a();
    let d = driver::discover(sim, &mut aux, pci());
    Driver::new(d, aux)
}

fn output_regs() -> [usize; 8] { [TRANSCONF_EDP, TRANS_EDP_DDI_FUNC_CTL, DDI_BUF_CTL_A, DP_TP_CTL_A, DPLL_CTRL1, DPLL_CTRL2, CDCLK_CTL, PP_CONTROL] }

#[test]
fn discovery_reads_pci_dpcd_edid_and_link_without_touching_the_output() {
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[]));
    let drv = boot(&mut s);
    let d = &drv.disc;
    assert!(d.bars.ok, "{:?}", d.bars.notes);
    let c = d.caps.expect("DPCD");
    assert_eq!((c.max_lanes, c.max_rate_khz, c.edp_version()), (2, 270_000, Some("1.3")));
    let p = d.panel.as_ref().expect("EDID");
    assert_eq!(p.label(), "SHP 14E0 \"SURFACE PANEL\"");
    assert!(d.native_from_edid);
    assert_eq!(d.native, Some(panel_timing()));
    assert!(d.link_ok, "enlace do firmware alinhado");
    let (calc, fw) = d.mn_check.unwrap();
    assert_eq!(calc, fw, "M/N calculado igual ao do firmware");
    let fwc = d.fw.config.expect("firmware reconhecido");
    assert_eq!((fwc.src, fwc.link.lanes, fwc.link.rate_khz, fwc.bpc), ((1024, 768), 2, 270_000, 8));
    assert!(fwc.timing.same_raster(&panel_timing()));
    assert_eq!(drv.disc.modes[0].kind, ModeKind::Native);
    assert_eq!(drv.active.map(|i| (drv.disc.modes[i].w, drv.disc.modes[i].h)), Some((1024, 768)), "modo ativo = buffer do GRUB");
    // so o canal AUX foi escrito
    assert!(s.writes.iter().all(|(o, _)| (0x6_4010..=0x6_4024).contains(o)), "escritas fora do AUX: {:x?}", s.writes.iter().filter(|(o, _)| !(0x6_4010..=0x6_4024).contains(o)).collect::<Vec<_>>());
    assert!(s.violations.is_empty());
    let rep = drv.report();
    for k in ["== 1. PCI e BARs ==", "DTD 0 (preferido)", "DPCD rev 1.2", "M/N confere com o firmware", "<- atual", "EDID cru (128 bytes)"] { assert!(rep.contains(k), "relatorio sem {k:?}:\n{rep}"); }
}

#[test]
fn resolution_changes_without_modeset_and_returns_to_the_firmware_buffer() {
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[]));
    let mut drv = boot(&mut s);
    let w0 = s.writes.len();
    let idx = drv.disc.modes.iter().position(|m| (m.w, m.h) == (1500, 1000)).unwrap();
    let plan = drv.plan_mode(&mut s, idx, 16 << 20, Fit::KeepAspect).unwrap();
    assert_eq!((plan.surf, plan.stride_bytes, plan.window), (NATIVE_SURF, 6016, Some((0, 0, 1800, 1200))));
    plan.apply(&mut s);
    assert!(plan.applied(&mut s));
    drv.committed(idx);
    assert_eq!(s.rd(PIPESRC_A), (1499 << 16) | 999);
    // nativa 1:1: escalador desligado
    let plan = drv.plan_mode(&mut s, 0, 16 << 20, Fit::KeepAspect).unwrap();
    assert_eq!(plan.window, None);
    plan.apply(&mut s);
    assert_eq!(s.rd(PS_CTRL_1A), 0);
    assert_eq!(s.rd(PLANE_STRIDE_1A), 7232 / 64, "1800 x 4 = 7200 B arredondados a 7232 (multiplo de 64)");
    // 16:9 com barras
    let i169 = drv.disc.modes.iter().position(|m| (m.w, m.h) == (1280, 720)).unwrap();
    let plan = drv.plan_mode(&mut s, i169, 16 << 20, Fit::KeepAspect).unwrap();
    assert_eq!(plan.window, Some((0, 94, 1800, 1012)));
    plan.apply(&mut s);
    // volta ao buffer do GRUB: exatamente os registradores do firmware
    let ifw = drv.disc.modes.iter().position(|m| (m.w, m.h) == (1024, 768)).unwrap();
    let plan = drv.plan_mode(&mut s, ifw, 16 << 20, Fit::KeepAspect).unwrap();
    assert!(plan.is_baseline && plan.surf == 0);
    plan.apply(&mut s);
    assert_eq!(crate::scanout::Baseline::capture(&mut s), drv.disc.fw.baseline);
    // nada da saida (pipe, DDI, clocks, painel) foi tocado
    assert!(s.writes[w0..].iter().all(|(o, _)| !output_regs().contains(o)));
    assert!(s.violations.is_empty(), "{:?}", s.violations);
    // janela pequena demais e recusada sem escrever
    assert!(drv.plan_mode(&mut s, 0, 8 << 20, Fit::Stretch).is_err());
}

#[test]
fn full_modeset_follows_the_i915_order_and_lights_the_panel_again() {
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[]));
    s.cr_vs = 2; s.eq_pe = 1;
    let mut drv = boot(&mut s);
    let w0 = s.writes.len();
    let out = drv.modeset(&mut s, None);
    let Outcome::Done { cfg, trained } = out else { panic!("{out:?}\n{:#?}", drv.log) };
    assert_eq!((trained.vs, trained.pe), (2, 1), "seguiu os pedidos de ajuste do painel");
    assert_eq!((cfg.link.lanes, cfg.link.rate_khz), (2, 270_000));
    assert_eq!(cfg.src, (1024, 768), "o que estava na tela continua");
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
    assert!(s.pipe_running() && s.trained && s.panel_powered());
    assert_eq!(s.rd(PP_CONTROL) & EDP_BLC_ENABLE, EDP_BLC_ENABLE, "luz religada");
    assert_eq!(s.rd(BLC_PWM_PCH_CTL2), (1000 << 16) | 600, "brilho de antes");
    // ordem das escritas importantes
    let w = &s.writes[w0..];
    let pos = |from: usize, f: &dyn Fn(usize, u32) -> bool| from + w[from..].iter().position(|&(o, v)| f(o, v)).unwrap_or_else(|| panic!("escrita ausente depois de {from}"));
    let plane_off = pos(0, &|o, v| o == PLANE_CTL_1A && v & PLANE_CTL_ENABLE == 0);
    let pipe_off = pos(0, &|o, v| o == TRANSCONF_EDP && v & TRANSCONF_ENABLE == 0);
    let ddi_off = pos(0, &|o, v| o == DDI_BUF_CTL_A && v & DDI_BUF_CTL_ENABLE == 0);
    let panel_off = pos(0, &|o, v| o == PP_CONTROL && v & PANEL_POWER_ON == 0);
    let panel_on = pos(panel_off, &|o, v| o == PP_CONTROL && v & PANEL_POWER_ON != 0);
    let ddi_on = pos(panel_on, &|o, v| o == DDI_BUF_CTL_A && v & DDI_BUF_CTL_ENABLE != 0);
    let pipe_on = pos(ddi_on, &|o, v| o == TRANSCONF_EDP && v & TRANSCONF_ENABLE != 0);
    let plane_on = pos(pipe_on, &|o, v| o == PLANE_CTL_1A && v & PLANE_CTL_ENABLE != 0);
    let light = pos(plane_on, &|o, v| o == PP_CONTROL && v & EDP_BLC_ENABLE != 0);
    // a luz so liga depois do pipe; e nenhuma escrita de luz antes do plano voltar
    assert!(!w[panel_off..plane_on].iter().any(|&(o, v)| o == PP_CONTROL && v & EDP_BLC_ENABLE != 0));
    assert!(plane_off < pipe_off && pipe_off < ddi_off && ddi_off < panel_off && panel_off < panel_on && panel_on < ddi_on && ddi_on < pipe_on && pipe_on < plane_on && plane_on < light,
        "{plane_off} {pipe_off} {ddi_off} {panel_off} {panel_on} {ddi_on} {pipe_on} {plane_on} {light}");
    // tempo virtual: respeitou T10, T11+T12 e T1+T3
    assert!(s.t > 1_000_000, "a sequencia de energia do painel levou {} us", s.t);
}

#[test]
fn failed_training_returns_to_the_firmware_configuration() {
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[]));
    let mut drv = boot(&mut s);
    s.fail_trainings = 1; // a unica configuracao candidata falha uma vez; a volta ao firmware treina
    let out = drv.modeset(&mut s, None);
    assert!(matches!(out, Outcome::Recovered { .. }), "{out:?}\n{:#?}", drv.log);
    assert!(s.pipe_running() && s.trained);
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
    assert!(drv.log.iter().any(|l| l.contains("voltando a configuracao do firmware")));
}

#[test]
fn faster_timing_raises_cdclk_through_the_pcu_and_uses_four_lanes_at_5_4() {
    let fast = Timing { clock_khz: 350_000, ..panel_timing() };
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[cta(&[fast])]));
    s.dpcd.insert(0x001, 0x14);
    s.dpcd.insert(0x002, 0x84);
    let ddi = s.regs[&DDI_BUF_CTL_A];
    s.regs.insert(DDI_BUF_CTL_A, ddi | DDI_A_4_LANES);
    let mut drv = boot(&mut s);
    let idx = drv.disc.modes.iter().position(|m| m.kind == ModeKind::Timing).expect("modo extra do EDID");
    assert!(drv.plan_mode(&mut s, idx, 16 << 20, Fit::Stretch).is_err(), "temporizacao diferente exige modeset");
    let out = drv.modeset(&mut s, Some(idx));
    let Outcome::Done { cfg, .. } = out else { panic!("{out:?}\n{:#?}", drv.log) };
    assert_eq!(cfg.link.lanes, 4);
    assert_eq!(cfg.link.rate_khz, 540_000);
    assert_eq!(dpll0_rate_khz(s.rd(DPLL_CTRL1)), Some(540_000));
    assert_eq!(cdclk_khz(s.rd(CDCLK_CTL), 8_100_000), 450_000);
    assert_eq!(s.voltage, Some(1), "nivel de tensao informado ao PCU");
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
    assert_eq!(drv.timing, Some(fast));
}

#[test]
fn panel_sleep_really_powers_off_and_wake_retrains() {
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[]));
    let mut drv = boot(&mut s);
    drv.sleep(&mut s).unwrap();
    assert!(!s.panel_powered() && !s.pipe_running());
    assert_eq!(s.rd(PP_CONTROL) & (PANEL_POWER_ON | EDP_BLC_ENABLE), 0);
    let out = drv.wake(&mut s);
    assert!(matches!(out, Outcome::Done { .. }), "{out:?}\n{:#?}", drv.log);
    assert!(s.pipe_running() && s.trained && s.panel_powered());
    assert_eq!(crate::scanout::Baseline::capture(&mut s).pipesrc, (1023 << 16) | 767, "a mesma origem volta");
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
}

#[test]
fn edid_with_two_extensions_uses_the_segment_pointer_and_survives_defers() {
    let t60 = panel_timing();
    let t48 = Timing { clock_khz: 116_160, ..t60 };
    let t40 = Timing { clock_khz: 96_800, ..t60 };
    let mut s = Sim::surface_go(&t60, edid_with(&[cta(&[t48]), cta(&[t40])]));
    s.defers = 3;
    let drv = boot(&mut s);
    let p = drv.disc.panel.as_ref().unwrap();
    assert_eq!((p.extensions, p.ext_ok, p.timings.len()), (2, 2, 3), "{:?}", p.notes);
    assert!(s.seg_writes >= 1, "bloco 2 exige o segmento E-DDC 1");
    assert_eq!(drv.disc.edid_raw.len(), 384);
    assert!(drv.disc.aux.defers >= 3);
    assert_eq!(drv.disc.modes.iter().filter(|m| m.kind == ModeKind::Timing).count(), 2);
}

#[test]
fn panel_off_at_boot_forces_vdd_for_aux_and_refuses_modeset_without_a_safety_net() {
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[])).panel_off();
    let mut drv = boot(&mut s);
    assert!(drv.disc.vdd_forced);
    assert!(drv.disc.caps.is_some() && drv.disc.panel.is_some(), "{:#?}", drv.disc.log);
    assert_eq!(s.rd(PP_CONTROL) & EDP_FORCE_VDD, 0, "VDD devolvido");
    assert!(drv.disc.fw.config.is_none());
    let w0 = s.writes.len();
    let out = drv.modeset(&mut s, None);
    assert!(matches!(&out, Outcome::Failed { error } if error.contains("nada foi alterado")), "{out:?}");
    assert_eq!(s.writes.len(), w0);
}

#[test]
fn dead_aux_is_reported_and_nothing_is_written_to_the_output() {
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[]));
    s.aux_dead = true;
    let drv = boot(&mut s);
    assert!(drv.disc.caps.is_none() && drv.disc.panel.is_none());
    assert!(drv.disc.caps_err.as_deref().unwrap().contains("tempo esgotado"));
    // sem EDID, o modo nativo vem do firmware
    assert!(!drv.disc.native_from_edid);
    assert!(drv.disc.native.unwrap().same_raster(&panel_timing()));
    assert!(s.writes.iter().all(|(o, _)| !output_regs().contains(o)));
}

#[test]
fn aux_backlight_panels_get_their_dpcd_backlight_back_after_modeset() {
    let mut s = Sim::surface_go(&panel_timing(), edid_with(&[]));
    for (a, v) in [(0x701u32, 0x04u8), (0x720, 0x01), (0x721, 0x02), (0x722, 0x80), (0x723, 0x40)] { s.dpcd.insert(a, v); }
    let mut drv = boot(&mut s);
    assert_eq!(drv.disc.fw.dpcd_backlight, Some([1, 2, 0x80, 0x40]));
    let out = drv.modeset(&mut s, None);
    assert!(matches!(out, Outcome::Done { .. }), "{out:?}");
    assert_eq!([s.dpcd[&0x720], s.dpcd[&0x721], s.dpcd[&0x722], s.dpcd[&0x723]], [1, 2, 0x80, 0x40], "modo, brilho e luz do painel de volta");
    assert!(s.violations.is_empty(), "{:#?}", s.violations);
}
