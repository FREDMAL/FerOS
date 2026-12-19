#!/usr/bin/env python3
"""C3.195 — contratos estaticos: imagens de fundo do CSS, `::before`/`::after`, texto contornando flutuantes no motor
do navegador, e as fontes proprias do Fer (FerUi, Ferlibri, FerCon) na interface e nas paginas. Nao substituem o
aparelho."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
w = lambda f: rd(f"system/runtime/netcore/src/web/{f}")
css, style, layout, wmod, wtests = w("css.rs"), w("style.rs"), w("layout.rs"), w("mod.rs"), w("tests.rs")
gfx, view, browser = rd("sdk/fer-core/src/gfx.rs"), rd("sdk/fer-core/src/shell/browser/webview.rs"), rd("sdk/fer-core/src/shell/browser.rs")
gen, readme = rd("tools/generators/make-fer-fonts.py"), rd("sdk/fer-core/assets/README.md")
mkf, build = rd("Makefile"), rd("tools/build/build-userland.sh")
assets = R / "sdk/fer-core/assets"
fonts = ["FerUi-Light", "FerUi-Regular", "FerUi-Semibold", "FerUi-Bold", "Ferlibri-Regular", "Ferlibri-Bold", "FerCon-Regular", "FerCon-Bold"]


def font_name(path):
    """Familia (nameID 16, senao 1) lida direto da tabela `name` do arquivo, sem fontTools."""
    import struct
    b = path.read_bytes()
    n = struct.unpack(">H", b[4:6])[0]
    for i in range(n):
        tag, _, off, ln = struct.unpack(">4sIII", b[12 + 16 * i:28 + 16 * i])
        if tag == b"name":
            t = b[off:off + ln]
            cnt, so = struct.unpack(">HH", t[2:6])
            found = {}
            for k in range(cnt):
                pid, eid, lid, nid, l2, o2 = struct.unpack(">6H", t[6 + 12 * k:18 + 12 * k])
                if pid == 3 and nid in (1, 16):
                    found[nid] = t[so + o2:so + o2 + l2].decode("utf-16-be")
            return found.get(16) or found.get(1)
    return None


checks = {
    # pseudo-elementos
    "seletor guarda ::before/::after (e :before/:after)": "pub struct Selector { pub comps: Vec<Compound>, pub combs: Vec<Comb>, pub pe: u8 }" in css
        and '"before" => { pe = PE_BEFORE;' in css and '"after" => { pe = PE_AFTER;' in css,
    "regras de pseudo separadas e so com content viram caixa": "let list = match rule.sel.pe { 0 => &mut matched, pe => &mut pmatched[(pe - 1).min(1) as usize] };" in style
        and '!pmatched[k].iter().any(|m| decl(m).name == "content")' in style,
    "content: strings com escapes, attr(), url(), aspas; sem icones de uso privado": "fn parse_content(v: &str, dom: &Dom, n: usize) -> Option<Vec<ContentPart>>" in style
        and "fn css_string(s: &str) -> String" in style and "0xE000..=0xF8FF" in style,
    "caixas entram na arvore": "pub fn insert_pseudos(dom: &mut Dom, st: &mut Styled)" in style and "style::insert_pseudos(&mut dom, &mut styled);" in wmod,
    # imagens de fundo
    "estilo: url, repeticao, posicao, tamanho": all(x in style for x in ("pub bg_img: Option<Rc<str>>,", "fn bg_position(t: &[&str]) -> [Len; 2]", "fn bg_size(t: &[&str]) -> BgSizeSpec", '"background-repeat" =>')),
    "layout: item BgImage e o ladrilho calculado": "BgImage { r: R, clip: R, img: u32, size: BgSize, pos: [BgLen; 2], rx: bool, ry: bool }," in layout
        and "pub fn bg_tile(area: R, natural: (f32, f32), size: BgSize, pos: [BgLen; 2]) -> R" in layout,
    "navegador: fundo repetido em pixels inteiros e cortado na caixa": "Item::BgImage { r, clip, img, size, pos, rx, ry } =>" in view and "let snap = |x0: f32, y0: f32, w: f32, h: f32, i: usize, j: usize| -> Rect" in view,
    "navegador: imagens que so o CSS pede baixam (e data: base64 local)": "extra: RefCell<Vec<(String, ImgState)>>," in browser and "fn next_extra_image(&mut self, shown: usize) -> bool" in browser
        and "pub(super) fn data_url_bytes(u: &str) -> Option<Vec<u8>>" in view,
    # flutuantes
    "flutuantes: contexto proprio, faixa livre, clear": all(x in layout for x in ("fn band(&self, x: f32, w: f32, y: f32, h: f32) -> (f32, f32)", "fn place_float(&mut self, f: usize, x: f32, w: f32, y: f32)",
        "fn clear_y(&self, side: u8) -> f32", "let bfc = !flow_child || s.clip")),
    "linhas quebradas uma a uma com a largura ao lado dos flutuantes": "let (mut lx, mut lw) = self.band(x, w, cy, strut);" in layout and "Frag::Float { node } =>" in layout,
    "testes do motor C3.195": all(t in wtests for t in ("fn c3195_text_flows_around_a_left_float_and_returns_below_it()", "fn c3195_before_and_after_create_boxes_with_content()",
        "fn c3195_clearfix_after_makes_the_parent_hold_its_floats()", "fn c3195_background_images_with_size_position_and_repeat()", "fn c3195_font_family_picks_ferui_ferlibri_or_fercon()")),
    "teste do navegador com fundo de verdade": "fn c3195_css_background_images_are_fetched_tiled_and_data_urls_decode_locally()" in browser,
    # fontes
    "arquivos das fontes com nome proprio": all((assets / f"{f}.ttf").exists() and font_name(assets / f"{f}.ttf") == f.split("-")[0] for f in fonts),
    "fontes antigas fora": not any((assets / x).exists() for x in ("Inter-Regular.otf", "DejaVuSansMono.ttf")),
    "licencas junto": all((assets / x).exists() for x in ("LICENSE-FerUi-OFL.txt", "LICENSE-Ferlibri-OFL.txt", "LICENSE-FerCon-DejaVu.txt")) and "Reserved" not in readme.split("Licenças")[0],
    "gerador: setas proprias, estreitamento e zero cortado": all(x in gen for x in ("def add_arrows(font):", "def condense(font, k):", "def slashed_zero(font):", "condense(f, 0.92)", '"wdth": 97')),
    "fer-core: Weight com as tres familias, lidas sob demanda": all(x in gfx for x in ("Bold,", "Doc,", "DocBold,", "MonoBold,", 'include_bytes!("../assets/FerUi-Regular.ttf")')) and any(f"fonts: [core::cell::OnceCell<Font>; {n}]," in gfx for n in (8, 12)),  # C32: + 4 da FerStyle Sans
    "paginas: font-family escolhe FerUi/Ferlibri/FerCon": "pub fn family_of(v: &str) -> Option<Family>" in style and "web::Font::Doc => Weight::Doc" in view and "pub enum Font { Regular, Bold, Light, Mono, Doc, DocBold }" in layout,
    "versao C3.195 ou depois": (any(f"version=0.24.0-C3.{v}" in build for v in range(195, 200)) or "version=0.25.0-C14" in build),
    "Makefile roda este contrato": "test-c3195-css-fontes-fer.py" in mkf,
}
ok = 0
for n, g in checks.items(): print(("PASS " if g else "FAIL ") + n); ok += bool(g)
print(f"{ok}/{len(checks)} contratos")
raise SystemExit(0 if ok == len(checks) else 1)
