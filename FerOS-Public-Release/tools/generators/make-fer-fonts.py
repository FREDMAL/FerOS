#!/usr/bin/env python3
"""C3.195 — gera as fontes do Fer a partir de fontes abertas (licença OFL / Bitstream Vera), com nomes próprios e
ajustes nossos:

- FerUi (a fonte da interface, no espírito da Segoe UI): Open Sans, instâncias Light/Regular/Semibold/Bold com
  largura 97 (um pouco mais compacta) e setas ← ↑ → ↓ desenhadas aqui (a Open Sans não tem).
- Ferlibri (documentos, no espírito da Calibri e da Arial): Carlito Regular/Bold.
- FerCon (código e terminal, no espírito da Consolas): DejaVu Sans Mono estreitada para 92 % (avanço de 0,55 em, como
  as monoespaçadas de código mais compactas) e com o zero cortado por uma barra.

Todas: só os caracteres que o Fer usa (o `fontdue` expande todos os glifos na memória), sem recursos de layout e sem
hinting, com a tabela de nomes reescrita (família, fabricante "FER ") e o aviso de direitos original mantido.

Uso: python3 tools/generators/make-fer-fonts.py [pasta de saída]   (padrão: sdk/fer-core/assets)
Precisa do fontTools e das fontes de origem instaladas (pacotes Debian fonts-open-sans/google-fonts,
fonts-crosextra-carlito e fonts-dejavu-core); os caminhos estão em SRC.
"""
import math
import sys
from pathlib import Path

from fontTools import subset
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

R = Path(__file__).resolve().parents[2]
OUT = Path(sys.argv[1]) if len(sys.argv) > 1 else R / "sdk/fer-core/assets"
SRC = {
    "opensans": "/usr/share/fonts/truetype/google-fonts/ofl/opensans/OpenSans[wdth,wght].ttf",
    "carlito": "/usr/share/fonts/truetype/crosextra/Carlito-{}.ttf",
    "dejavu": "/usr/share/fonts/truetype/dejavu/DejaVuSansMono{}.ttf",
}
# Latin básico, Latin-1, Latin Extended-A, pontuação, setas e alguns símbolos e marcadores usados pela interface e pelo
# navegador (marcadores de lista, a seta de <select>)
UNICODES = ("U+0020-007E,U+00A0-017F,U+2010-2015,U+2018-201F,U+2022,U+2026,U+2030,U+2039,U+203A,U+20AC,U+2122,"
            "U+2190-2193,U+2212,U+2215,U+2248,U+2260,U+2264,U+2265,U+25AA,U+25B4,U+25B8,U+25BE,U+25C2,U+25E6")
VERSION = "1.000"


def contour_area(pts):
    return sum(x0 * y1 - x1 * y0 for (x0, y0), (x1, y1) in zip(pts, pts[1:] + pts[:1])) / 2.0


def outer_sign(font, gname):
    """Sinal da área do contorno externo (o de maior área) de um glifo: os contornos novos seguem o mesmo sentido."""
    g = font["glyf"][gname]
    coords, ends = g.coordinates, g.endPtsOfContours
    best, start = 0.0, 0
    for e in ends:
        a = contour_area([tuple(coords[i]) for i in range(start, e + 1)])
        if abs(a) > abs(best):
            best = a
        start = e + 1
    return 1.0 if best > 0 else -1.0


def draw_polys(polys, sign):
    pen = TTGlyphPen(None)
    for poly in polys:
        if (contour_area(poly) > 0) != (sign > 0):
            poly = poly[::-1]
        pen.moveTo(poly[0])
        for p in poly[1:]:
            pen.lineTo(p)
        pen.closePath()
    return pen.glyph()


def add_glyph(font, name, codepoint, glyph, adv):
    order = font.getGlyphOrder()
    if name not in order:
        font.setGlyphOrder(order + [name])
    font["glyf"][name] = glyph
    glyph.recalcBounds(font["glyf"])
    font["hmtx"][name] = (adv, getattr(glyph, "xMin", 0))
    for t in font["cmap"].tables:
        if t.isUnicode():
            t.cmap[codepoint] = name


def stroke_rect(p0, p1, t):
    """Retângulo de espessura `t` em volta do segmento p0-p1."""
    (x0, y0), (x1, y1) = p0, p1
    dx, dy = x1 - x0, y1 - y0
    n = math.hypot(dx, dy) or 1.0
    ox, oy = -dy / n * t / 2, dx / n * t / 2
    return [(round(x0 + ox), round(y0 + oy)), (round(x1 + ox), round(y1 + oy)), (round(x1 - ox), round(y1 - oy)), (round(x0 - ox), round(y0 - oy))]


