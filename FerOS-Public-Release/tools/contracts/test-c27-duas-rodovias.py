#!/usr/bin/env python3
"""C27: contratos estáticos das duas rodovias do IPC (ida: comandos e pedidos; volta: respostas e eventos).
Não substitui `cargo test` (os testes de verdade estão no kernel, no fer-abi e no fer-rt)."""
from pathlib import Path
import sys
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
abi, msgs, sysc = rd("sdk/fer-abi/src/rodovia.rs"), rd("kernel/src/ipc/messages.rs"), rd("kernel/src/syscall/mod.rs")
entry, group = rd("kernel/src/runtime/syscall_entry.rs"), rd("kernel/src/runtime/group.rs")
rod, svc, ipc = rd("system/runtime/fer-rt/src/rodovia.rs"), rd("system/runtime/fer-rt/src/svc.rs"), rd("apps/shell/src/ipc.rs")
gui, inp, acorda, app = rd("apps/shell/src/main.rs"), rd("system/services/input-svc/src/main.rs"), rd("system/runtime/fer-rt/src/acorda.rs"), rd("system/runtime/fer-rt/src/app.rs")
net, acpi, media = rd("system/services/net-svc/src/main.rs"), rd("system/services/acpi-svc/src/main.rs"), rd("system/services/media-svc/src/main.rs")
def ipc_fora_da_pilha():
    import re
    for f in (R / "kernel/src").rglob("*.rs"):
        src = f.read_text().split("#[cfg(test)]")[0]  # o que vem depois são testes de host (pilha de vários MiB)
        for line in src.splitlines():
            if "Ipc::new()" in line and not re.match(r"\s*(pub(\(\w+\))?\s+)?static\s", line) and "pub const fn new" not in line:
                print("  Ipc na pilha:", f.relative_to(R), line.strip()); return False
    return True

checks = {
    "ABI: syscalls 96 e 97, pistas e limites": "SYS_RODOVIA_ENVIAR: u64 = 96" in rd("sdk/fer-abi/src/syscall.rs") and "SYS_RODOVIA_RECEBER: u64 = 97" in rd("sdk/fer-abi/src/syscall.rs")
        and "pub const IDA_CAP: usize = 32;" in abi and "pub const VOLTA_CAP: usize = 64;" in abi and "MAX_PEDIDOS_POR_DESTINO" in abi,
    "kernel: duas filas por endpoint e reserva da resposta": "ida: Lane<IDA_CAPACITY>" in msgs and "volta: Lane<VOLTA_CAPACITY>" in msgs and "owed: [u8; MAX_ENDPOINTS]" in msgs
        and "e.owed[from] -= 1" in msgs and "fn event_room" in msgs,
    "kernel: serviço que cai devolve as reservas": "o.reserved = o.reserved.saturating_sub(n)" in msgs,
    "kernel: testes do engarrafamento": "fn c27_evento_em_massa_nao_engarrafa_a_resposta" in msgs and "fn c27_rodovia_enviar_e_receber_pelas_pistas" in sysc,
    "kernel: SYS_SEND/SYS_RECV de sempre continuam (user.S)": "SYS_SEND => SysResult::Ret(ipc_send(c.user, c.ipc, c.ipc_id, c.caps, c.send_mask, a, 0)" in sysc,
    "kernel: espera com prazo guardado e na grade de energia": "fn recv_block" in entry and "RECV_DEADLINE" in group and "energia::coalesce" in group,
    "fer-rt: mandar/pedir/responder/avisar/esperar": all(f"pub fn {f}(" in rod for f in ("mandar", "pedir", "responder", "avisar", "esperar", "devolver")),
    "svc: resposta sem tentar de novo e serviço dorme na ida": "rodovia::devolver(&carta, K_RSP" in svc and "sleep_ms(1); }" not in svc and "pub fn wait(&mut self, ms: u64)" in svc,
    "interface: distribuidor da volta e sono na volta": "pub fn wait(us: u64, lazy: bool)" in ipc and "ipc::wait(wait_us, shell.screen_off())" in gui and "gui-acorda\")" not in gui,
    "campainha pela volta (toque e botão)": "srv.ring()" in inp and "K_ACORDA" in acorda and "Port::find" not in inp,
    "eventos da interface vão pela volta do app": "rodovia::avisar(process.endpoint" in app,
    "serviços sem laços de espera no envio": "while sys::send(g, k, &p) < 0" not in net and "for _ in 0..20 { if app_protocol::send_parent" not in acpi and "fn send_volta" in net,
    "FerMedia: pedido de bloco reserva a resposta": "rodovia::pedir(c, kind, p)" in media,
    "Makefile roda este contrato": "test-c27-duas-rodovias.py" in rd("Makefile"),
    # C27.1: um `Ipc` tem ~237 KiB; na pilha de boot (256 KiB) derrubava o kernel (falha dupla, barra parada em 0%)
    "C27.1: nenhum Ipc na pilha do kernel (só static)": ipc_fora_da_pilha(),
    # C27.2: no KVM a LINT0 voltava mascarada do pré-voo e o boot parava na calibração do timer
    "C27.2: devolução da APIC liga o SVR antes das LVT": "w[n] = (APIC_SVR, snapshot.spurious); n += 1;" in rd("kernel/src/arch/x86_64/local_apic.rs")
        and "fn c27_2_devolucao_da_apic_desmascara_a_lint0_num_processador_estrito" in rd("kernel/src/arch/x86_64/local_apic.rs"),
    "C27.2: BSP sempre em virtual wire e espera do tique com prazo": "enable_local();\n    wr(R_LINT0, 0x700);" in rd("kernel/src/arch/x86_64/smp_hw.rs")
        and "unsafe fn wait_tick() -> bool" in rd("kernel/src/arch/x86_64/smp_hw.rs") and "fer.test.lint0_mask=1" in rd("kernel/src/runtime/platform.rs"),
    # C27.3: no KVM o disco IDE era ~20x mais lento e a interface ficava 99% ocupada gravando diagnósticos
    "C27.3: setores do IDE com rep insw/outsw": "rep insw" in rd("kernel/src/runtime/platform.rs") and "c.dev.io_ins16(0x1F0, buf)" in sysc,
    "C27.3: latências regravadas no máximo a cada 60 s": "LAT_SAVE_EVERY_MS: u64 = 60_000" in rd("apps/shell/src/stall.rs"),
    "C27.3: sem controlador I2C a busca do toque para": "touch_retry = u64::MAX;" in gui and "touch_retry == u64::MAX { touch_retry = sys::time_ms()" in gui,
    "C27.3: Monitor não conta o fim da volta duas vezes": "acc.update += lap!();\n        // dedo" in gui or "        acc.update += lap!();" in gui,
}
ok = 0
for k, v in checks.items():
    print(("PASS " if v else "FAIL ") + k); ok += bool(v)
print(f"{ok}/{len(checks)} contratos")
sys.exit(0 if ok == len(checks) else 1)
