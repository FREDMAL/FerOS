//! Layout em caixas (C3.193): cada elemento vira uma caixa com margem, borda, preenchimento e conteúdo. As caixas
//! se arrumam como num navegador:
//! - **bloco**: uma embaixo da outra, com margens que se juntam e `margin: auto` centralizando;
//! - **linha**: o texto quebra por palavra, com fontes e cores misturadas, `text-align`, e caixas `inline-block`,
//!   imagens e campos no meio do texto;
//! - **flex**: linha ou coluna, `wrap`, `grow`/`shrink`/`basis`, `justify-content`, `align-items` e `gap`;
//! - **grid**: colunas (`px`, `%`, `fr`, `repeat()`, `auto-fill`) e `span`;
//! - **tabela**: cada linha divide a largura entre as células;
//! - **posicionadas**: `relative` desloca; `absolute`/`fixed` saem do fluxo e se prendem ao ancestral posicionado;
//! - **flutuantes** (C3.195): cada um vai para o lado dele, o mais alto que couber; o texto das linhas seguintes e dos
//!   blocos vizinhos contorna (cada linha fica só com a largura livre ao lado deles); `clear` desce até depois deles; e
//!   quem cria um contexto próprio (`overflow`, `inline-block`, flex, grid, célula, flutuante, posicionado) os contém;
//! - imagens de fundo (C3.195): `background-image` com tamanho (`cover`, `contain`, comprimentos), posição e repetição.
//!
//! O resultado é uma lista do que desenhar, já com posições em px CSS da página: retângulos com cantos arredondados
//! e gradiente, bordas, textos, imagens, campos e áreas de link.
use alloc::string::String;
use alloc::vec::Vec;

use super::css::{Len, Rgba, Viewport};
use super::dom::{Dom, NodeKind};
use super::style::{AlignItems, BgSizeSpec, Display, Family, Float, GridTrack, Justify, ListStyle, Position, Style, TextAlign, WhiteSpace};

/// Fonte de um texto. `Regular`/`Bold`/`Light` são da FerUi; `Doc`/`DocBold` da Ferlibri; `Mono` da FerCon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Font { Regular, Bold, Light, Mono, Doc, DocBold }

/// Comprimento de fundo: px + percentual (da área da caixa, ou da sobra entre a caixa e a imagem na posição).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct BgLen { pub px: f32, pub pct: f32 }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BgSize { Auto, Cover, Contain, Len(Option<BgLen>, Option<BgLen>) }

/// Retângulo da primeira imagem de fundo (antes de repetir), na área `area`, para uma imagem de tamanho natural
/// `natural`. Quem desenha repete a partir dela para os lados pedidos e corta na caixa.
pub fn bg_tile(area: R, natural: (f32, f32), size: BgSize, pos: [BgLen; 2]) -> R {
    let (nw, nh) = natural;
    if nw <= 0.0 || nh <= 0.0 { return R::new(area.x, area.y, 0.0, 0.0); }
    let (tw, th) = match size {
        BgSize::Auto => (nw, nh),
        BgSize::Cover => { let k = (area.w / nw).max(area.h / nh); (nw * k, nh * k) }
        BgSize::Contain => { let k = (area.w / nw).min(area.h / nh); (nw * k, nh * k) }
        BgSize::Len(w, h) => {
            let r = |l: BgLen, base: f32| l.px + l.pct * base / 100.0;
            match (w.map(|l| r(l, area.w)), h.map(|l| r(l, area.h))) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, w * nh / nw),
                (None, Some(h)) => (h * nw / nh, h),
                (None, None) => (nw, nh),
            }
        }
    };
    let x = area.x + pos[0].px + (area.w - tw) * pos[0].pct / 100.0;
    let y = area.y + pos[1].px + (area.h - th) * pos[1].pct / 100.0;
    R::new(x, y, tw.max(0.0), th.max(0.0))
}