def add_arrows(font):
    """Setas ← ↑ → ↓ no peso da fonte: haste na altura do hífen, ponta aberta em 45°."""
    glyf, cmap = font["glyf"], font.getBestCmap()
    hy = glyf[cmap[ord("-")]]
    hy.recalcBounds(glyf)
    t = (hy.yMax - hy.yMin) * 0.9              # espessura do traço: um pouco menos que a altura do hífen
    axis = (hy.yMax + hy.yMin) / 2             # eixo matemático
    upm = font["head"].unitsPerEm
    adv = round(upm * 0.86)
    side = round(upm * 0.11)
    head = adv * 0.30
    sign = outer_sign(font, cmap[ord("o")])
    x0, x1 = side, adv - side
    tip_in = t * 0.5
    right = [
        stroke_rect((x0, axis), (x1 - tip_in, axis), t),
        stroke_rect((x1, axis), (x1 - head, axis + head), t),
        stroke_rect((x1, axis), (x1 - head, axis - head), t),
    ]
    # a ponta: um quadrado girado cobrindo o encontro dos dois traços (sem dente na quina)
    k = t * 0.5
    right.append([(round(x1 - k * 1.4), round(axis)), (round(x1 - k * 0.7), round(axis + k * 0.7)), (round(x1 + k * 0.35), round(axis)), (round(x1 - k * 0.7), round(axis - k * 0.7))])
    cx, cy = adv / 2, axis
    # as verticais ficam centradas na metade da altura das maiúsculas (da linha de base ao topo, como as letras)
    cap = font["OS/2"].sCapHeight or round(upm * 0.71)

    def rot(polys, ang):
        c, s = math.cos(ang), math.sin(ang)
        dy = (cap / 2 - cy) if abs(s) > 0.5 else 0.0
        return [[(round(cx + (x - cx) * c - (y - cy) * s), round(cy + dy + (x - cx) * s + (y - cy) * c)) for x, y in p] for p in polys]

    for name, cp, ang in (("arrowright", 0x2192, 0.0), ("arrowup", 0x2191, math.pi / 2), ("arrowleft", 0x2190, math.pi), ("arrowdown", 0x2193, -math.pi / 2)):
        add_glyph(font, name, cp, draw_polys(rot(right, ang), sign), adv)


def condense(font, k):
    """Estreita todos os glifos (e os avanços) por `k` na horizontal."""
    glyf, hmtx = font["glyf"], font["hmtx"]
    for name in font.getGlyphOrder():
        g = glyf[name]
        if g.isComposite():
            for c in g.components:
                c.x = round(c.x * k)
        elif g.numberOfContours > 0:
            g.coordinates.scale((k, 1.0))
            g.coordinates.toInt()
    for name in font.getGlyphOrder():
        g = glyf[name]
        g.recalcBounds(glyf)
        adv, _ = hmtx[name]
        hmtx[name] = (round(adv * k), getattr(g, "xMin", 0) if g.numberOfContours != 0 else 0)
    font["hhea"].advanceWidthMax = max(a for a, _ in hmtx.metrics.values())
    os2 = font["OS/2"]
    os2.xAvgCharWidth = round(os2.xAvgCharWidth * k)


def slashed_zero(font):
    """Zero com barra diagonal (0 diferente de O), no sentido e na espessura dos traços da fonte."""
    glyf, cmap = font["glyf"], font.getBestCmap()
    name = cmap[ord("0")]
    g = glyf[name]
    if g.isComposite():
        return
    coords, ends, flags = g.coordinates, g.endPtsOfContours, list(g.flags)
    contours, start = [], 0
    for e in ends:
        contours.append(([tuple(coords[i]) for i in range(start, e + 1)], flags[start:e + 1]))
        start = e + 1
    if len(contours) < 2:
        return
    contours.sort(key=lambda c: abs(contour_area(c[0])), reverse=True)
    # fica o anel (externo e contraforma); o ponto do meio do zero da DejaVu sai, a barra entra no lugar
    contours = contours[:2]
    outer, inner = contours[0][0], contours[1][0]
    ox0, ox1 = min(p[0] for p in outer), max(p[0] for p in outer)
    ix0, iy0 = min(p[0] for p in inner), min(p[1] for p in inner)
    ix1, iy1 = max(p[0] for p in inner), max(p[1] for p in inner)
    stem = ((ox1 - ox0) - (ix1 - ix0)) / 2
    a, b = (ix1 - ix0) / 2, (iy1 - iy0) / 2
    cx, cy = (ix0 + ix1) / 2, (iy0 + iy1) / 2
    f = 0.90  # passa da contraforma (0,707 na diagonal) e entra no anel, sem sair por fora
    slash = stroke_rect((cx - a * f, cy - b * f), (cx + a * f, cy + b * f), stem * 0.72)
    sign = 1.0 if contour_area(outer) > 0 else -1.0
    if (contour_area(slash) > 0) != (sign > 0):
        slash = slash[::-1]
    # acrescenta a barra como mais um contorno (só pontos sobre a curva), sem mexer nas curvas do zero
    from fontTools.ttLib.tables._g_l_y_f import GlyphCoordinates
    pts, fl, ends2 = [], [], []
    for c, f_ in contours + [(slash, [1, 1, 1, 1])]:
        pts += c
        fl += list(f_)
        ends2.append(len(pts) - 1)
    g.coordinates = GlyphCoordinates(pts)
    g.endPtsOfContours = ends2
    g.flags = bytearray(fl)
    g.numberOfContours = len(g.endPtsOfContours)
    g.recalcBounds(glyf)


