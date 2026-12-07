#!/usr/bin/env python3
"""C3.173 — contratos estaticos do driver de exibicao Intel HD 615 (nao substitui `cargo test -p gpucore` nem o Surface Go)."""
from pathlib import Path

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
root = Path(__file__).resolve().parents[2]
U = root 
rd = lambda p: (root / p).read_text()
g = lambda name: (U / 'system/drivers/display/gpucore/src' / name).read_text()
aux, dpcd, edid, link, skl, scan, ms, drv, sim, e2e, lib = (g(n) for n in
    ['aux.rs', 'dpcd.rs', 'edid.rs', 'link.rs', 'skl.rs', 'scanout.rs', 'modeset.rs', 'driver.rs', 'sim.rs', 'e2e.rs', 'lib.rs'])
gpu = rd('apps/shell/src/gpu.rs')
gmain = rd('apps/shell/src/main.rs')
settings = rd('sdk/fer-core/src/shell/settings.rs')
shell = rd('sdk/fer-core/src/shell.rs')
kdrv = rd('kernel/src/platform/intel_display.rs')
kernel = rd('kernel/src/runtime/mod.rs')
kmain = rd('kernel/src/init/mod.rs')
probe = kernel[kernel.index('pub fn intel_display_probe()'):kernel.index('// ------------------------------------------------------- driver de disco')]

