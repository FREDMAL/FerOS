#!/usr/bin/env python3
"""C32 — gera a FerStyle Sans, a fonte do estilo FerStyle.

Base: Ubuntu (Ubuntu Font Licence 1.0, de Dalton Maag/Canonical), pesos 300/400/500/700, latim e latim estendido
(o pacote `@fontsource/ubuntu` do npm traz os arquivos WOFF). O que é nosso, no espírito da Segoe UI ("híbrida"):
- largura 96 (a Ubuntu é larga; a Segoe é mais compacta) e espaçamento entre letras 1,5 % menor;
- setas ← ↑ → ↓ desenhadas no peso de cada instância (as mesmas regras da FerUi);
- tabela de nomes própria: a licença da Ubuntu não deixa uma versão modificada usar o nome "Ubuntu".

Uso: python3 tools/generators/make-ferstyle-font.py PASTA_DO_FONTSOURCE [pasta de saída]
     (PASTA_DO_FONTSOURCE = onde `npm pack @fontsource/ubuntu` foi extraído, com `files/`)
"""
import importlib.util
import sys
from pathlib import Path

from fontTools.merge import Merger
from fontTools.ttLib import TTFont

R = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("ferfonts", R / "tools/generators/make-fer-fonts.py")
ff = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ff)

SRC = Path(sys.argv[1]) / "files"
OUT = Path(sys.argv[2]) if len(sys.argv) > 2 else R / "sdk/fer-core/assets"
TMP = Path("/tmp/ferstyle-src")
NOTE = "FerStyle Sans: derivada da Ubuntu para o FerOS (largura 96, espaço menor, setas próprias). Ubuntu Font Licence 1.0."


def tighten(font, k):
    """Diminui o espaço lateral de cada glifo (o avanço perde `k` do em, metade de cada lado)."""
    glyf, hmtx = font["glyf"], font["hmtx"]
    d = round(font["head"].unitsPerEm * k)
    for name in font.getGlyphOrder():
        g = glyf[name]
        adv, lsb = hmtx[name]
        if adv <= d * 4 or g.numberOfContours == 0 and not g.isComposite():
            continue
        if g.isComposite():
            for c in g.components:
                c.x -= d // 2
        else:
            g.coordinates.translate((-(d // 2), 0))
        g.recalcBounds(glyf)
        hmtx[name] = (adv - d, getattr(g, "xMin", 0))


def main():
    TMP.mkdir(exist_ok=True)
    OUT.mkdir(parents=True, exist_ok=True)
    for style, w in (("Light", 300), ("Regular", 400), ("Medium", 500), ("Bold", 700)):
        parts = []
        for sub in ("latin", "latin-ext"):
            f = TTFont(SRC / f"ubuntu-{sub}-{w}-normal.woff")
            f.flavor = None
            for t in ("GPOS", "GSUB", "GDEF", "kern"):
                if t in f:
                    del f[t]
            p = TMP / f"{sub}-{w}.ttf"
            f.save(p)
            parts.append(str(p))
        font = Merger().merge(parts)
        ff.condense(font, 0.96)
        tighten(font, 0.015)
        ff.add_arrows(font)
        ff.rename(font, "FerStyle Sans", style, NOTE)
        ff.finish(font, OUT / f"FerStyleSans-{style}.ttf")


if __name__ == "__main__":
    main()
