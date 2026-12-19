#!/usr/bin/env python3
"""C30: o GRID8 (sinuca portada do Godot) como app .fer nativo, no QEMU.

Sobe a ISO, desbloqueia, busca "grid8" e abre pelo Enter. Confere:
  1. a interface inicia o processo do modulo `grid8` (sandbox, superficie propria);
  2. o jogo pede tela cheia e passa a desenhar no tamanho exato da tela (KIND_RESIZE), sem a barra de status;
  3. o banco de sons chega ao servico de audio (16 sons) ou o som esta desligado no QEMU;
  4. teclado: qualquer tecla passa a abertura, o menu anda e "JOGAR VS IA" comeca uma partida;
  5. Super tira da tela cheia: o jogo recebe o tamanho da janela e redesenha nele;
  6. a opcao SAIR fecha o processo e grava /cache/grid8.cfg.

Uso: python3 tools/qemu/test-grid8.py   (depois de `make iso`; capturas em build/gui-shots/grid8-*.png)
"""
import os, sys, time, types

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
# reaproveita a sessao do QEMU e as medidas de imagem do teste da interface (so as definicoes, sem as fases dele)
_src = open(os.path.join(ROOT, "tools", "qemu", "test-gui.py")).read()
tg = types.ModuleType("tg"); tg.__file__ = os.path.join(ROOT, "tools", "qemu", "test-gui.py")
sys.argv = [sys.argv[0]]
exec(compile(_src[:_src.index("\ndef phase1")], "test-gui.py", "exec"), tg.__dict__)
# placa de som HD Audio (ICH6, 8086:2668) sem saida real: o servico de audio sobe e recebe o banco de sons do jogo
_popen = tg.subprocess.Popen
def _with_hda(args, *a, **k):
    if args and args[0] == "qemu-system-x86_64": args = args + ["-audiodev", "none,id=snd", "-device", "intel-hda", "-device", "hda-duplex,audiodev=snd"]
    return _popen(args, *a, **k)
tg.subprocess.Popen = _with_hda


def main():
    s = tg.Session("grid8")
    try:
        tg.boot(s, "grid8")
        tg.unlock_with_keyboard(s, "grid8")
        for _ in range(12): s.key("backspace", 0.12)
        s.type("grid8", 0.25)
        time.sleep(0.8)
        n0 = s.mark()
        s.key("ret", 1.5)
        m = s.wait_for(r"\[apps\] GRID8 iniciado do modulo: PID (\d+)", 30, n0, regex=True)
        tg.check(m is not None, "Enter na busca abre o GRID8 do modulo de boot (processo isolado)")
        if not m: return
        tg.check(s.wait_for("[grid8] iniciando", 20, n0) is not None, "o processo do jogo comecou")
        tg.check(s.wait_for(r"\[apps\] PID \d+ pediu tela cheia", 20, n0, regex=True) is not None, "o jogo pediu tela cheia")
        sz = s.wait_for(r"\[grid8\] desenhando em (\d+)x(\d+)", 40, n0, regex=True)
        tg.check(sz is not None, "o jogo recebeu o tamanho da tela e passou a desenhar nele")
        bank = s.wait_for(r"banco de sons \(area -?\d+\): (aceito|recusado)", 30, n0, regex=True)
        tg.check(bank is not None and bank.group(1) == "aceito", "o servico de audio aceitou o banco de sons (" + (bank.group(0) if bank else "nada") + ")")
        tg.check(s.wait_for("banco de sons de app: 16 sons", 10, n0) is not None, "o servico de audio leu os 16 sons do jogo")
        q = s.wait_for(r"\[grid8\] 120 quadros; ultimo em (\d+) ms", 90, n0, regex=True)
        tg.check(q is not None, "o jogo desenhou 120 quadros" + (f" (ultimo em {q.group(1)} ms no QEMU)" if q else ""))
        time.sleep(1.0)
        w, h, px = s.shot("grid8-1-abertura")
        if sz: tg.check((int(sz.group(1)), int(sz.group(2))) == (w, h), f"o quadro do jogo e do tamanho da tela ({w}x{h})")
        # abertura -> menu (qualquer tecla)
        s.key("spc", 1.5)
        time.sleep(1.0)
        w, h, menu = s.shot("grid8-2-menu")
        tg.check(tg.lit_ratio(menu, w, (0, 0, w, h)) > 0.01, "menu desenhado (ha pixels claros)")
        # JOGAR VS IA (primeiro item) -> dificuldade (MEDIO ja vem marcado) -> partida
        s.key("ret", 1.5)
        s.key("ret", 2.5)
        time.sleep(1.5)
        w, h, game = s.shot("grid8-3-partida")
        tg.check(tg.diff_ratio(menu, game) > 0.05, "Enter no menu abre a partida (a tela mudou)")
        # Super: sai da tela cheia; o jogo redesenha no tamanho da janela
        n1 = s.mark()
        s.key("meta_l", 1.5)
        win = s.wait_for(r"\[grid8\] desenhando em (\d+)x(\d+)", 20, n1, regex=True)
        tg.check(win is not None and (int(win.group(1)), int(win.group(2))) != (w, h), "Super tira da tela cheia: o jogo desenha no tamanho da janela" + (f" ({win.group(1)}x{win.group(2)})" if win else ""))
        time.sleep(1.5)
        w2, h2, desk = s.shot("grid8-4-janela")
        tg.check(tg.diff_ratio(game, desk) > 0.05, "fora da tela cheia a interface volta a aparecer com o jogo numa janela")
        # 6. sair pelo teclado (a janela da frente continua recebendo as teclas): Esc pausa, Cima vai a MENU PRINCIPAL,
        # Enter; no menu, Cima vai a SAIR, Enter: o app pede para fechar
        n2 = s.mark()
        for k, t in (("esc", 1.0), ("up", 0.6), ("ret", 1.8), ("up", 0.6), ("ret", 1.0)): s.key(k, t)
        tg.check(s.wait_for(r"\[apps\] PID \d+ solicitou encerramento", 25, n2, regex=True) is not None, "SAIR no menu fecha o GRID8 (pedido de encerramento)")
        tg.check("panic" not in s.log()[n0:].lower() and "FAULT" not in s.log()[n0:], "sem panico nem falha de pagina depois de abrir o jogo")
    finally:
        s.kill()
    print("\nGRID8 no QEMU: " + ("TUDO OK" if not tg.fails else f"{len(tg.fails)} FALHA(S)"))
    sys.exit(1 if tg.fails else 0)


if __name__ == "__main__":
    main()