/// Mede texto (em px CSS) com as fontes de quem desenha.
pub trait Measure {
    fn width(&mut self, s: &str, size: f32, font: Font) -> f32;
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct R { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R { R { x, y, w, h } }
    pub fn contains(&self, x: f32, y: f32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// Lugar reservado que ficou sem uso.
    Nop,
    Rect { r: R, color: Rgba, radius: f32, grad: Option<(Rgba, Rgba)> },
    Border { r: R, w: [f32; 4], c: [Rgba; 4], radius: f32 },
    /// `y` = topo da caixa da fonte (como `Canvas::text`).
    Text { x: f32, y: f32, size: f32, font: Font, color: Rgba, text: String, underline: bool, strike: bool, link: u32, w: f32 },
    Image { r: R, img: u32, link: u32 },
    /// Imagem de fundo: `r` = área onde ela se posiciona (caixa do preenchimento), `clip` = onde aparece (caixa da
    /// borda). Repete na horizontal (`rx`) e/ou vertical (`ry`).
    BgImage { r: R, clip: R, img: u32, size: BgSize, pos: [BgLen; 2], rx: bool, ry: bool },
    /// Conteúdo de um campo (valor/placeholder/cursor): quem desenha põe o texto; a moldura já veio como Rect/Border.
    Field { r: R, field: u32, size: f32, color: Rgba },
    /// Área de toque de um link que é uma caixa (cartão, botão, logo).
    Hit { r: R, link: u32 },
    PushClip(R),
    PopClip,
}

impl Item {
    fn shift(&mut self, dx: f32, dy: f32) {
        match self {
            Item::Rect { r, .. } | Item::Border { r, .. } | Item::Image { r, .. } | Item::Field { r, .. } | Item::Hit { r, .. } | Item::PushClip(r) => { r.x += dx; r.y += dy; }
            Item::BgImage { r, clip, .. } => { r.x += dx; r.y += dy; clip.x += dx; clip.y += dy; }
            Item::Text { x, y, .. } => { *x += dx; *y += dy; }
            Item::Nop | Item::PopClip => {}
        }
    }
    fn fade(&mut self, k: f32) {
        let f = |c: &mut Rgba| { let a = ((*c >> 24) as f32 * k) as u32; *c = (*c & 0x00ff_ffff) | (a.min(255) << 24); };
        match self {
            Item::Rect { color, grad, .. } => { f(color); if let Some((a, b)) = grad { f(a); f(b); } }
            Item::Border { c, .. } => { for x in c.iter_mut() { f(x); } }
            Item::Text { color, .. } | Item::Field { color, .. } => f(color),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind { Text, Submit, Button }

#[derive(Clone, Debug, PartialEq)]
pub struct WebField { pub kind: FieldKind, pub name: String, pub value: String, pub placeholder: String, pub node: u32 }

#[derive(Clone, Debug, PartialEq)]
pub struct WebImage { pub src: String, pub alt: String }

/// Página pronta para desenhar.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub items: Vec<Item>,
    pub width: f32,
    pub height: f32,
    pub bg: Rgba,
    pub links: Vec<String>,
    pub images: Vec<WebImage>,
    pub fields: Vec<WebField>,
}

const MAX_DEPTH: u32 = 150;

pub struct Ctx<'a> {
    pub dom: &'a Dom,
    pub st: &'a [Option<Style>],
    pub m: &'a mut dyn Measure,
    pub vp: Viewport,
    /// Tamanho natural de uma imagem já baixada (px), pelo `src`.
    pub img_size: &'a dyn Fn(&str) -> Option<(f32, f32)>,
    pub page: Page,
    intr: Vec<Option<(f32, f32)>>,
    /// Absolutos esperando o ancestral posicionado terminar: (nó, x/y da posição estática).
    abs: Vec<Vec<(usize, f32, f32)>>,
    link: u32,
    depth: u32,
    /// Flutuantes já postos (coordenadas da página); os de `float_base` em diante são do contexto atual.
    floats: Vec<Flt>,
    float_base: usize,
    /// O próximo `block()` é um filho de bloco no fluxo normal (não cria contexto de flutuantes próprio por si).
    flow_child: bool,
}

/// Um flutuante posto: caixa externa (com margens).
#[derive(Clone, Copy, Debug)]
struct Flt { x0: f32, x1: f32, y0: f32, y1: f32, left: bool }

/// Medidas resolvidas de uma caixa (px CSS).
#[derive(Clone, Copy, Debug, Default)]
struct Dims { m: [f32; 4], mauto: [bool; 4], b: [f32; 4], p: [f32; 4] }
impl Dims {
    fn h_extra(&self) -> f32 { self.m[1] + self.m[3] + self.b[1] + self.b[3] + self.p[1] + self.p[3] }
    fn v_edges(&self) -> f32 { self.b[0] + self.b[2] + self.p[0] + self.p[2] }
    fn h_edges(&self) -> f32 { self.b[1] + self.b[3] + self.p[1] + self.p[3] }
}

/// Resultado de uma caixa: altura da borda (sem margens) e os lugares de fundo/borda (para esticar depois).
#[derive(Clone, Copy, Debug)]
pub struct Boxed { pub w: f32, pub h: f32, bg: usize, bd: usize, bgi: usize, start: usize }

fn link_ok(h: &str) -> bool {
    let l = h.trim().to_ascii_lowercase();
    !l.is_empty() && !l.starts_with('#') && !l.starts_with("javascript:") && !l.starts_with("mailto:") && !l.starts_with("tel:") && !l.starts_with("data:")
}

fn font_of(s: &Style) -> Font {
    match s.family() {
        Family::Mono => Font::Mono,
        Family::Doc => if s.weight >= 600 { Font::DocBold } else { Font::Doc },
        Family::Ui => if s.weight >= 600 { Font::Bold } else if s.weight <= 300 { Font::Light } else { Font::Regular },
    }
}

impl<'a> Ctx<'a> {
    pub fn new(dom: &'a Dom, st: &'a [Option<Style>], m: &'a mut dyn Measure, vp: Viewport, img_size: &'a dyn Fn(&str) -> Option<(f32, f32)>) -> Ctx<'a> {
        Ctx { dom, st, m, vp, img_size, page: Page::default(), intr: alloc::vec![None; dom.nodes.len()], abs: Vec::new(), link: 0, depth: 0, floats: Vec::new(), float_base: 0, flow_child: false }
    }

    fn style(&self, n: usize) -> Option<&'a Style> { self.st.get(n).and_then(|s| s.as_ref()) }

    fn len(&self, l: Len, base: f32, s: &Style) -> f32 { l.resolve(base, s.font_size, self.vp) }

    fn dims(&self, s: &Style, cw: f32) -> Dims {
        let mut d = Dims::default();
        for i in 0..4 {
            match s.margin[i] { Some(l) => d.m[i] = self.len(l, cw, s), None => d.mauto[i] = true }
            d.p[i] = self.len(s.padding[i], cw, s).max(0.0);
            d.b[i] = s.border_w[i].max(0.0);
        }
        d
    }

    /// Largura do conteúdo pedida pelo CSS (convertendo `border-box`), já com min/max.
    fn css_width(&self, s: &Style, cw: f32, d: &Dims) -> Option<f32> {
        let w = s.width.map(|l| self.len(l, cw, s))?;
        let w = if s.border_box { w - d.h_edges() } else { w };
        Some(self.clamp_w(s, w.max(0.0), cw, d))
    }
    fn clamp_w(&self, s: &Style, mut w: f32, cw: f32, d: &Dims) -> f32 {
        let fix = |v: f32| if s.border_box { v - d.h_edges() } else { v };
        if let Some(mx) = s.max_w { w = w.min(fix(self.len(mx, cw, s))); }
        if let Some(mn) = s.min_w { w = w.max(fix(self.len(mn, cw, s))); }
        w.max(0.0)
    }
    fn css_height(&self, s: &Style, ch: Option<f32>, d: &Dims) -> Option<f32> {
        let l = s.height?;
        if l.has_pct() && ch.is_none() { return None; }
        let h = self.len(l, ch.unwrap_or(0.0), s);
        Some(if s.border_box { h - d.v_edges() } else { h }.max(0.0))
    }
    fn clamp_h(&self, s: &Style, mut h: f32, ch: Option<f32>, d: &Dims) -> f32 {
        let fix = |v: f32| if s.border_box { v - d.v_edges() } else { v };
        if let Some(mx) = s.max_h { if !mx.has_pct() || ch.is_some() { h = h.min(fix(self.len(mx, ch.unwrap_or(0.0), s))); } }
        if let Some(mn) = s.min_h { if !mn.has_pct() || ch.is_some() { h = h.max(fix(self.len(mn, ch.unwrap_or(0.0), s))); } }
        h.max(0.0)
    }

    fn shift(&mut self, from: usize, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 { return; }
        for it in &mut self.page.items[from..] { it.shift(dx, dy); }
    }

    // ───────────── tamanhos intrínsecos ─────────────
    /// (mínimo, máximo) do conteúdo + bordas/preenchimento/margens horizontais.
    fn intrinsic(&mut self, n: usize) -> (f32, f32) {
        if let Some(v) = self.intr[n] { return v; }
        if self.depth > MAX_DEPTH { return (0.0, 0.0); }
        self.depth += 1;
        let v = self.intrinsic_calc(n);
        self.depth -= 1;
        self.intr[n] = Some(v);
        v
    }

    fn intrinsic_calc(&mut self, n: usize) -> (f32, f32) {
        let dom = self.dom;
        let s = match &dom.nodes[n].kind {
            NodeKind::Text(t) => {
                let ps = self.style(dom.nodes[n].parent).cloned().unwrap_or_else(Style::initial);
                let t = collapse(t, ps.white_space);
                let f = font_of(&ps);
                let (mut mn, mut mx) = (0.0f32, 0.0f32);
                if matches!(ps.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre) {
                    for line in t.split('\n') { let w = self.m.width(line, ps.font_size, f); mx = mx.max(w); }
                    return (mx, mx);
                }
                for line in t.split('\n') {
                    // sem tirar os espaços das pontas: no meio de uma linha eles separam este texto do vizinho
                    let w = self.m.width(line, ps.font_size, f);
                    mx = mx.max(w);
                    for word in line.split(' ') { if !word.is_empty() { mn = mn.max(self.m.width(word, ps.font_size, f)); } }
                }
                return (mn, mx);
            }
            NodeKind::Element { .. } => match self.style(n) { Some(s) => s, None => return (0.0, 0.0) },
            NodeKind::Document => return (0.0, 0.0),
        };
        if s.is_out_of_flow() { return (0.0, 0.0); }
        let d = self.dims(s, 0.0);
        let extra = d.h_extra().max(0.0);
        if let Some(w) = s.width.filter(|l| !l.has_pct()).map(|l| self.len(l, 0.0, s)) {
            let w = if s.border_box { w - d.h_edges() } else { w }.max(0.0);
            return (w + extra, w + extra);
        }
        let tag = dom.tag(n);
        if let Some((w, _)) = self.replaced_size(n, s, None) { return (w + extra, w + extra); }
        if matches!(tag, "input" | "select" | "textarea") { let w = self.field_width(n, s); return (w + extra, w + extra); }
        let (mut mn, mut mx) = (0.0f32, 0.0f32);
        if s.display.is_flex() && !s.flex_dir_col {
            let mut sum = 0.0;
            let gap = self.len(s.gap_col, 0.0, s);
            let mut k = 0;
            for &c in &dom.nodes[n].children.clone() {
                if self.skip_child(c) { continue; }
                let (a, b) = self.intrinsic(c);
                if s.flex_wrap { mn = mn.max(a); } else { mn += a; }
                sum += b;
                k += 1;
            }
            mx = sum + gap * (k.max(1) - 1) as f32;
            if !s.flex_wrap { mn += gap * (k.max(1) - 1) as f32; }
        } else if s.display == Display::TableRow {
            for &c in &dom.nodes[n].children.clone() { if self.skip_child(c) { continue; } let (a, b) = self.intrinsic(c); mn += a; mx += b; }
        } else {
            // runs de linha somam; blocos competem
            let (mut run_mn, mut run_mx) = (0.0f32, 0.0f32);
            for &c in &dom.nodes[n].children.clone() {
                if self.skip_child(c) { continue; }
                let inline = self.is_inline_level(c);
                let (a, b) = self.intrinsic(c);
                if inline {
                    run_mn = run_mn.max(a);
                    run_mx += b;
                    if dom.tag(c) == "br" { mx = mx.max(run_mx); run_mx = 0.0; }
                } else {
                    mn = mn.max(run_mn).max(a);
                    mx = mx.max(run_mx).max(b);
                    run_mn = 0.0;
                    run_mx = 0.0;
                }
            }
            mn = mn.max(run_mn);
            mx = mx.max(run_mx);
        }
        if s.white_space == WhiteSpace::NoWrap || s.white_space == WhiteSpace::Pre { mn = mx; }
        (mn + extra, mx + extra)
    }

    fn skip_child(&self, c: usize) -> bool {
        match &self.dom.nodes[c].kind {
            NodeKind::Text(t) => t.trim().is_empty() && !self.style(self.dom.nodes[c].parent).is_some_and(|s| matches!(s.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap)),
            NodeKind::Element { .. } => self.style(c).is_none(),
            NodeKind::Document => true,
        }
    }

    fn is_inline_level(&self, c: usize) -> bool {
        match &self.dom.nodes[c].kind {
            NodeKind::Text(_) => true,
            NodeKind::Element { .. } => self.style(c).is_some_and(|s| s.display.is_inline_level() && !s.is_out_of_flow() && s.float == Float::None),
            NodeKind::Document => false,
        }
    }

    /// Imagem, vídeo e afins: tamanho do conteúdo (`None` = não é substituído).
    fn replaced_size(&mut self, n: usize, s: &Style, cw: Option<f32>) -> Option<(f32, f32)> {
        let tag = self.dom.tag(n);
        if !matches!(tag, "img" | "video" | "canvas" | "iframe" | "embed" | "object" | "svg") { return None; }
        let natural = if tag == "img" { self.dom.attr(n, "src").map(str::trim).filter(|s| !s.is_empty()).and_then(|src| (self.img_size)(src)) } else { None };
        let attr = |k: &str| self.dom.attr(n, k).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok());
        // SVG: largura/altura dos atributos ou do viewBox (ícones de 24x24 e afins)
        let vbox = || -> Option<(f32, f32)> { let v: Vec<f32> = self.dom.attr(n, "viewbox")?.split([' ', ',']).filter_map(|x| x.trim().parse().ok()).collect(); (v.len() == 4).then(|| (v[2], v[3])) };
        let (nw, nh) = natural.or_else(|| Some((attr("width")?, attr("height")?))).or_else(|| if tag == "svg" { vbox() } else { None })
            .unwrap_or(match tag { "img" | "svg" => (0.0, 0.0), _ => (300.0, 150.0) });
        let ratio = if nw > 0.0 && nh > 0.0 { nh / nw } else { 0.0 };
        let base = cw.unwrap_or(0.0);
        let w = s.width.filter(|l| cw.is_some() || !l.has_pct()).map(|l| self.len(l, base, s));
        let h = s.height.filter(|l| !l.has_pct()).map(|l| self.len(l, 0.0, s));
        let (mut w, mut h) = match (w, h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * ratio),
            (None, Some(h)) => (if ratio > 0.0 { h / ratio } else { h }, h),
            (None, None) => (nw, nh),
        };
        if let Some(mx) = s.max_w { if cw.is_some() || !mx.has_pct() { let m = self.len(mx, base, s); if w > m { w = m; if ratio > 0.0 && s.height.is_none() { h = w * ratio; } } } }
        // sem rolagem horizontal: nada passa da largura disponível
        if let Some(c) = cw { if w > c && c > 0.0 { w = c; if ratio > 0.0 && s.height.is_none() { h = w * ratio; } } }
        Some((w.max(0.0), h.max(0.0)))
    }

    fn field_width(&mut self, n: usize, s: &Style) -> f32 {
        let tag = self.dom.tag(n);
        let ty = self.dom.attr(n, "type").unwrap_or("text").to_ascii_lowercase();
        match tag {
            "select" => {
                let label = self.select_label(n);
                self.m.width(&label, s.font_size, font_of(s)) + s.font_size * 1.6
            }
            "textarea" => s.font_size * 0.55 * self.dom.attr(n, "cols").and_then(|v| v.parse::<f32>().ok()).unwrap_or(20.0),
            _ => match ty.as_str() {
                "checkbox" | "radio" => 13.0,
                "submit" | "button" | "reset" | "image" => { let v = self.button_label(n, &ty); self.m.width(&v, s.font_size, font_of(s)) }
                _ => s.font_size * 0.55 * self.dom.attr(n, "size").and_then(|v| v.parse::<f32>().ok()).unwrap_or(20.0),
            },
        }
    }
    fn select_label(&self, n: usize) -> String {
        let dom = self.dom;
        let mut first = None;
        let mut st = alloc::vec![n];
        while let Some(x) = st.pop() {
            if dom.tag(x) == "option" {
                if first.is_none() { first = Some(x); }
                if dom.attr(x, "selected").is_some() { first = Some(x); break; }
            }
            for &c in dom.nodes[x].children.iter().rev() { st.push(c); }
        }
        let mut t: String = first.map(|o| dom.text_of(o)).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        t.push_str(" \u{25be}");
        t
    }
    fn button_label(&self, n: usize, ty: &str) -> String {
        let v = self.dom.attr(n, "value").unwrap_or("").trim();
        if !v.is_empty() { return String::from(v); }
        String::from(match ty { "submit" | "image" => "Enviar", "reset" => "Limpar", _ => "OK" })
    }

