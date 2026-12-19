#!/usr/bin/env python3
"""C32: o estilo FerStyle no QEMU.

Sobe a ISO, desbloqueia, abre Configuracoes -> Estilo (pagina 4) e escolhe o FerStyle pelo teclado (Direita). Confere:
  1. a interface troca o estilo ("[fer] estilo: ferstyle") e a tela muda (preto neutro + faixa de arco-iris);
  2. a escolha e gravada nas preferencias ("[prefs] gravado: ... estilo ferstyle");
  3. os apps de processo proprio recebem o estilo (Arquivos: "[arquivos] estilo: ferstyle") e desenham nele;
  4. Esquerda volta ao Fer (o padrao) e a gravacao acompanha.

Uso: python3 tools/qemu/test-ferstyle.py   (depois de `make iso`; capturas em build/gui-shots/ferstyle-*.png)
"""
import os, sys, time, types

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
os.chdir(ROOT)
_src = open(os.path.join(ROOT, "tools", "qemu", "test-gui.py")).read()
tg = types.ModuleType("tg"); tg.__file__ = os.path.join(ROOT, "tools", "qemu", "test-gui.py")
sys.argv = [sys.argv[0]]
exec(compile(_src[:_src.index("\ndef phase1")], "test-gui.py", "exec"), tg.__dict__)


def rainbow_hues(px, w, y, x0, x1):
    """Quantos tons diferentes (vermelho, laranja/amarelo, verde, ciano/azul, roxo) aparecem na linha `y`."""
    seen = set()
    row = px[y * w * 3:(y + 1) * w * 3]
    for x in range(x0, x1, 4):
        r, g, b = row[x * 3:x * 3 + 3]
        if max(r, g, b) < 120 or max(r, g, b) - min(r, g, b) < 80: continue
        if r > 180 and g < 120 and b < 120: seen.add("vermelho")
        elif r > 180 and g > 130 and b < 100: seen.add("amarelo")
        elif g > 150 and r < 140 and b < 150: seen.add("verde")
        elif b > 180 and r < 120: seen.add("azul")
        elif r > 120 and b > 140 and g < 100: seen.add("roxo")
    return seen


def find_rainbow_row(px, w, h):
    best = (0, -1)
    for y in range(60, min(h, 140)):
        n = len(rainbow_hues(px, w, y, 0, w))
        if n > best[0]: best = (n, y)
    return best


def neutral_ratio(px, w, box):
    x0, y0, x1, y1 = box
    n = t = 0
    for y in range(y0, y1, 4):
        row = px[y * w * 3:(y + 1) * w * 3]
        for x in range(x0, x1, 4):
            r, g, b = row[x * 3:x * 3 + 3]
            t += 1
            if max(r, g, b) - min(r, g, b) <= 3: n += 1
    return n / max(t, 1)


def main():
    s = tg.Session("ferstyle")
    try:
        tg.boot(s, "ferstyle")
        tg.unlock_with_keyboard(s, "ferstyle")
        tg.check(s.open_app("config", "Settings") is not None, "abrir Configuracoes pela busca")
        for i in range(1, 5):
            n0 = s.mark(); s.key("down", 1.0)
            st = s.state(n0, rf"tela Home, app Some\(Settings\), pagina {i}")
        tg.check(st is not None, "Baixo x4 -> pagina 4 (Estilo)")
        time.sleep(1.0)
        w, h, fer = s.shot("ferstyle-1-estilo-fer")
        n_fer, _ = find_rainbow_row(fer, w, h)
        tg.check(neutral_ratio(fer, w, (0, 120, 300, 700)) < 0.5, "no Fer a barra lateral e cinza-azulada (padrao)")
        n0 = s.mark()
        s.key("right", 1.5)
        tg.check(s.wait_for("[fer] estilo: ferstyle", 15, n0) is not None, "Direita na pagina Estilo escolhe o FerStyle")
        time.sleep(1.5)
        w, h, fs = s.shot("ferstyle-2-estilo-ferstyle")
        tg.check(tg.diff_ratio(fer, fs) > 0.05, "a tela inteira mudou de estilo")
        n_fs, y_fs = find_rainbow_row(fs, w, h)
        tg.check(n_fs >= 4, f"a faixa de arco-iris aparece embaixo do cabecalho ({n_fs} tons na linha {y_fs}; no Fer: {n_fer})")
        tg.check(neutral_ratio(fs, w, (0, 120, 300, 700)) > 0.8, "no FerStyle os fundos sao cinza neutro/preto (sem a tinta azulada)")
        pref = s.wait_for(r"\[prefs\] gravado: brilho \d+% volume \d+% estilo ferstyle", 20, n0, regex=True)
        tg.check(pref is not None, "a escolha foi gravada nas preferencias (estilo ferstyle)")
        tg.check(s.minimize() is not None, "a tecla Windows minimiza as Configuracoes")
        time.sleep(1.0)
        w, h, home = s.shot("ferstyle-3-inicio")
        n1 = s.mark()
        tg.check(s.open_app("arquivos", "Files") is not None, "abrir Arquivos (processo proprio)")
        tg.check(s.wait_for("[arquivos] estilo: ferstyle", 20, n1) is not None, "o Arquivos (processo proprio) recebeu o estilo")
        time.sleep(2.5)
        w, h, fil = s.shot("ferstyle-4-arquivos")
        tg.check(neutral_ratio(fil, w, (0, 130, 200, 600)) > 0.6, "o Arquivos desenha no FerStyle (barra lateral neutra)")
        tg.check(s.minimize() is not None, "a tecla Windows minimiza o Arquivos")
        # de volta ao Fer
        tg.check(s.open_app("config", "Settings") is not None, "abrir Configuracoes de novo (fica na pagina Estilo)")
        n2 = s.mark()
        s.key("left", 1.5)
        tg.check(s.wait_for("[fer] estilo: fer\n", 15, n2) is not None or s.wait_for("[fer] estilo: fer\r", 1, n2) is not None, "Esquerda volta ao Fer")
        time.sleep(1.5)
        w, h, back = s.shot("ferstyle-5-volta-fer")
        tg.check(tg.diff_ratio(back, fs) > 0.05 and neutral_ratio(back, w, (0, 120, 300, 700)) < 0.5, "o Fer voltou (cinza-azulado)")
        tg.check(s.wait_for(r"\[prefs\] gravado: brilho \d+% volume \d+% estilo fer\b", 20, n2, regex=True) is not None, "a volta ao Fer tambem e gravada")
        lg = s.gui_log()
        tg.check("panic" not in lg.lower() and "FAULT" not in lg, "sem panico nem falha de pagina")
    finally:
        s.kill()
    print("\nFerStyle no QEMU: " + ("TUDO OK" if not tg.fails else f"{len(tg.fails)} FALHA(S)"))
    sys.exit(1 if tg.fails else 0)


if __name__ == "__main__":
    main()