checks = {
    # 1. inicializacao real
    'modulos do driver registrados no gpucore': all(f'pub mod {m};' in lib for m in ['hw', 'aux', 'dpcd', 'timing', 'edid', 'link', 'skl', 'scanout', 'modeset', 'driver']),
    'BARs validadas (GTTMMADR 64 bits/16 MiB, GMADR, IOBAR, decodificacao, GMCH)': 'pub fn check_bars(p: &PciInfo) -> Bars' in drv and 'nao alinhada a 16 MiB' in drv and 'GMCH_CTL' in drv,
    'kernel valida BARs sem escrever configuracao': 'pub fn check_bars(bars: [u32; 6], command: u16) -> BarCheck' in kdrv and 'check_bars(' in probe and 'cfg_write' not in probe,
    'testes do modulo Intel do kernel compilam no host': '#[cfg(any(target_os = "none", test))]\npub mod intel_display;' in (Path(__file__).resolve().parents[2] / "kernel/src/platform/mod.rs").read_text(),
    'leitura MMIO segura (0xFFFFFFFF = sem energia)': 'Leitura `0xFFFFFFFF` (bloco sem energia) conta como falha imediata' in g('hw.rs'),
    # 2. AUX / eDP
    'AUX: transacao fisica SKL com 5 tentativas': 'SYNC_PULSE_SKL_32' in aux and 'HW_TRIES: u32 = 5' in aux,
    'AUX nativo com DEFER (32x) em pedacos de 16 bytes': 'DEFER_TRIES: u32 = 32' in aux and 'pub fn native_read' in aux and 'pub fn native_write' in aux,
    'I2C-over-AUX com MOT, resposta parcial e STOP': 'pub fn i2c_read' in aux and 'pub fn i2c_write' in aux and 'pub fn i2c_stop' in aux and 'REQ_I2C_MOT' in aux,
    'DPCD: capacidades, tabela eDP 1.4 e estado do enlace': 'pub fn read_caps' in dpcd and 'SUPPORTED_LINK_RATES' in dpcd and 'pub struct LinkStatus' in dpcd,
    'EDID fisico: base + extensoes com segmento E-DDC': 'pub fn read<H: Hw + ?Sized>(aux: &mut Aux' in edid and 'DDC_SEGMENT_ADDR' in edid and 'pub fn add_extension' in edid,
    # 3. identificacao do painel
    'EDID: DTD completo (sincronismos, polaridade), bpc e nome': 'pub fn parse_dtd' in edid and 'p.bpc = match' in edid and '0xFC => p.name' in edid,
    'nativo vem do EDID; firmware so na falta': 'native_from_edid' in drv and 'AVISO: EDID anuncia' in drv,
    # 4. treinamento do enlace
    'treinamento: CR com TPS1 e EQ com TPS2/TPS3, ajustes do painel': 'TRAINING_PATTERN_1' in link and 'TRAINING_PATTERN_3' in link and 'max_adjust' in link and 'mesmo swing pedido 5 vezes' in link,
    'M/N no estilo BIOS (N constante) e checagem de banda': '0x800_0000' in link and '0x8_0000' in link and 'pub fn fits' in link,
    'fallback de configuracao de enlace': 'pub fn candidates' in link,
    # 5. modeset
    'CDCLK pelo PCU (prepare + tensao)': 'SKL_CDCLK_PREPARE_FOR_CHANGE' in skl and 'pub fn set_cdclk' in skl,
    'DPLL0 + roteamento do clock do DDI A': 'pub fn set_dpll0_and_route' in skl and 'DDI_A_CLK_OFF' in skl,
    'pipe/transcoder/plano/escalador/timings/stride programados': all(x in ms for x in ['write_trans_timing', 'PIPESRC_A', 'TRANS_EDP_DATA_M1', 'TRANS_EDP_DDI_FUNC_CTL', 'PLANE_STRIDE_1A', 'PS_CTRL_1A', 'TRANSCONF_EDP']),
    'modeset volta ao firmware e, em ultimo caso, restaura os registradores': 'Outcome::Recovered' in ms and 'fw.restore_raw(h)' in ms,
    'modeset recusa sem rede de seguranca': 'sem rede de seguranca, modeset recusado (nada foi alterado)' in ms,
    'troca de resolucao sem modeset (escalador do pipe) com volta exata': 'pub fn plan<M: Mmio + ?Sized>(m: &mut M, base: &Baseline' in scan and 'is_baseline' in scan and 'KeepAspect' in scan,
    # 6. energia e luz
    'sequenciador do painel com T1+T3/T8/T9/T10/T12 e chave de escrita': 'pub struct PpsDelays' in skl and 'pub fn panel_on' in skl and 'pub fn panel_off' in skl and 'PANEL_UNLOCK_REGS' in skl and 'pub fn vdd_on' in skl,
    'luz: PWM do PCH, BKLT_EN e DPCD 0x720 restaurados': 'pub fn backlight_on' in skl and 'dpcd_backlight' in ms,
    # simulador e testes
    'simulador registra violacoes de ordem do i915': 'pub violations: Vec<String>' in sim and 'pipe ligado sem enlace treinado' in sim and 'CDCLK trocado com o pipe rodando' in sim,
    'testes ponta a ponta cobrem descoberta, modeset, volta, CDCLK, sono e EDID': all(t in e2e for t in [
        'fn discovery_reads_pci_dpcd_edid_and_link_without_touching_the_output', 'fn full_modeset_follows_the_i915_order_and_lights_the_panel_again',
        'fn failed_training_returns_to_the_firmware_configuration', 'fn faster_timing_raises_cdclk_through_the_pcu_and_uses_four_lanes_at_5_4',
        'fn panel_sleep_really_powers_off_and_wake_retrains', 'fn edid_with_two_extensions_uses_the_segment_pointer_and_survives_defers',
        'fn resolution_changes_without_modeset_and_returns_to_the_firmware_buffer']),
    # 7. integracao
    'GUI roda a descoberta e grava o relatorio para o Arquivos': 'gpucore::driver::discover(&mut regs, &mut aux, pci)' in gpu and '"/downloads/display-driver.txt"' in gpu,
    'GUI troca resolucao no vblank, confere e volta sem toque em 10 s': 'fn apply_mode(' in gmain and 'mode_deadline' in gmain and 'Sem toque em 10 s: voltou a' in gmain,
    'resolucao confirmada fica salva sem apagar outras chaves do video.cfg': 'fn video_cfg_set(' in gmain and 'video_cfg_set(&[("modo"' in gmain,
    'modeset na partida e resolucao salva com marcador de travamento': 'gpu::MODESET_MARK' in gmain and 'gpu::MODE_MARK' in gmain,
    'painel desligado de verdade so com opt-in': 'painel_desligar=1' in gpu,
    'API de modos no shell': 'pub fn set_display_modes' in shell and 'pub fn take_mode_request' in shell and 'pub fn take_modeset_request' in shell,
    'Configuracoes lista modos e pede confirmacao do modeset': 'Kind::Modes(' in settings and 'Toque de novo para confirmar' in settings and 'DISPLAY_REPORT' in settings,
    'Configuracoes sem driver continuam como antes': 'Taxa de atualização: não informada pelo firmware' in settings and 'Item { kind: Kind::Resolution' in settings,
}
for name, ok in checks.items():
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(checks.values())}/{len(checks)} contratos')
raise SystemExit(0 if all(checks.values()) else 1)