    // ───────────── caixas de bloco ─────────────
    /// Põe a caixa de `n` com o canto de fora da margem em (x, y). `cw` = largura do bloco que contém. `width`: largura
    /// do conteúdo já decidida (flex/grid/encolher para caber), ou `None` para o normal. `ch`: altura do bloco que contém,
    /// quando é conhecida (percentuais de altura).
    pub fn block(&mut self, n: usize, x: f32, y: f32, cw: f32, width: Option<f32>, ch: Option<f32>) -> Boxed {
        let flow_child = core::mem::replace(&mut self.flow_child, false);
        let Some(s) = self.style(n) else { return Boxed { w: 0.0, h: 0.0, bg: usize::MAX, bd: usize::MAX, bgi: usize::MAX, start: self.page.items.len() } };
        let d = self.dims(s, cw);
        let start = self.page.items.len();
        // largura do conteúdo
        let mut w = match width {
            Some(w) => w,
            None => match self.css_width(s, cw, &d) {
                Some(w) => w,
                None => self.clamp_w(s, (cw - d.h_extra()).max(0.0), cw, &d),
            },
        };
        if let Some((rw, _)) = self.replaced_size(n, s, Some((cw - d.h_extra()).max(0.0))) { if width.is_none() { w = rw; } }
        // margens auto centralizam um bloco de largura definida
        let mut ml = d.m[3];
        if width.is_none() && (d.mauto[1] || d.mauto[3]) {
            let free = (cw - w - d.h_edges() - if d.mauto[3] { 0.0 } else { d.m[3] } - if d.mauto[1] { 0.0 } else { d.m[1] }).max(0.0);
            ml = if d.mauto[3] && d.mauto[1] { free / 2.0 } else if d.mauto[3] { free } else { d.m[3] };
        }
        let bx = x + ml;
        let by = y;
        let cx = bx + d.b[3] + d.p[3];
        let cy = by + d.b[0] + d.p[0];
        // lugares do fundo e da borda (o tamanho só se sabe depois do conteúdo)
        let bg = self.page.items.len();
        self.page.items.push(Item::Nop);
        let bgi = if s.bg_img.is_some() { self.page.items.push(Item::Nop); self.page.items.len() - 1 } else { usize::MAX };
        let bd = self.page.items.len();
        self.page.items.push(Item::Nop);
        let clip_at = self.page.items.len();
        if s.clip { self.page.items.push(Item::Nop); }
        let own_h = self.css_height(s, ch, &d);
        let positioned = s.position != Position::Static;
        if positioned { self.abs.push(Vec::new()); }
        let saved_link = self.link;
        if self.dom.tag(n) == "a" { if let Some(h) = self.dom.attr(n, "href").filter(|h| link_ok(h)) { self.link = self.add_link(h); } }
        // contexto de flutuantes próprio: os de fora não entram e os de dentro ficam (e contam na altura)
        let bfc = !flow_child || s.clip || s.float != Float::None || s.is_out_of_flow() || !matches!(s.display, Display::Block | Display::ListItem);
        let saved_floats = (self.floats.len(), self.float_base);
        if bfc { self.float_base = self.floats.len(); }
        self.depth += 1;
        let mut content_h = if self.depth > MAX_DEPTH { 0.0 } else { self.content(n, s, cx, cy, w, own_h) };
        self.depth -= 1;
        if bfc {
            let fb = self.floats[self.float_base..].iter().map(|f| f.y1).fold(f32::NEG_INFINITY, f32::max);
            if fb > cy { content_h = content_h.max(fb - cy); }
            self.floats.truncate(saved_floats.0);
            self.float_base = saved_floats.1;
        }
        let h = self.clamp_h(s, own_h.unwrap_or(content_h), ch, &d);
        let bw = w + d.h_edges();
        let bh = h + d.v_edges();
        let radius = self.len(s.radius, bw.min(bh), s).min(bw.min(bh) / 2.0).max(0.0);
        if s.bg >> 24 != 0 || s.grad.is_some() {
            self.page.items[bg] = Item::Rect { r: R::new(bx, by, bw, bh), color: s.bg, radius, grad: s.grad };
        }
        if let Some(src) = s.bg_img.as_deref() {
            let img = self.add_image(src, "");
            if img != 0 {
                let area = R::new(bx + d.b[3], by + d.b[0], w + d.p[1] + d.p[3], h + d.p[0] + d.p[2]);
                let bl = |l: Len| BgLen { px: l.px + l.em * s.font_size + l.rem * 16.0 + l.vw * self.vp.w / 100.0 + l.vh * self.vp.h / 100.0, pct: l.pct };
                let size = match s.bg_size { BgSizeSpec::Auto => BgSize::Auto, BgSizeSpec::Cover => BgSize::Cover, BgSizeSpec::Contain => BgSize::Contain, BgSizeSpec::Len(a, b) => BgSize::Len(a.map(bl), b.map(bl)) };
                self.page.items[bgi] = Item::BgImage { r: area, clip: R::new(bx, by, bw, bh), img, size, pos: [bl(s.bg_pos[0]), bl(s.bg_pos[1])], rx: s.bg_repeat.0, ry: s.bg_repeat.1 };
            }
        }
        if d.b.iter().any(|&b| b > 0.0) && s.border_c.iter().zip(d.b.iter()).any(|(c, b)| *b > 0.0 && c >> 24 != 0) {
            self.page.items[bd] = Item::Border { r: R::new(bx, by, bw, bh), w: d.b, c: s.border_c, radius };
        }
        if s.clip {
            self.page.items[clip_at] = Item::PushClip(R::new(bx, by, bw, bh));
            self.page.items.push(Item::PopClip);
        }
        // link que é uma caixa (cartão, logo, botão)
        if self.link != 0 && self.link != saved_link { self.page.items.push(Item::Hit { r: R::new(bx, by, bw, bh), link: self.link }); }
        self.link = saved_link;
        // absolutos dentro desta caixa posicionada
        if positioned {
            let list = self.abs.pop().unwrap_or_default();
            let pad = R::new(bx + d.b[3], by + d.b[0], w + d.p[1] + d.p[3], h + d.p[0] + d.p[2]);
            for (an, sx, sy) in list { self.place_abs(an, pad, sx, sy); }
        }
        if s.position == Position::Relative || s.position == Position::Sticky {
            let dx = s.inset[3].map(|l| self.len(l, cw, s)).or_else(|| s.inset[1].map(|l| -self.len(l, cw, s))).unwrap_or(0.0);
            let dy = s.inset[0].map(|l| self.len(l, ch.unwrap_or(0.0), s)).or_else(|| s.inset[2].map(|l| -self.len(l, ch.unwrap_or(0.0), s))).unwrap_or(0.0);
            if s.position == Position::Relative { self.shift(start, dx, dy); }
        }
        if s.opacity < 0.999 { for it in &mut self.page.items[start..] { it.fade(s.opacity); } }
        if !s.visible { for it in &mut self.page.items[start..] { if !matches!(it, Item::PushClip(_) | Item::PopClip) { *it = Item::Nop; } } }
        Boxed { w: bw, h: bh, bg, bd, bgi, start }
    }

    fn add_link(&mut self, h: &str) -> u32 {
        let h = h.trim();
        if let Some(i) = self.page.links.iter().position(|l| l == h) { return i as u32 + 1; }
        if self.page.links.len() >= 20_000 { return 0; }
        self.page.links.push(String::from(h));
        self.page.links.len() as u32
    }

    /// Estica a caixa (fundo/borda) até a altura `h` da borda (flex/grid com `stretch`).
    fn stretch(&mut self, b: &Boxed, h: f32) {
        for i in [b.bg, b.bd] {
            if let Some(Item::Rect { r, .. } | Item::Border { r, .. }) = self.page.items.get_mut(i) { r.h = h; }
        }
        if let Some(Item::BgImage { r, clip, .. }) = self.page.items.get_mut(b.bgi) { r.h += h - clip.h; clip.h = h; }
    }

    /// Conteúdo de uma caixa de bloco; devolve a altura usada.
    fn content(&mut self, n: usize, s: &Style, x: f32, y: f32, w: f32, h: Option<f32>) -> f32 {
        let tag = self.dom.tag(n);
        if let Some((_, rh)) = self.replaced_size(n, s, Some(w)) {
            if tag == "img" {
                if let Some(src) = self.dom.attr(n, "src").map(str::trim).filter(|s| !s.is_empty() && !s.to_ascii_lowercase().starts_with("data:")) {
                    let img = self.add_image(src, self.dom.attr(n, "alt").unwrap_or(""));
                    if img != 0 { self.page.items.push(Item::Image { r: R::new(x, y, w, rh), img, link: self.link }); }
                }
            } else if matches!(tag, "video" | "embed") {
                self.page.items.push(Item::Rect { r: R::new(x, y, w, rh), color: 0xff20_2024, radius: 0.0, grad: None });
            }
            return rh;
        }
        if matches!(tag, "input" | "select" | "textarea") {
            // conteúdo do campo centralizado na altura pedida pelo CSS (como nos navegadores)
            let line = s.line_px().max(s.font_size * 1.2);
            let dy = h.map_or(0.0, |hh| ((hh - line) / 2.0).max(0.0));
            let used = self.field_content(n, s, x, y + dy, w);
            return used + dy;
        }
        if s.display.is_flex() { return self.flex(n, s, x, y, w, h); }
        if s.display.is_grid() { return self.grid(n, s, x, y, w); }
        if s.display == Display::TableRow { return self.table_row(n, s, x, y, w); }
        let used = self.flow(n, s, x, y, w, h);
        if s.display == Display::ListItem && s.list != ListStyle::None { self.marker(n, s, x, y); }
        if tag == "button" && self.page.items.len() > 0 {
            // botão: rótulo centralizado como num navegador
            self.register_button(n, x, y, w, used);
        }
        used
    }

