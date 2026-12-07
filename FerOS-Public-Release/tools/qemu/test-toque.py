#!/usr/bin/env python3
"""C22.2: arrastar com o toque em processo proprio, sem mais nada acontecendo (sem quedas de teste).

O QEMU nao tem o painel I2C do Surface: `fer.test.crash=toque` liga no input-svc um painel sintetico que faz um gesto
a cada 3 s (60 relatorios a cada 8 ms = meio segundo, como arrastar para desbloquear; nos gestos pares sem "soltou",
como o painel de verdade). Confere, na interface: cada gesto chega inteiro (toca, movimentos, solta), na ordem, a
interface nunca solta o dedo no meio, e o maior intervalo entre dois movimentos entregues durante o arrasto.
"""
import importlib.util, os, re, statistics, sys, time

spec = importlib.util.spec_from_file_location("selfheal", os.path.join(os.path.dirname(__file__), "test-selfheal.py"))
sh = importlib.util.module_from_spec(spec); spec.loader.exec_module(sh)
sh.OUT = "build/toque"; os.makedirs(sh.OUT, exist_ok=True)
sh.PARAMS = "fer.test.crash=toque"
fails = []
def check(ok, msg):
    print(("  ok: " if ok else "  FALHA: ") + msg, flush=True)
    if not ok: fails.append(msg)

iso = sh.make_iso()
print(f"== ISO de teste: {iso} ({sh.PARAMS}); processadores: {os.environ.get('FER_SMP', '2')}", flush=True)
vm = sh.Vm(iso)
try:
    check(vm.wait(r"\[fer\] primeiro quadro em", 400) is not None, "a interface subiu")
    m0 = vm.mark()
    time.sleep(50)
    log = vm.log()[m0:]
finally:
    vm.q.kill(); vm.q.wait()
ev = re.findall(r"\[toque\] teste: interface recebeu (TOCA|SOLTA)", log)
gaps = [int(g) for g in re.findall(r"SOLTA em \(\d+,\d+\); \d+ movimentos no arrasto, maior intervalo (\d+) ms", log)]
moves = [int(g) for g in re.findall(r"SOLTA em \(\d+,\d+\); (\d+) movimentos no arrasto", log)]
pgaps = [int(g) for g in re.findall(r"maior intervalo entre buscas da interface (\d+) ms", log)]
alterna = all(ev[i] != ev[i + 1] for i in range(len(ev) - 1))
check(len(gaps) >= 10 and alterna, f"{len(gaps)} arrastos inteiros na interface, toca/solta sempre alternando")
check("a interface soltou por tempo" not in log, "a interface nunca soltou o dedo no meio do arrasto")
if gaps:
    med = statistics.median(gaps)
    print(f"   maior intervalo entre movimentos por arrasto (ms): {gaps}")
    print(f"   movimentos entregues por arrasto (de 60): {moves}")
    print(f"   maior intervalo entre buscas da interface por arrasto (ms): {pgaps}")
    check(med <= 50, f"arrasto continuo: mediana do maior intervalo {med:.0f} ms (ate 50 ms)")
st = re.findall(r"\[fer\] travada: (.+?) (\d+) ms", log)
print(f"   travadas da interface no periodo: {len(st)} {st[:5]}")
print("\nTOQUE: " + ("TUDO OK" if not fails else f"{len(fails)} falha(s)"))
sys.exit(1 if fails else 0)