def rename(font, family, style, notice):
    """Tabela de nomes própria (família, estilo, versão, fabricante), mantendo o aviso de direitos e a licença."""
    name = font["name"]
    copyright_ = name.getDebugName(0) or ""
    lic, lic_url = name.getDebugName(13) or "", name.getDebugName(14) or ""
    full = f"{family} {style}" if style != "Regular" else family
    ps = f"{family}-{style.replace(' ', '')}"
    rib = style if style in ("Regular", "Bold") else "Regular"
    fam1 = family if style in ("Regular", "Bold") else f"{family} {style}"
    keep = {0: f"{copyright_} {notice}".strip(), 1: fam1, 2: rib, 3: f"{VERSION};FER ;{ps}", 4: full, 5: f"Version {VERSION} (FerOS C3.195)", 6: ps,
            8: "Projeto FerOS", 10: notice, 13: lic, 14: lic_url, 16: family, 17: style}
    name.names = []
    for nid, val in keep.items():
        if val:
            name.setName(val, nid, 3, 1, 0x409)
            name.setName(val, nid, 1, 0, 0)
    for t in ("STAT",):
        if t in font:
            del font[t]
    font["OS/2"].achVendID = "FER "
    font["head"].fontRevision = float(VERSION)


def finish(font, path):
    opts = subset.Options()
    opts.layout_features = []
    opts.hinting = False
    opts.desubroutinize = True
    opts.name_IDs = ["*"]
    opts.name_languages = ["*"]
    opts.notdef_outline = True
    opts.glyph_names = False
    opts.drop_tables += ["DSIG", "GPOS", "GSUB", "GDEF", "kern", "STAT", "MVAR", "HVAR", "fpgm", "prep", "cvt ", "gasp", "hdmx", "LTSH", "VDMX"]
    s = subset.Subsetter(opts)
    s.populate(unicodes=subset.parse_unicodes(UNICODES))
    s.subset(font)
    font.save(path)
    print(f"{path.name}: {path.stat().st_size} bytes, {len(font.getGlyphOrder())} glifos")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    ui_note = "FerUi: derivada da Open Sans para o FerOS (largura 97, setas próprias)."
    for style, wght in (("Light", 300), ("Regular", 400), ("Semibold", 600), ("Bold", 700)):
        f = TTFont(SRC["opensans"])
        f = instancer.instantiateVariableFont(f, {"wght": wght, "wdth": 97}, updateFontNames=False)
        add_arrows(f)
        rename(f, "FerUi", style, ui_note)
        finish(f, OUT / f"FerUi-{style}.ttf")
    libri_note = "Ferlibri: derivada da Carlito para o FerOS."
    for style in ("Regular", "Bold"):
        f = TTFont(SRC["carlito"].format(style))
        rename(f, "Ferlibri", style, libri_note)
        finish(f, OUT / f"Ferlibri-{style}.ttf")
    con_note = "FerCon: derivada da DejaVu Sans Mono para o FerOS (92 % da largura, zero cortado)."
    for style, suf in (("Regular", ""), ("Bold", "-Bold")):
        f = TTFont(SRC["dejavu"].format(suf))
        condense(f, 0.92)
        slashed_zero(f)
        rename(f, "FerCon", style, con_note)
        finish(f, OUT / f"FerCon-{style}.ttf")


if __name__ == "__main__":
    main()