    fn marker(&mut self, n: usize, s: &Style, x: f32, y: f32) {
        let text = match s.list {
            ListStyle::Decimal => { let k = self.dom.element_siblings(n).filter(|&c| self.dom.tag(c) == "li").position(|c| c == n).unwrap_or(0) + 1; alloc::format!("{}.", k) }
            ListStyle::Circle => String::from("\u{25e6}"), ListStyle::Square => String::from("\u{25aa}"), _ => String::from("\u{2022}"),
        };
        let f = font_of(s);
        let tw = self.m.width(&text, s.font_size, f);
        let top = y + (s.line_px() - s.font_size * 1.2).max(0.0) / 2.0;
        self.page.items.push(Item::Text { x: x - tw - s.font_size * 0.4, y: top, size: s.font_size, font: f, color: s.color, text, underline: false, strike: false, link: 0, w: tw });
    }

    /// Fluxo normal: blocos empilhados e linhas de texto. Devolve a altura.
    fn flow(&mut self, n: usize, s: &Style, x: f32, y: f32, w: f32, h: Option<f32>) -> f32 {
        let children = self.dom.nodes[n].children.clone();
        let mut cy = y;
        let mut prev_mb = 0.0f32;
        let mut first_block = true;
        let mut run: Vec<usize> = Vec::new();
        let mut i = 0;
        while i <= children.len() {
            let c = children.get(i).copied();
            let is_inline = c.is_some_and(|c| self.is_inline_level(c));
            // flutuantes entram no trecho de linha: são postos na linha em que aparecem e o texto contorna
            let is_float = c.is_some_and(|c| self.style(c).is_some_and(|cs| cs.float != Float::None && !cs.is_out_of_flow()));
            if let Some(c) = c { if is_inline || is_float { run.push(c); i += 1; continue; } }
            // fecha o trecho de linha pendente
            if !run.is_empty() && run.iter().any(|&r| !self.skip_child(r)) {
                let only_floats = run.iter().all(|&r| self.skip_child(r) || self.style(r).is_some_and(|cs| cs.float != Float::None));
                let at = cy + prev_mb.max(0.0);
                let h = self.inline_run(&run, s, x, at, w);
                // só flutuantes: não ocupam altura nem consomem a margem do bloco anterior
                if !only_floats || h > 0.0 { cy = at + h; prev_mb = 0.0; first_block = false; }
            }
            run.clear();
            let Some(c) = c else { break };
            i += 1;
            let Some(cs) = self.style(c) else { continue };
            if cs.is_out_of_flow() {
                if let Some(list) = self.abs.last_mut() { list.push((c, x, cy + prev_mb)); }
                else { self.abs_root(c, x, cy + prev_mb); }
                continue;
            }
            if cs.display == Display::Contents {
                // os filhos entram no lugar dele
                let hh = self.flow(c, cs, x, cy + prev_mb, w, h);
                cy += prev_mb + hh;
                prev_mb = 0.0;
                continue;
            }
            let d = self.dims(cs, w);
            let mt = d.m[0];
            // margens verticais vizinhas se juntam (a maior vale; negativas somam)
            let gap = if first_block { mt } else if prev_mb >= 0.0 && mt >= 0.0 { prev_mb.max(mt) } else if prev_mb < 0.0 && mt < 0.0 { prev_mb.min(mt) } else { prev_mb + mt };
            cy += gap;
            // `clear`: desce até depois dos flutuantes daquele lado
            if cs.clear != 0 { let cl = self.clear_y(cs.clear); if cl > cy { cy = cl; } }
            // quem cria contexto próprio (overflow, tabela, flex, grid) fica ao lado dos flutuantes, não por baixo
            let own_ctx = cs.clip || !matches!(cs.display, Display::Block | Display::ListItem);
            let (bx, bwc) = if own_ctx && self.floats.len() > self.float_base { self.band(x, w, cy, 1.0) } else { (x, w) };
            let (bw_opt, table) = if cs.display == Display::Table && cs.width.is_none() {
                let (mn, mx) = self.intrinsic(c);
                (Some((mx - d.h_extra()).min(bwc - d.h_extra()).max(mn - d.h_extra()).max(0.0)), true)
            } else { (None, false) };
            // a altura definida do pai vale para os percentuais dos filhos (`html, body { height: 100% }`)
            self.flow_child = true;
            let b = self.block(c, bx, cy, bwc, bw_opt, h);
            let _ = table;
            cy += b.h;
            prev_mb = d.m[2];
            first_block = false;
        }
        cy += prev_mb.max(0.0);
        cy - y
    }

    // ───────────── flutuantes ─────────────
    /// Largura livre numa faixa `[y, y + h)` do bloco `[x, x + w)`: (x da esquerda livre, largura livre).
    fn band(&self, x: f32, w: f32, y: f32, h: f32) -> (f32, f32) {
        let (mut l, mut r) = (x, x + w);
        for f in &self.floats[self.float_base..] {
            if f.y0 < y + h - 0.01 && f.y1 > y + 0.01 {
                if f.left { l = l.max(f.x1); } else { r = r.min(f.x0); }
            }
        }
        (l, (r - l).max(0.0))
    }
    /// Onde acaba o primeiro flutuante que aperta a faixa (para descer até ali).
    fn floats_below(&self, y: f32, h: f32, x: f32, w: f32) -> Option<f32> {
        self.floats[self.float_base..].iter()
            .filter(|f| f.y0 < y + h - 0.01 && f.y1 > y + 0.01 && if f.left { f.x1 > x + 0.01 } else { f.x0 < x + w - 0.01 })
            .map(|f| f.y1).fold(None, |a: Option<f32>, b| Some(a.map_or(b, |a| a.min(b))))
    }
    /// Fim dos flutuantes do lado pedido (1 esquerda, 2 direita, 3 os dois).
    fn clear_y(&self, side: u8) -> f32 {
        self.floats[self.float_base..].iter().filter(|f| if f.left { side & 1 != 0 } else { side & 2 != 0 }).map(|f| f.y1).fold(f32::NEG_INFINITY, f32::max)
    }
    /// Largura do conteúdo e largura externa de um flutuante (a do CSS ou a que o conteúdo pede, até `w`).
    fn float_width(&mut self, f: usize, w: f32) -> (f32, f32) {
        let Some(fs) = self.style(f) else { return (0.0, 0.0) };
        let d = self.dims(fs, w);
        let cw = match self.css_width(fs, w, &d) { Some(cw) => cw, None => { let (mn, mx) = self.intrinsic(f); (mx - d.h_extra()).min(w - d.h_extra()).max(mn - d.h_extra()).max(0.0) } };
        (cw, cw + d.h_extra())
    }
    /// Põe um flutuante do bloco `[x, x + w)` a partir da altura `y`: no lado dele, o mais alto que couber (nunca acima
    /// de um flutuante anterior), descendo enquanto os outros não deixam espaço.
    fn place_float(&mut self, f: usize, x: f32, w: f32, y: f32) {
        let Some(fs) = self.style(f) else { return };
        let left = fs.float != Float::Right;
        let d = self.dims(fs, w);
        let (cw, outer) = self.float_width(f, w);
        let mut y = y;
        if fs.clear != 0 { y = y.max(self.clear_y(fs.clear)); }
        if let Some(last) = self.floats[self.float_base..].last() { y = y.max(last.y0); }
        // layout na origem (a altura não depende do lugar), depois desloca
        let start = self.page.items.len();
        self.flow_child = false;
        let b = self.block(f, 0.0, 0.0, w, Some(cw), None);
        let oh = (b.h + d.m[0] + d.m[2]).max(0.0);
        let mut px = x;
        for _ in 0..256 {
            let (l, aw) = self.band(x, w, y, oh.max(0.01));
            px = if left { l } else { l + aw - outer };
            if aw + 0.5 >= outer || aw + 0.5 >= w { break; }
            match self.floats_below(y, oh.max(0.01), x, w) { Some(ny) if ny > y => y = ny, _ => { px = if left { x } else { x + w - outer }; break; } }
        }
        self.shift(start, px, y + d.m[0]);
        self.floats.push(Flt { x0: px, x1: px + outer, y0: y, y1: y + oh, left });
    }

    // ───────────── linhas de texto ─────────────
    fn inline_run(&mut self, nodes: &[usize], parent: &Style, x: f32, y: f32, w: f32) -> f32 {
        let mut items: Vec<Inl> = Vec::new();
        for &c in nodes { self.flatten(c, &mut items, 0); }
        self.lines(&items, parent, x, y, w)
    }

    /// Junta os pedaços de linha: palavras com o estilo de cada uma, caixas atômicas e quebras.
    fn flatten(&mut self, n: usize, out: &mut Vec<Inl>, deco: u32) {
        let dom = self.dom;
        match &dom.nodes[n].kind {
            NodeKind::Text(t) => {
                let p = dom.nodes[n].parent;
                let Some(ps) = self.style(p) else { return };
                if !ps.visible { return; }
                let mut text = collapse(t, ps.white_space);
                match ps.transform { 1 => text = text.to_uppercase(), 2 => text = text.to_lowercase(), 3 => text = capitalize(&text), _ => {} }
                out.push(Inl::Text { text, style: p, link: self.link, deco });
            }
            NodeKind::Element { .. } => {
                let Some(s) = self.style(n) else { return };
                if s.is_out_of_flow() {
                    if let Some(list) = self.abs.last_mut() { list.push((n, 0.0, f32::NAN)); } else { self.abs_root(n, 0.0, f32::NAN); }
                    return;
                }
                if s.float != Float::None { out.push(Inl::Float { node: n }); return; }
                let tag = dom.tag(n);
                if tag == "br" { out.push(Inl::Break); return; }
                if s.display == Display::Inline && !matches!(tag, "img" | "input" | "select" | "textarea" | "button" | "video" | "canvas" | "iframe") {
                    let saved = self.link;
                    if tag == "a" { if let Some(h) = dom.attr(n, "href").filter(|h| link_ok(h)) { self.link = self.add_link(h); } }
                    let d = self.dims(s, 0.0);
                    let decorated = s.bg >> 24 != 0 || d.b.iter().any(|&b| b > 0.0);
                    let my = if decorated { n as u32 + 1 } else { deco };
                    let lead = d.m[3] + d.b[3] + d.p[3];
                    if lead > 0.0 || decorated { out.push(Inl::Open { node: n, space: lead }); }
                    // elementos de linha aninhados sem fim (`<b><b><b>...`) não estouram a pilha
                    if self.depth < MAX_DEPTH * 2 {
                        self.depth += 1;
                        for &c in &dom.nodes[n].children.clone() { self.flatten(c, out, my); }
                        self.depth -= 1;
                    }
                    let trail = d.m[1] + d.b[1] + d.p[1];
                    if trail > 0.0 || decorated { out.push(Inl::Close { node: n, space: trail }); }
                    self.link = saved;
                    return;
                }
                out.push(Inl::Atomic { node: n, link: self.link });
            }
            NodeKind::Document => {}
        }
    }

