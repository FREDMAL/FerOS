#!/usr/bin/env python3
"""C3.182 — contratos estaticos: sensor de rotacao (acelerometro do Surface Go 1 pelo Intel ISH), rotacao automatica
com trava no painel rapido e animacao das trocas de rotacao. Nao substituem o aparelho."""
from pathlib import Path
import re
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
pci, ish, hidc, sen, ori, sim = rd("kernel/src/platform/pci.rs"), rd("system/drivers/input/sensorcore/src/ish.rs"), rd("system/drivers/input/sensorcore/src/hidc.rs"), rd("system/drivers/input/sensorcore/src/sensor.rs"), rd("system/drivers/input/sensorcore/src/orient.rs"), rd("system/drivers/input/sensorcore/src/sim.rs")
gui, grot, qs, anim = rd("apps/shell/src/main.rs"), rd("apps/shell/src/rotacao.rs"), rd("sdk/fer-core/src/shell/qs.rs"), rd("sdk/fer-core/src/rotanim.rs")
ws, gcargo, mkf = rd("Cargo.toml"), rd("apps/shell/Cargo.toml"), rd("Makefile")
isvc = rd("system/services/input-svc/src/rot.rs")  # C22
checks = {
    "kernel libera o ISH (8086:9D35, so BAR0, sem DMA)": "Allowed { vendor: 0x8086, device: 0x9D35, bars: &[(0, 64 * 1024)], dma: false, wake: true, subpage: false }" in pci and re.search(r"ALLOWED: \[Allowed; (1[89]|[2-9]\d)\]", pci) is not None,
    "IPC do ISH: registradores e campainhas como no Linux": all(x in ish for x in ("pub const HOST2ISH_DRBL: u32 = 0x48;", "pub const ISH2HOST_DRBL: u32 = 0x54;", "pub const ISH2HOST_MSG: u32 = 0x60;", "pub const HOST2ISH_MSG: u32 = 0xE0;", "pub const RMP2: u32 = 0x368;")),
    "partida: host pronto, acordar, reset do firmware respondido (ou pedido pelo host)": "MNG_RESET_NOTIFY_ACK" in ish and "host_reset_tried" in ish and "FWSTS_ISHTP_UP" in ish,
    "ISHTP: HBM, cliente HID pelo GUID, fragmentos de 124 bytes e creditos": "pub const HID_GUID" in ish and "FRAG_MAX" in ish and "fn give_credit(" in ish and "HBM_FLOW_CONTROL" in ish,
    "cliente HID: lista, descritores, propriedade e relatorios (com pedido periodico)": all(x in hidc for x in ("DM_ENUM_DEVICES", "GET_REPORT_DESCRIPTOR", "SET_FEATURE_REPORT", "PUBLISH_INPUT_REPORT_LIST", "GET_INPUT_REPORT")),
    "sensor HID: acelerometro 3D, eixos, energia D0, relato e intervalo": all(x in sen for x in ("U_ACCEL_3D: u32 = 0x20_0073", "U_POWER_D0", "U_REPORTING_ALL", "U_REPORT_INTERVAL", "pub fn configure(")),
    "orientacao: histerese, 400 ms e tablet deitado ignorado; eixos configuraveis": "pub const HOLD_MS: u64 = 400;" in ori and "MIN_TILT" in ori and "pub struct AxisMap" in ori,
    "firmware simulado para os testes": "impl Regs for Fake" in sim and "pub fn fw_reset(" in sim,
    # C22: o driver do ISH foi para o input-svc (processo proprio); a interface aplica a preferencia e as rotacoes
    "GUI liga o driver, grava diagnostico e a trava": "rotacao::Rotacao::init(&mut shell)" in gui and "rotsens.poll(&mut shell" in gui and 'rotacao::cfg_set("auto"' in gui and (("/downloads/sensor-diag.txt" in grot and "pci_find(0x8086, ISH_DEVICE, 0)" in grot) or ("/downloads/sensor-diag.txt" in isvc and "pci_find(0x8086, ISH_DEVICE, 0)" in isvc and "touch::rotation_events()" in grot)),
    "shell: rotacao automatica so com o sensor; botao do painel trava": "pub fn sensor_rotation(" in qs and "pub fn set_auto_rotation(" in qs and "Rotação automática ligada" in qs,
    "animacao: quadro de antes guardado, gira e cruza as duas imagens": "pub fn take_rotation_snapshot(" in qs and "pub struct RotAnim" in anim and "fn fit(" in anim and "fer_core::rotanim::RotAnim::new(old_px, new_px" in gui and "fn phys_frame(" in gui,
    "animacao: plano de video por hardware escondido e 2x2 se pesado": "hh.overlay_hide(); video.overlay_shown(false);" in gui and "ranim_step = 2" in gui,
    "sensorcore no workspace e na GUI": '"system/drivers/input/sensorcore"' in ws and ('sensorcore = { path = "../../system/drivers/input/sensorcore" }' in gcargo or 'sensorcore = { path = "../../drivers/input/sensorcore" }' in rd("system/services/input-svc/Cargo.toml")),
    "Makefile roda este contrato": "test-c3182-rotacao.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