    fn lines(&mut self, items: &[Inl], parent: &Style, x: f32, y: f32, w: f32) -> f32 {
        // 1. pedaços medidos
        let mut frags: Vec<Frag> = Vec::new();
        for it in items {
            match it {
                Inl::Text { text, style, link, deco } => {
                    let s = self.style(*style).unwrap();
                    let f = font_of(s);
                    let pre = matches!(s.white_space, WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::PreLine);
                    let nowrap = matches!(s.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre);
                    let space_w = self.m.width(" ", s.font_size, f);
                    let mut first_line = true;
                    for line in text.split('\n') {
                        if !first_line { frags.push(Frag::Break); }
                        first_line = false;
                        if nowrap {
                            let t = String::from(line);
                            if t.is_empty() { continue; }
                            let tw = self.m.width(&t, s.font_size, f);
                            frags.push(Frag::Word { text: t, w: tw, space_after: false, sw: space_w, style: *style, link: *link, deco: *deco });
                            continue;
                        }
                        let parts: Vec<&str> = line.split(' ').collect();
                        let last = parts.len() - 1;
                        for (k, word) in parts.iter().enumerate() {
                            if word.is_empty() {
                                // espaço antes (início) ou espaço duplo preservado
                                if k == 0 && last > 0 { frags.push(Frag::Space { w: space_w, style: *style }); }
                                else if pre && k < last { frags.push(Frag::Space { w: space_w, style: *style }); }
                                continue;
                            }
                            let tw = self.m.width(word, s.font_size, f);
                            frags.push(Frag::Word { text: String::from(*word), w: tw, space_after: k < last, sw: space_w, style: *style, link: *link, deco: *deco });
                        }
                    }
                }
                Inl::Break => frags.push(Frag::Break),
                Inl::Float { node } => frags.push(Frag::Float { node: *node }),
                Inl::Open { node, space } => frags.push(Frag::Edge { node: *node, w: *space, open: true }),
                Inl::Close { node, space } => frags.push(Frag::Edge { node: *node, w: *space, open: false }),
                Inl::Atomic { node, link } => {
                    let s = self.style(*node).unwrap();
                    let d = self.dims(s, w);
                    // bloco dentro de um elemento de linha (`<a href><div class=card>`): ocupa a linha inteira
                    let block_level = !s.display.is_inline_level() && self.replaced_size(*node, s, None).is_none() && !matches!(self.dom.tag(*node), "input" | "select" | "textarea");
                    let cw = match self.css_width(s, w, &d) {
                        Some(cw) => cw,
                        None if block_level => (w - d.h_extra()).max(0.0),
                        None => {
                            let (mn, mx) = self.intrinsic(*node);
                            (mx - d.h_extra()).min(w - d.h_extra()).max(mn - d.h_extra()).max(0.0)
                        }
                    };
                    let outer_w = cw + d.h_extra();
                    if block_level { frags.push(Frag::BlockBreak); }
                    frags.push(Frag::Atom { node: *node, w: outer_w, cw, link: *link });
                    if block_level { frags.push(Frag::BlockBreak); }
                }
            }
        }
        // 2 e 3. uma linha de cada vez: a largura livre depende da altura (flutuantes ao lado), então cada linha é
        // quebrada já sabendo onde fica
        let wrap = !matches!(parent.white_space, WhiteSpace::NoWrap | WhiteSpace::Pre);
        let strut = parent.line_px();
        let mut cy = y;
        let mut k = 0usize;
        let mut first = true;
        let mut need_line = true;
        let mut deferred: Vec<usize> = Vec::new();
        let mut guard = 0u32;
        while need_line || k < frags.len() {
            guard += 1;
            if guard > 400_000 { break; }
            for f in core::mem::take(&mut deferred) { self.place_float(f, x, w, cy); }
            let (mut lx, mut lw) = self.band(x, w, cy, strut);
            let mut line: Vec<usize> = Vec::new();
            let mut lwu = 0.0f32;
            let mut pending_space = 0.0f32;
            let mut ended_by_break = false;
            let mut descend: Option<f32> = None;
            while k < frags.len() {
                match &frags[k] {
                    Frag::Break => { k += 1; ended_by_break = true; break; }
                    Frag::BlockBreak => { k += 1; if !line.is_empty() { break; } continue; }
                    Frag::Float { node } => {
                        let node = *node;
                        k += 1;
                        let (_, ow) = self.float_width(node, w);
                        // cabe nesta linha: vai para o topo dela; senão, para a próxima
                        if line.is_empty() || lwu + pending_space + ow <= lw + 0.5 {
                            self.place_float(node, x, w, cy);
                            let b = self.band(x, w, cy, strut);
                            lx = b.0;
                            lw = b.1;
                        } else { deferred.push(node); }
                        continue;
                    }
                    _ => {}
                }
                let fw = match &frags[k] { Frag::Word { w, .. } | Frag::Atom { w, .. } | Frag::Space { w, .. } | Frag::Edge { w, .. } => *w, _ => 0.0 };
                let line_empty = line.is_empty();
                if matches!(frags[k], Frag::Space { .. }) && line_empty { k += 1; continue; }
                // nada cabe ao lado dos flutuantes: a linha desce até onde eles acabam
                if line_empty && fw > lw + 0.5 && lw + 0.5 < w && !matches!(frags[k], Frag::Edge { .. }) {
                    if let Some(ny) = self.floats_below(cy, strut, x, w).filter(|ny| *ny > cy) { descend = Some(ny); break; }
                }
                let wrap_here = wrap && !line_empty && lwu + pending_space + fw > lw + 0.5 && !matches!(frags[k], Frag::Edge { open: false, .. });
                if wrap_here { break; }
                // palavra maior que a linha inteira: quebra por letra
                if wrap && line_empty && fw > lw + 0.5 {
                    if let Frag::Word { text, style, link, deco, sw, space_after, .. } = frags[k].clone() {
                        let s = self.style(style).unwrap();
                        let f = font_of(s);
                        let mut cut = String::new();
                        let chars: Vec<char> = text.chars().collect();
                        let mut j = 0;
                        while j < chars.len() {
                            let mut next = cut.clone();
                            next.push(chars[j]);
                            if !cut.is_empty() && self.m.width(&next, s.font_size, f) > lw { break; }
                            cut = next;
                            j += 1;
                        }
                        let rest: String = chars[j..].iter().collect();
                        let cw = self.m.width(&cut, s.font_size, f);
                        frags[k] = Frag::Word { text: cut, w: cw, space_after: false, sw, style, link, deco };
                        if !rest.is_empty() {
                            let rw = self.m.width(&rest, s.font_size, f);
                            frags.insert(k + 1, Frag::Word { text: rest, w: rw, space_after, sw, style, link, deco });
                        }
                        line.push(k);
                        k += 1;
                        break;
                    }
                }
                lwu += pending_space + fw;
                pending_space = match &frags[k] { Frag::Word { space_after: true, sw, .. } => *sw, _ => 0.0 };
                line.push(k);
                k += 1;
            }
            if let Some(ny) = descend { cy = ny; continue; }
            need_line = ended_by_break;
            if line.is_empty() {
                // linha vazia (quebra seguida): ocupa uma altura de linha, a não ser que seja a única
                let only = first && k >= frags.len() && !need_line;
                if !only { cy += strut; }
                first = false;
                continue;
            }
            first = false;
            // altura e linha de base
            let (mut above, mut below) = (0.0f32, 0.0f32);
            let pb = (strut - parent.font_size * 1.2).max(0.0) / 2.0 + parent.font_size * 0.95;
            above = above.max(pb);
            below = below.max(strut - pb);
            // caixas atômicas: layout uma vez na origem; depois só são deslocadas para o lugar
            let mut atom_boxes: Vec<(usize, f32, usize, usize)> = Vec::new(); // (frag, altura externa, inicio, fim)
            for &fi in &line {
                match &frags[fi] {
                    Frag::Word { style, .. } | Frag::Space { style, .. } => {
                        let s = self.style(*style).unwrap();
                        let lh = s.line_px();
                        let b = (lh - s.font_size * 1.2) / 2.0 + s.font_size * 0.95;
                        above = above.max(b);
                        below = below.max(lh - b);
                    }
                    Frag::Atom { node, cw, link, .. } => {
                        let (node, cw, link) = (*node, *cw, *link);
                        let s = self.style(node).unwrap();
                        let d = self.dims(s, w);
                        let start = self.page.items.len();
                        let saved = self.link;
                        self.link = link;
                        let b = self.block(node, 0.0, 0.0, w, Some(cw), None);
                        // caixa dentro de um link (botão, cartão, logo): a caixa inteira é tocável
                        if link != 0 { self.page.items.push(Item::Hit { r: R::new(d.m[3], 0.0, b.w, b.h), link }); }
                        self.link = saved;
                        let h = b.h + d.m[0] + d.m[2];
                        if s.vertical_middle { above = above.max(h / 2.0 + parent.font_size * 0.3); below = below.max(h / 2.0 - parent.font_size * 0.3); }
                        else { above = above.max(h); }
                        atom_boxes.push((fi, h, start, self.page.items.len()));
                    }
                    _ => {}
                }
            }
            let line_h = above + below;
            let base = cy + above;
            // largura usada para alinhar (sem o espaço do fim)
            let mut used = 0.0f32;
            let mut space = 0.0f32;
            for &fi in &line {
                match &frags[fi] {
                    Frag::Word { w, space_after, sw, .. } => { used += space + w; space = if *space_after { *sw } else { 0.0 }; }
                    Frag::Atom { w, .. } | Frag::Space { w, .. } | Frag::Edge { w, .. } => { used += space + w; space = 0.0; }
                    Frag::Break | Frag::BlockBreak | Frag::Float { .. } => {}
                }
            }
            let off = match parent.align { TextAlign::Left => 0.0, TextAlign::Center => ((lw - used) / 2.0).max(0.0), TextAlign::Right => (lw - used).max(0.0) };
            let mut cx = lx + off;
            let mut space = 0.0f32;
            // decorações de elementos inline (fundo/borda) por linha
            let deco_at = self.page.items.len();
            let mut spans: Vec<(usize, f32, f32)> = Vec::new();
            let mut open_nodes: Vec<(usize, f32)> = Vec::new();
            for &fi in &line {
                match frags[fi].clone() {
                    Frag::Word { text, w: ww, space_after, sw, style, link, deco, .. } => {
                        let s = self.style(style).unwrap();
                        let f = font_of(s);
                        let tx = cx + space;
                        let top = base - s.font_size * 0.95;
                        // junta com o texto anterior do mesmo estilo na mesma linha
                        let merged = match self.page.items.last_mut() {
                            Some(Item::Text { x: px, y: py, size, font, color, text: t, underline, strike, link: l, w: tw })
                                if *size == s.font_size && *font == f && *color == s.color && *underline == s.underline && *strike == s.strike && *l == link && (*py - top).abs() < 0.01 && (*px + *tw + space - tx).abs() < 0.5 && space >= 0.0 => {
                                if space > 0.0 { t.push(' '); }
                                t.push_str(&text);
                                *tw = tx + ww - *px;
                                true
                            }
                            _ => false,
                        };
                        if !merged { self.page.items.push(Item::Text { x: tx, y: top, size: s.font_size, font: f, color: s.color, text, underline: s.underline, strike: s.strike, link, w: ww }); }
                        if deco != 0 { if let Some(sp) = spans.iter_mut().find(|sp| sp.0 == deco as usize - 1) { sp.2 = tx + ww; } }
                        cx = tx + ww;
                        space = if space_after { sw } else { 0.0 };
                    }
                    Frag::Space { w: sw, .. } => { cx += space + sw; space = 0.0; }
                    Frag::Edge { node, w: ew, open } => {
                        cx += space;
                        space = 0.0;
                        if open {
                            let d = self.dims(self.style(node).unwrap(), 0.0);
                            open_nodes.push((node, cx + d.m[3]));
                            spans.push((node, cx + d.m[3], cx + ew));
                        } else {
                            let d = self.dims(self.style(node).unwrap(), 0.0);
                            if let Some(sp) = spans.iter_mut().find(|sp| sp.0 == node) { sp.2 = cx + ew - d.m[1]; }
                            open_nodes.retain(|o| o.0 != node);
                        }
                        cx += ew;
                    }
                    Frag::Atom { node, w: aw, .. } => {
                        cx += space;
                        space = 0.0;
                        if let Some(&(_, h, a, b)) = atom_boxes.iter().find(|a| a.0 == fi) {
                            let s = self.style(node).unwrap();
                            let d = self.dims(s, w);
                            let top = if s.vertical_middle { base - parent.font_size * 0.3 - h / 2.0 } else { base - h };
                            for it in &mut self.page.items[a..b] { it.shift(cx, top + d.m[0]); }
                        }
                        cx += aw;
                    }
                    Frag::Break | Frag::BlockBreak | Frag::Float { .. } => {}
                }
            }
            // elementos que continuam na próxima linha: o fundo vai até o fim desta
            for (node, _) in open_nodes { if let Some(sp) = spans.iter_mut().find(|sp| sp.0 == node) { sp.2 = sp.2.max(cx); } }
            if !spans.is_empty() {
                let mut decos = Vec::new();
                for (node, x0, x1) in spans {
                    let s = self.style(node).unwrap();
                    let d = self.dims(s, 0.0);
                    let top = base - s.font_size * 0.95 - d.p[0] - d.b[0];
                    let h = s.font_size * 1.2 + d.p[0] + d.p[2] + d.b[0] + d.b[2];
                    let r = R::new(x0, top, (x1 - x0).max(0.0), h);
                    let radius = self.len(s.radius, r.w.min(r.h), s).min(r.h / 2.0);
                    if s.bg >> 24 != 0 { decos.push(Item::Rect { r, color: s.bg, radius, grad: s.grad }); }
                    if d.b.iter().any(|&b| b > 0.0) { decos.push(Item::Border { r, w: d.b, c: s.border_c, radius }); }
                }
                let tail: Vec<Item> = self.page.items.drain(deco_at..).collect();
                self.page.items.extend(decos);
                self.page.items.extend(tail);
            }
            cy += line_h;
        }
        for f in deferred { self.place_float(f, x, w, cy); }
        cy - y
    }

    // ───────────── campos de formulário ─────────────
    fn field_content(&mut self, n: usize, s: &Style, x: f32, y: f32, w: f32) -> f32 {
        let dom = self.dom;
        let tag = dom.tag(n);
        let ty = dom.attr(n, "type").unwrap_or(if tag == "button" { "submit" } else { "text" }).trim().to_ascii_lowercase();
        let line = s.line_px().max(s.font_size * 1.2);
        let node = dom.attr(n, "data-njs").and_then(|v| v.parse().ok()).unwrap_or(0u32);
        let name = String::from(dom.attr(n, "name").unwrap_or("").trim());
        match tag {
            "textarea" => {
                let rows = dom.attr(n, "rows").and_then(|v| v.parse::<f32>().ok()).unwrap_or(2.0).clamp(1.0, 40.0);
                let h = line * rows;
                let value = dom.text_of(n);
                self.push_field(FieldKind::Text, name, value, dom.attr(n, "placeholder").unwrap_or("").trim().into(), node, R::new(x, y, w, h), s);
                h
            }
            "select" => {
                let label = self.select_label(n);
                let f = font_of(s);
                self.page.items.push(Item::Text { x, y: y + (line - s.font_size * 1.2) / 2.0, size: s.font_size, font: f, color: s.color, text: label, underline: false, strike: false, link: 0, w });
                line
            }
            _ => match ty.as_str() {
                "checkbox" | "radio" => {
                    let checked = dom.attr(n, "checked").is_some();
                    let r = R::new(x, y, 13.0, 13.0);
                    self.page.items.push(Item::Rect { r, color: 0xffff_ffff, radius: if ty == "radio" { 6.5 } else { 2.0 }, grad: None });
                    self.page.items.push(Item::Border { r, w: [1.0; 4], c: [0xff76_7676; 4], radius: if ty == "radio" { 6.5 } else { 2.0 } });
                    if checked { self.page.items.push(Item::Rect { r: R::new(x + 3.0, y + 3.0, 7.0, 7.0), color: 0xff1a_73e8, radius: if ty == "radio" { 3.5 } else { 1.0 }, grad: None }); }
                    13.0
                }
                "submit" | "image" | "button" | "reset" => {
                    let label = self.button_label(n, &ty);
                    let f = font_of(s);
                    let tw = self.m.width(&label, s.font_size, f);
                    self.page.items.push(Item::Text { x: x + ((w - tw) / 2.0).max(0.0), y: y + (line - s.font_size * 1.2) / 2.0, size: s.font_size, font: f, color: s.color, text: label.clone(), underline: false, strike: false, link: 0, w: tw });
                    let kind = if ty == "submit" || ty == "image" { Some(FieldKind::Submit) } else if node != 0 { Some(FieldKind::Button) } else { None };
                    if let Some(k) = kind { self.push_field_hit(k, name, label, node, R::new(x, y, w, line)); }
                    line
                }
                "text" | "search" | "email" | "url" | "tel" | "number" | "" => {
                    let value = String::from(dom.attr(n, "value").unwrap_or(""));
                    self.push_field(FieldKind::Text, name, value, dom.attr(n, "placeholder").unwrap_or("").trim().into(), node, R::new(x, y, w, line), s);
                    line
                }
                _ => {
                    // senha, data, cor...: só o espaço (sem digitação nesta versão)
                    let ph = dom.attr(n, "placeholder").unwrap_or("").trim();
                    if !ph.is_empty() { let f = font_of(s); self.page.items.push(Item::Text { x, y: y + (line - s.font_size * 1.2) / 2.0, size: s.font_size, font: f, color: 0xff75_7575, text: ph.into(), underline: false, strike: false, link: 0, w }); }
                    line
                }
            },
        }
    }

    fn push_field(&mut self, kind: FieldKind, name: String, value: String, placeholder: String, node: u32, r: R, s: &Style) {
        if self.page.fields.len() >= 256 { return; }
        self.page.fields.push(WebField { kind, name, value, placeholder, node });
        self.page.items.push(Item::Field { r, field: self.page.fields.len() as u32 - 1, size: s.font_size, color: s.color });
    }
    fn push_field_hit(&mut self, kind: FieldKind, name: String, value: String, node: u32, r: R) {
        if self.page.fields.len() >= 256 { return; }
        self.page.fields.push(WebField { kind, name, value, placeholder: String::new(), node });
        self.page.items.push(Item::Field { r, field: self.page.fields.len() as u32 - 1, size: 0.0, color: 0 });
    }

    /// `<button>`: o conteúdo já foi desenhado; registra o campo (envio ou script) sobre a caixa.
    fn register_button(&mut self, n: usize, x: f32, y: f32, w: f32, h: f32) {
        let dom = self.dom;
        let ty = dom.attr(n, "type").unwrap_or("submit").trim().to_ascii_lowercase();
        let node = dom.attr(n, "data-njs").and_then(|v| v.parse().ok()).unwrap_or(0u32);
        let kind = if ty == "submit" { Some(FieldKind::Submit) } else if node != 0 { Some(FieldKind::Button) } else { None };
        let label: String = dom.text_of(n).split_whitespace().collect::<Vec<_>>().join(" ");
        let label = if label.is_empty() { self.button_label(n, &ty) } else { label };
        if let Some(k) = kind { self.push_field_hit(k, String::from(dom.attr(n, "name").unwrap_or("").trim()), label, node, R::new(x, y, w, h.max(1.0))); }
    }

    fn add_image(&mut self, src: &str, alt: &str) -> u32 {
        if let Some(i) = self.page.images.iter().position(|m| m.src == src) { return i as u32 + 1; }
        if self.page.images.len() >= 4000 { return 0; }
        self.page.images.push(WebImage { src: String::from(src), alt: String::from(alt.trim()) });
        self.page.images.len() as u32
    }

    // ───────────── flex ─────────────
    fn flex_items(&mut self, n: usize) -> Vec<usize> {
        let mut v: Vec<usize> = Vec::new();
        for &c in &self.dom.nodes[n].children.clone() {
            if self.skip_child(c) { continue; }
            if let Some(cs) = self.style(c) {
                if cs.is_out_of_flow() { if let Some(list) = self.abs.last_mut() { list.push((c, f32::NAN, f32::NAN)); } else { self.abs_root(c, 0.0, f32::NAN); } continue; }
                if cs.display == Display::Contents { v.extend(self.flex_items(c)); continue; }
            }
            v.push(c);
        }
        v.sort_by_key(|&c| self.style(c).map_or(0, |s| s.order));
        v
    }

    fn flex(&mut self, n: usize, s: &Style, x: f32, y: f32, w: f32, h: Option<f32>) -> f32 {
        let items = self.flex_items(n);
        if s.flex_dir_col { return self.flex_col(&items, s, x, y, w, h); }
        let gap = self.len(s.gap_col, w, s);
        let rgap = self.len(s.gap_row, h.unwrap_or(0.0), s);
        // tamanho hipotético de cada item
        struct It { n: usize, base: f32, min: f32, max: f32, extra: f32, grow: f32, shrink: f32, size: f32, d: Dims, text: bool }
        let mut its: Vec<It> = Vec::new();
        for &c in &items {
            if let NodeKind::Text(_) = self.dom.nodes[c].kind {
                let (mn, mx) = self.intrinsic(c);
                its.push(It { n: c, base: mx.min(w), min: mn.min(w), max: f32::INFINITY, extra: 0.0, grow: 0.0, shrink: 1.0, size: 0.0, d: Dims::default(), text: true });
                continue;
            }
            let Some(cs) = self.style(c) else { continue };
            let d = self.dims(cs, w);
            let extra = d.h_extra();
            let fix = |v: f32| if cs.border_box { v - d.h_edges() } else { v };
            let base = match cs.basis {
                Some(b) if !(b.has_pct() && w <= 0.0) => fix(self.len(b, w, cs)),
                _ => match self.css_width(cs, w, &d) { Some(cw) => cw, None => { let (_, mx) = self.intrinsic(c); (mx - extra).max(0.0) } },
            };
            let auto_min = if cs.clip { 0.0 } else { let (mn, _) = self.intrinsic(c); (mn - extra).max(0.0).min(self.css_width(cs, w, &d).unwrap_or(f32::INFINITY)) };
            let min = cs.min_w.map(|l| fix(self.len(l, w, cs))).unwrap_or(auto_min).max(0.0);
            let max = cs.max_w.map(|l| fix(self.len(l, w, cs))).unwrap_or(f32::INFINITY);
            its.push(It { n: c, base: base.max(0.0), min, max, extra, grow: cs.grow, shrink: cs.shrink, size: 0.0, d, text: false });
        }
        // linhas
        let mut lines: Vec<(usize, usize)> = Vec::new();
        let mut st = 0;
        let mut used = 0.0;
        for (i, it) in its.iter().enumerate() {
            let outer = it.base.clamp(it.min, it.max.max(it.min)) + it.extra;
            if s.flex_wrap && i > st && used + gap + outer > w + 0.01 { lines.push((st, i)); st = i; used = 0.0; }
            used += if i > st { gap } else { 0.0 } + outer;
        }
        if st < its.len() || its.is_empty() { lines.push((st, its.len())); }
        let mut cy = y;
        let single = lines.len() == 1;
        for (li, &(a, b)) in lines.iter().enumerate() {
            if li > 0 { cy += rgap; }
            let n_it = b - a;
            let gaps = gap * n_it.saturating_sub(1) as f32;
            // resolve tamanhos (grow/shrink com congelamento simples)
            for it in &mut its[a..b] { it.size = it.base.clamp(it.min, it.max.max(it.min)); }
            for _round in 0..4 {
                let sum: f32 = its[a..b].iter().map(|it| it.size + it.extra).sum::<f32>() + gaps;
                let free = w - sum;
                if free.abs() < 0.01 { break; }
                if free > 0.0 {
                    let g: f32 = its[a..b].iter().filter(|it| it.size < it.max - 0.01).map(|it| it.grow).sum();
                    if g <= 0.0 { break; }
                    for it in &mut its[a..b] { if it.size < it.max - 0.01 { it.size = (it.size + free * it.grow / g).min(it.max); } }
                } else {
                    let sh: f32 = its[a..b].iter().filter(|it| it.size > it.min + 0.01).map(|it| it.shrink * it.base.max(1.0)).sum();
                    if sh <= 0.0 { break; }
                    for it in &mut its[a..b] { if it.size > it.min + 0.01 { it.size = (it.size + free * it.shrink * it.base.max(1.0) / sh).max(it.min); } }
                }
            }
            // layout de cada item e altura da linha
            let line_start = self.page.items.len();
            let mut boxes: Vec<(usize, Boxed, f32, f32, usize)> = Vec::new(); // (idx, caixa, x, altura externa, inicio)
            let mut cx = x;
            for (k, it) in its[a..b].iter().enumerate() {
                if k > 0 { cx += gap; }
                let start = self.page.items.len();
                if it.text {
                    let ps = s.clone();
                    let mut inl = Vec::new();
                    self.flatten(it.n, &mut inl, 0);
                    let hh = self.lines(&inl, &ps, cx, cy, it.size);
                    boxes.push((k, Boxed { w: it.size, h: hh, bg: usize::MAX, bd: usize::MAX, bgi: usize::MAX, start }, cx, hh, start));
                    cx += it.size;
                    continue;
                }
                let mt = it.d.m[0];
                let mb = it.d.m[2];
                let ch = if single { h } else { None };
                let bx = self.block(it.n, cx, cy + mt, w, Some(it.size), ch);
                boxes.push((k, bx, cx, bx.h + mt + mb, bx.start));
                cx += it.size + it.extra;
            }
            let cross = boxes.iter().map(|b| b.3).fold(0.0f32, f32::max).max(if single { h.unwrap_or(0.0) } else { 0.0 });
            // margens auto e justify-content
            let used: f32 = cx - x;
            let free = (w - used).max(0.0);
            let auto_n: usize = its[a..b].iter().map(|it| it.d.mauto[1] as usize + it.d.mauto[3] as usize).sum();
            let (mut lead, mut between) = (0.0, 0.0);
            if auto_n == 0 {
                match s.justify {
                    Justify::Start => {}
                    Justify::End => lead = free,
                    Justify::Center => lead = free / 2.0,
                    Justify::Between => { if n_it > 1 { between = free / (n_it - 1) as f32; } }
                    Justify::Around => { between = free / n_it.max(1) as f32; lead = between / 2.0; }
                    Justify::Evenly => { between = free / (n_it + 1) as f32; lead = between; }
                }
            }
            let per_auto = if auto_n > 0 { free / auto_n as f32 } else { 0.0 };
            let mut acc = lead;
            let reverse = s.flex_reverse;
            for (bi, (k, bx, bxx, outer_h, start)) in boxes.iter().enumerate() {
                let it = &its[a + k];
                if it.d.mauto[3] { acc += per_auto; }
                let end = boxes.get(bi + 1).map_or(self.page.items.len(), |n| n.4);
                // alinhamento no eixo cruzado
                let cs = self.style(it.n);
                let al = cs.and_then(|c| c.align_self).unwrap_or(s.align_items);
                let dy = match al {
                    AlignItems::Center => (cross - outer_h) / 2.0,
                    AlignItems::End => cross - outer_h,
                    _ => 0.0,
                };
                let dy = if it.d.mauto[0] && it.d.mauto[2] { (cross - outer_h) / 2.0 } else if it.d.mauto[0] { cross - outer_h } else { dy };
                if al == AlignItems::Stretch && !it.text && cs.is_some_and(|c| c.height.is_none()) {
                    let mt = it.d.m[0];
                    let mb = it.d.m[2];
                    self.stretch(bx, (cross - mt - mb).max(bx.h));
                }
                // row-reverse: espelha a posição dentro da linha
                let dx = if reverse { (x + w - (bxx - x) - (it.size + it.extra)) - bxx } else { acc };
                for item in &mut self.page.items[*start..end] { item.shift(dx, dy); }
                if it.d.mauto[1] { acc += per_auto; }
                acc += between;
            }
            let _ = line_start;
            cy += cross;
        }
        cy - y
    }

    fn flex_col(&mut self, items: &[usize], s: &Style, x: f32, y: f32, w: f32, h: Option<f32>) -> f32 {
        let gap = self.len(s.gap_row, h.unwrap_or(0.0), s);
        let mut cy = y;
        let mut boxes: Vec<(usize, Boxed, f32, f32, f32)> = Vec::new(); // (nó, caixa, altura externa, grow, largura externa)
        for (k, &c) in items.iter().enumerate() {
            if k > 0 { cy += gap; }
            if let NodeKind::Text(_) = self.dom.nodes[c].kind {
                let start = self.page.items.len();
                let mut inl = Vec::new();
                self.flatten(c, &mut inl, 0);
                let hh = self.lines(&inl, s, x, cy, w);
                boxes.push((c, Boxed { w, h: hh, bg: usize::MAX, bd: usize::MAX, bgi: usize::MAX, start }, hh, 0.0, w));
                cy += hh;
                continue;
            }
            let Some(cs) = self.style(c) else { continue };
            let d = self.dims(cs, w);
            let al = cs.align_self.unwrap_or(s.align_items);
            let width = match self.css_width(cs, w, &d) {
                Some(cw) => Some(cw),
                None if al != AlignItems::Stretch || d.mauto[1] || d.mauto[3] => { let (mn, mx) = self.intrinsic(c); Some((mx - d.h_extra()).min(w - d.h_extra()).max(mn - d.h_extra()).max(0.0)) }
                None => None,
            };
            let bx = self.block(c, x, cy + d.m[0], w, width, None);
            let outer_w = bx.w + d.m[1] + d.m[3];
            // alinhamento horizontal
            let dx = if d.mauto[1] && d.mauto[3] { (w - outer_w) / 2.0 } else if d.mauto[3] { w - outer_w } else {
                match al { AlignItems::Center => (w - outer_w) / 2.0, AlignItems::End => w - outer_w, _ => 0.0 }
            };
            if width.is_some() { self.shift(bx.start, dx.max(0.0), 0.0); }
            let outer_h = bx.h + d.m[0] + d.m[2];
            boxes.push((c, bx, outer_h, cs.grow, outer_w));
            cy += outer_h;
        }
        let used = cy - y;
        if let Some(hh) = h {
            let free = hh - used;
            let g: f32 = boxes.iter().map(|b| b.3).sum();
            if free > 0.0 && g > 0.0 {
                let mut acc = 0.0;
                for i in 0..boxes.len() {
                    let end = boxes.get(i + 1).map_or(self.page.items.len(), |b| b.1.start);
                    let start = boxes[i].1.start;
                    for it in &mut self.page.items[start..end] { it.shift(0.0, acc); }
                    let add = free * boxes[i].3 / g;
                    if add > 0.0 { let b = boxes[i].1; self.stretch(&b, b.h + add); }
                    acc += add;
                }
                return hh;
            }
            if free > 0.0 {
                let n_it = boxes.len();
                let (lead, between) = match s.justify {
                    Justify::End => (free, 0.0), Justify::Center => (free / 2.0, 0.0),
                    Justify::Between if n_it > 1 => (0.0, free / (n_it - 1) as f32),
                    Justify::Around => (free / n_it.max(1) as f32 / 2.0, free / n_it.max(1) as f32),
                    Justify::Evenly => (free / (n_it + 1) as f32, free / (n_it + 1) as f32),
                    _ => (0.0, 0.0),
                };
                let mut acc = lead;
                for i in 0..boxes.len() {
                    let end = boxes.get(i + 1).map_or(self.page.items.len(), |b| b.1.start);
                    let start = boxes[i].1.start;
                    for it in &mut self.page.items[start..end] { it.shift(0.0, acc); }
                    acc += between;
                }
            }
            return hh.max(0.0);
        }
        used
    }

    // ───────────── grid ─────────────
    fn grid(&mut self, n: usize, s: &Style, x: f32, y: f32, w: f32) -> f32 {
        let items = self.flex_items(n);
        let gap = self.len(s.gap_col, w, s);
        let rgap = self.len(s.gap_row, 0.0, s);
        // colunas
        let mut cols: Vec<f32> = Vec::new();
        let tracks = s.grid_cols.clone();
        if let Some(GridTrack::Fixed(l)) = tracks.first().filter(|_| tracks.len() == 1).copied().filter(|t| matches!(t, GridTrack::Fixed(l) if l.px < 0.0)) {
            // repeat(auto-fill, minmax(min, 1fr))
            let min = -l.px;
            let k = (((w + gap) / (min + gap)) as usize).max(1).min(items.len().max(1));
            let cw = (w - gap * (k - 1) as f32) / k as f32;
            cols = alloc::vec![cw; k];
        } else if tracks.is_empty() {
            cols.push(w);
        } else {
            let fixed: f32 = tracks.iter().map(|t| match t { GridTrack::Fixed(l) => self.len(*l, w, s), _ => 0.0 }).sum();
            let fr: f32 = tracks.iter().map(|t| match t { GridTrack::Fr(f) => *f, GridTrack::Auto => 1.0, _ => 0.0 }).sum();
            let free = (w - fixed - gap * (tracks.len() - 1) as f32).max(0.0);
            for t in tracks.iter() { cols.push(match t { GridTrack::Fixed(l) => self.len(*l, w, s), GridTrack::Fr(f) => free * f / fr.max(0.0001), GridTrack::Auto => free / fr.max(0.0001) }); }
        }
        let nc = cols.len().max(1);
        let mut cy = y;
        let mut col = 0;
        let mut row: Vec<(Boxed, f32, usize)> = Vec::new();
        let mut row_h = 0.0f32;
        let flush = |me: &mut Self, row: &mut Vec<(Boxed, f32, usize)>, row_h: f32| {
            for (b, _, _) in row.iter() { if me.style_of_box_auto_height(b) { me.stretch(b, row_h.max(b.h)); } }
            row.clear();
        };
        for &c in &items {
            let span = self.style(c).map_or(1, |cs| cs.grid_span as usize).min(nc).max(1);
            if col + span > nc { flush(self, &mut row, row_h); cy += row_h + rgap; row_h = 0.0; col = 0; }
            let cx = x + cols[..col].iter().sum::<f32>() + gap * col as f32;
            let cw = cols[col..col + span].iter().sum::<f32>() + gap * (span - 1) as f32;
            if let NodeKind::Text(_) = self.dom.nodes[c].kind {
                let mut inl = Vec::new();
                self.flatten(c, &mut inl, 0);
                let hh = self.lines(&inl, s, cx, cy, cw);
                row_h = row_h.max(hh);
            } else if let Some(cs) = self.style(c) {
                let d = self.dims(cs, cw);
                let inner = self.css_width(cs, cw, &d).unwrap_or((cw - d.h_extra()).max(0.0));
                let b = self.block(c, cx, cy + d.m[0], cw, Some(inner), None);
                row_h = row_h.max(b.h + d.m[0] + d.m[2]);
                row.push((b, d.m[0] + d.m[2], c));
            }
            col += span;
        }
        flush(self, &mut row, row_h);
        cy += row_h;
        cy - y
    }
    fn style_of_box_auto_height(&self, _b: &Boxed) -> bool { true }

    // ───────────── tabela ─────────────
    fn table_row(&mut self, n: usize, s: &Style, x: f32, y: f32, w: f32) -> f32 {
        let cells: Vec<usize> = self.dom.nodes[n].children.clone().into_iter().filter(|&c| !self.skip_child(c) && self.dom.is_element(c)).collect();
        if cells.is_empty() { return 0.0; }
        let ints: Vec<(f32, f32)> = cells.iter().map(|&c| self.intrinsic(c)).collect();
        let sum_max: f32 = ints.iter().map(|i| i.1).sum();
        let sum_min: f32 = ints.iter().map(|i| i.0).sum();
        let widths: Vec<f32> = if sum_max <= w { let extra = (w - sum_max) / cells.len() as f32; ints.iter().map(|i| i.1 + extra).collect() }
            else if sum_min >= w { ints.iter().map(|i| i.0 * w / sum_min.max(1.0)).collect() }
            else { let k = (w - sum_min) / (sum_max - sum_min).max(1.0); ints.iter().map(|i| i.0 + (i.1 - i.0) * k).collect() };
        let mut cx = x;
        let mut h = 0.0f32;
        let mut boxes = Vec::new();
        for (k, &c) in cells.iter().enumerate() {
            let Some(cs) = self.style(c) else { continue };
            let d = self.dims(cs, widths[k]);
            let b = self.block(c, cx, y + d.m[0], widths[k], Some((widths[k] - d.h_extra()).max(0.0)), None);
            h = h.max(b.h + d.m[0] + d.m[2]);
            boxes.push(b);
            cx += widths[k];
        }
        for b in &boxes { self.stretch(b, h); }
        let _ = s;
        h
    }

    // ───────────── posicionadas ─────────────
    fn abs_root(&mut self, n: usize, sx: f32, sy: f32) {
        let vp = R::new(0.0, 0.0, self.vp.w, self.vp.h);
        self.place_abs(n, vp, sx, sy);
    }

    fn place_abs(&mut self, n: usize, cb: R, sx: f32, sy: f32) {
        let Some(s) = self.style(n) else { return };
        let cb = if s.position == Position::Fixed { R::new(0.0, 0.0, self.vp.w, self.vp.h) } else { cb };
        let d = self.dims(s, cb.w);
        let ins: [Option<f32>; 4] = core::array::from_fn(|i| s.inset[i].map(|l| self.len(l, if i % 2 == 0 { cb.h } else { cb.w }, s)));
        let width = match self.css_width(s, cb.w, &d) {
            Some(w) => w,
            None => match (ins[3], ins[1]) {
                (Some(l), Some(r)) => (cb.w - l - r - d.h_extra()).max(0.0),
                _ => { let (mn, mx) = self.intrinsic_fresh(n); (mx - d.h_extra()).min(cb.w - d.h_extra()).max(mn - d.h_extra()).max(0.0) }
            },
        };
        let outer_w = width + d.h_extra();
        let x = match (ins[3], ins[1]) {
            (Some(l), _) => cb.x + l,
            (None, Some(r)) => cb.x + cb.w - r - outer_w,
            _ => if sx.is_nan() { cb.x } else { sx },
        };
        let start = self.page.items.len();
        let (links, imgs) = (self.page.links.len(), self.page.images.len());
        let _ = (links, imgs);
        let y0 = match ins[0] { Some(t) => cb.y + t, None => if sy.is_nan() { cb.y } else { sy } };
        let ch = self.css_height(s, Some(cb.h), &d).or_else(|| match (ins[0], ins[2]) { (Some(t), Some(b)) => Some((cb.h - t - b - d.v_edges() - d.m[0] - d.m[2]).max(0.0)), _ => None });
        let b = self.block(n, x, y0 + d.m[0], cb.w, Some(width), Some(cb.h));
        if let Some(chh) = ch { if chh + d.v_edges() > b.h { self.stretch(&b, chh + d.v_edges()); } }
        if ins[0].is_none() {
            if let Some(bb) = ins[2] {
                let hh = ch.map_or(b.h, |c| c + d.v_edges());
                let want = cb.y + cb.h - bb - hh - d.m[2];
                let dy = want - (y0 + d.m[0]);
                self.shift(start, 0.0, dy);
            }
        }
    }
    /// Intrínseco sem cache (absolutos medem com o estilo deles, mesmo fora do fluxo).
    fn intrinsic_fresh(&mut self, n: usize) -> (f32, f32) {
        let Some(s) = self.style(n) else { return (0.0, 0.0) };
        let d = self.dims(s, 0.0);
        let extra = d.h_extra();
        let (mut mn, mut mx) = (0.0f32, 0.0f32);
        for &c in &self.dom.nodes[n].children.clone() { if self.skip_child(c) { continue; } let (a, b) = self.intrinsic(c); mn = mn.max(a); if s.display.is_flex() && !s.flex_dir_col { mx += b; } else { mx = mx.max(b); } }
        (mn + extra, mx + extra)
    }
}

#[derive(Clone, Debug)]
enum Inl {
    Text { text: String, style: usize, link: u32, deco: u32 },
    Break,
    Open { node: usize, space: f32 },
    Close { node: usize, space: f32 },
    Atomic { node: usize, link: u32 },
    Float { node: usize },
}

#[derive(Clone, Debug)]
enum Frag {
    Word { text: String, w: f32, space_after: bool, sw: f32, style: usize, link: u32, deco: u32, },
    Space { w: f32, style: usize },
    Edge { node: usize, w: f32, open: bool },
    Atom { node: usize, w: f32, cw: f32, link: u32 },
    Break,
    /// Quebra só se a linha já tem algo (antes/depois de um bloco dentro de linha).
    BlockBreak,
    /// Flutuante: posto quando a quebra de linha chega nele (na linha atual se couber, senão na próxima).
    Float { node: usize },
}

/// Espaços como o CSS manda: `normal`/`nowrap` juntam tudo num espaço; `pre-line` mantém as quebras; `pre`/`pre-wrap`
/// mantêm tudo.
pub fn collapse(t: &str, ws: WhiteSpace) -> String {
    match ws {
        WhiteSpace::Pre | WhiteSpace::PreWrap => t.replace('\t', "    ").replace("\r\n", "\n"),
        WhiteSpace::PreLine => t.split('\n').map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n"),
        _ => {
            let mut out = String::with_capacity(t.len());
            let mut sp = false;
            for c in t.chars() {
                if c.is_whitespace() && c != '\u{a0}' { if !sp { out.push(' '); sp = true; } }
                else { out.push(if c == '\u{a0}' { ' ' } else { c }); sp = false; }
            }
            out
        }
    }
}

fn capitalize(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut start = true;
    for c in t.chars() {
        if start && c.is_alphabetic() { out.extend(c.to_uppercase()); start = false; } else { out.push(c); if c.is_whitespace() { start = true; } }
    }
    out
}

// keep `Len` and `TextAlign` in scope for doc links
#[allow(dead_code)]
fn _types(_: Len, _: TextAlign) {}
