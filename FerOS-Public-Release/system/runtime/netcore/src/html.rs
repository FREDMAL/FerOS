//! HTML + CSS -> documento de blocos com trechos estilizados e metadados iniciais do Box Model. Não há ainda uma árvore
//! de caixas independente (tabelas reais — cada linha vira bloco, células separadas por espaço —, `float`, `position`, flexbox, grid). O JavaScript fica no `jscore`: o
//! navegador desenha o DOM que os scripts montaram passando o HTML serializado por aqui.
//!
//! O que existe: parser tolerante (tags mal fechadas, atributos sem aspas, comentários, entidades), folhas `<style>` e
//! atributo `style=""` com seletores compostos (`tag`, `.classe`, `#id`, `*`, `[atributo]`, `[a=v]`, `[a~=v]`, `[a^=v]`,
//! `[a$=v]`, `[a*=v]`, `[a|=v]`, `:root`, `:link`), combinadores de descendente (` `) e filho (`>`), listas com vírgula,
//! `@media` avaliado na largura `MEDIA_WIDTH` (e `@supports`/`@layer` aplicados); propriedades `color`,
//! `background`/`background-color`, `font-weight`, `font-style`, `font-size`, `text-align`, `text-decoration`,
//! `display:none`, `visibility:hidden`; links (`<a href>`), listas ordenadas/não ordenadas, `<pre>`, `<blockquote>`,
//! `<hr>`, `<br>`, `<center>`, títulos h1-h6, formulários (texto, `<textarea>`, envio, botões de página com script) e os
//! atributos legados `color`/`bgcolor`/`align`. Seletores de irmão (`+`, `~`) e pseudo-classes dinâmicas (`:hover`,
//! `::before`, `:not()`…) descartam a regra.
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

// Tetos de segurança contra páginas hostis (antes 2000 blocos / 1024 links / 4000 letras por bloco, o que cortava
// artigos longos). Uma página real enorme (artigo da Wikipédia de 1 MB) fica bem abaixo disto.
pub const MAX_BLOCKS: usize = 60_000;
pub const MAX_LINKS: usize = 30_000;
const MAX_RUNS: usize = 4000;
const MAX_BLOCK_CHARS: usize = 40_000;
const MAX_DEPTH: usize = 96;
const MAX_RULES: usize = 8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Text, Heading(u8), Item, Quote, Pre, Rule }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align { #[default] Left, Center, Right }

/// Cor 0xAARRGGBB; `0` = "sem cor" (usa o padrao).
pub type Rgba = u32;

/// Trecho de texto com estilo. `link` = 0 (sem link) ou indice+1 em `Doc::links`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run { pub text: String, pub color: Rgba, pub bold: bool, pub italic: bool, pub underline: bool, /// tamanho em % do padrao (100 = normal)
    pub size: u16, pub link: u16, /// 0 = texto; senao indice+1 em `Doc::fields` (o trecho e um campo/botao)
    pub field: u16, /// 0 = texto; senao indice+1 em `Doc::images` (o trecho e uma imagem; `text` e o rotulo de reserva)
    pub image: u16 }

/// Imagem referenciada por `<img src>`; `w`/`h` = atributos `width`/`height` (0 = ausente).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageRef { pub src: String, pub alt: String, pub w: u16, pub h: u16 }
pub const MAX_IMAGES: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind { Text, Submit, /// botão sem envio (`type="button"`) de uma página com JavaScript: o toque vai para o script
    Button }
/// Campo de formulario. Em `Submit`, `value` e o rotulo do botao.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field { pub form: u16, pub kind: FieldKind, pub name: String, pub value: String, pub placeholder: String, /// largura em caracteres
    pub size: u16, /// nó do DOM do motor de JavaScript (`data-njs`); 0 = página sem scripts
    pub node: u32 }
/// Formulario: so `GET` e enviavel (nao ha POST no `net-svc`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form { pub action: String, pub get: bool, pub hidden: Vec<(String, String)>, /// nó do DOM (`data-njs`), 0 = nenhum
    pub node: u32 }
pub const MAX_FIELDS: usize = 64;
pub const MAX_FORMS: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block { pub kind: Kind, pub align: Align, pub bg: Rgba, pub indent: u8, pub marker: String, pub runs: Vec<Run> }
impl Block {
    pub fn text(&self) -> String { self.runs.iter().map(|r| r.text.as_str()).collect() }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Doc { pub title: String, pub blocks: Vec<Block>, /// modelo de caixa correspondente a cada bloco (mesmo indice de `blocks`)
    pub boxes: Vec<BoxModel>, /// destinos dos links, como escritos na pagina (sem resolver)
    pub links: Vec<String>, /// fundo do corpo (0 = branco padrao)
    pub bg: Rgba, pub cut: bool, pub fields: Vec<Field>, pub forms: Vec<Form>, pub images: Vec<ImageRef> }

/// Medidas CSS do bloco, em pixels CSS. Lados: topo, direita, baixo, esquerda.
/// `None` em width/height significa dimensão automática.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoxModel {
    pub margin: [u16; 4], pub padding: [u16; 4], pub border: [u16; 4],
    pub border_color: Rgba, pub width: Option<u16>, pub height: Option<u16>,
    /// `None` preserva o comportamento HTML legado; inline-block ocupa uma linha própria nesta fase.
    pub display: Option<Display>,
    pub position: Position,
    /// Deslocamento relativo em px CSS (x, y), limitado pelo parser.
    pub offset: [i16; 2],
    /// Configuração flex herdada do contêiner pai; usada pelo estágio de layout.
    pub flex: Option<FlexStyle>,
    /// Identificador do contêiner flex pai; zero significa fluxo normal.
    pub flex_group: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display { Block, Inline, InlineBlock, Flex }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Position { #[default] Static, Relative }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexDirection { #[default] Row, RowReverse, Column, ColumnReverse }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexJustify { #[default] Start, Center, End, SpaceBetween, SpaceAround, SpaceEvenly }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlexAlign { #[default] Stretch, Start, Center, End }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlexStyle {
    pub direction: FlexDirection,
    pub justify: FlexJustify,
    pub align: FlexAlign,
    pub wrap: bool,
    pub gap: u16,
}


/// Heuristica barata: o corpo comeca (ignorando espacos) com `<` ou tem uma tag tipica nos primeiros 2 KiB.
pub fn looks_like_html(b: &[u8]) -> bool {
    let head = &b[..b.len().min(2048)];
    let s = String::from_utf8_lossy(head).to_ascii_lowercase();
    let t = s.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    // comeca com uma tag/declaracao (`<form`, `<table`, `<!--`...): e HTML, mesmo sem as tags "de documento"
    if t.starts_with('<') && t.as_bytes().get(1).is_some_and(|c| c.is_ascii_alphabetic() || matches!(*c, b'!' | b'?')) { return true; }
    ["<!doctype html", "<html", "<head", "<body", "<title", "<h1", "<p>", "<p ", "<div", "<ul", "<a ", "<br"].iter().any(|t| s.contains(t))
}

fn plain_run(t: String) -> Run { Run { text: t, color: 0, bold: false, italic: false, underline: false, size: 100, link: 0, field: 0, image: 0 } }

pub fn plain(b: &[u8]) -> Doc {
    let s = String::from_utf8_lossy(b);
    let mut d = Doc::default();
    for line in s.lines() {
        if d.blocks.len() >= MAX_BLOCKS { d.cut = true; break; }
        let t: String = line.chars().filter(|c| !c.is_control() || *c == '\t').map(|c| if c == '\t' { ' ' } else { c }).take(MAX_BLOCK_CHARS).collect();
        d.blocks.push(Block { kind: Kind::Pre, align: Align::Left, bg: 0, indent: 0, marker: String::new(), runs: alloc::vec![plain_run(t)] });
        d.boxes.push(BoxModel::default());
    }
    d
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => ' ',
        "copy" => '©', "reg" => '®', "hellip" => '…', "ndash" => '–', "mdash" => '—', "laquo" => '«', "raquo" => '»',
        "middot" => '·', "bull" => '•', "times" => '×', "euro" => '€', "trade" => '™', "deg" => '°',
        "aacute" => 'á', "eacute" => 'é', "iacute" => 'í', "oacute" => 'ó', "uacute" => 'ú', "acirc" => 'â', "ecirc" => 'ê',
        "ocirc" => 'ô', "atilde" => 'ã', "otilde" => 'õ', "ccedil" => 'ç', "agrave" => 'à', "Aacute" => 'Á', "Eacute" => 'É',
        "Ccedil" => 'Ç', "Iacute" => 'Í', "Oacute" => 'Ó', "Uacute" => 'Ú', "Atilde" => 'Ã', "Otilde" => 'Õ',
        _ => {
            let n = name.strip_prefix('#')?;
            let v = if let Some(h) = n.strip_prefix(['x', 'X']) { u32::from_str_radix(h, 16).ok()? } else { n.parse().ok()? };
            return char::from_u32(v).filter(|c| !c.is_control());
        }
    })
}

// ───────────── CSS ─────────────
#[derive(Clone, Debug, Default, PartialEq)]
struct Decl {
    color: Option<Rgba>,
    bg: Option<Rgba>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    size: Option<u16>,
    align: Option<Align>,
    hidden: Option<bool>,
    // Lado a lado (topo, direita, baixo, esquerda): `margin-left` de uma regra e `margin-top` de outra
    // (ou do `style=""`) se somam, em vez de a última substituir os quatro lados.
    margin: Sides, padding: Sides, border: Sides,
    border_color: Option<Rgba>, width: Option<u16>, height: Option<u16>,
    display: Option<Display>, position: Option<Position>, offset: [Option<i16>; 2],
    flex_direction: Option<FlexDirection>, flex_justify: Option<FlexJustify>, flex_align: Option<FlexAlign>, flex_wrap: Option<bool>, flex_gap: Option<u16>,
}
impl Decl {
    fn merge(&mut self, o: &Decl) {
        macro_rules! m { ($($f:ident),*) => { $( if o.$f.is_some() { self.$f = o.$f; } )* } }
        m!(color, bg, bold, italic, underline, size, align, hidden, border_color, width, height, display, position, flex_direction, flex_justify, flex_align, flex_wrap, flex_gap);
        for i in 0..4 {
            if o.margin[i].is_some() { self.margin[i] = o.margin[i]; }
            if o.padding[i].is_some() { self.padding[i] = o.padding[i]; }
            if o.border[i].is_some() { self.border[i] = o.border[i]; }
        }
        for i in 0..2 { if o.offset[i].is_some() { self.offset[i] = o.offset[i]; } }
    }
}

fn hex(s: &str) -> Option<u32> { u32::from_str_radix(s, 16).ok() }

fn named_color(n: &str) -> Option<Rgba> {
    let v = match n {
        "black" => 0x000000, "white" => 0xffffff, "red" => 0xff0000, "green" => 0x008000, "blue" => 0x0000ff, "yellow" => 0xffff00,
        "gray" | "grey" => 0x808080, "silver" => 0xc0c0c0, "orange" => 0xffa500, "purple" => 0x800080, "navy" => 0x000080,
        "teal" => 0x008080, "maroon" => 0x800000, "lime" => 0x00ff00, "aqua" | "cyan" => 0x00ffff, "fuchsia" | "magenta" => 0xff00ff,
        "olive" => 0x808000, "brown" => 0xa52a2a, "pink" => 0xffc0cb, "darkgray" | "darkgrey" => 0xa9a9a9, "lightgray" | "lightgrey" => 0xd3d3d3,
        "darkblue" => 0x00008b, "darkred" => 0x8b0000, "darkgreen" => 0x006400, "gold" => 0xffd700,
        _ => return None,
    };
    Some(0xff00_0000 | v)
}

/// `#rgb`, `#rrggbb`, `rgb(r,g,b)` ou nome. `transparent`/`none` -> `None`.
pub fn parse_color(v: &str) -> Option<Rgba> {
    let v = v.trim().trim_end_matches("!important").trim().to_ascii_lowercase();
    if let Some(h) = v.strip_prefix('#') {
        return match h.len() {
            3 => { let n = hex(h)?; let (r, g, b) = ((n >> 8) & 15, (n >> 4) & 15, n & 15); Some(0xff00_0000 | (r * 17) << 16 | (g * 17) << 8 | b * 17) }
            6 => Some(0xff00_0000 | hex(h)?),
            _ => None,
        };
    }
    if let Some(args) = v.strip_prefix("rgb(").or_else(|| v.strip_prefix("rgba(")).and_then(|r| r.split(')').next()) {
        let mut it = args.split([',', ' ', '/']).filter(|s| !s.is_empty());
        let mut ch = [0u32; 3];
        for c in ch.iter_mut() {
            let s = it.next()?;
            *c = if let Some(p) = s.strip_suffix('%') { (p.parse::<f32>().ok()?.clamp(0.0, 100.0) * 2.55) as u32 } else { s.parse::<f32>().ok()?.clamp(0.0, 255.0) as u32 };
        }
        return Some(0xff00_0000 | ch[0] << 16 | ch[1] << 8 | ch[2]);
    }
    named_color(&v)
}

fn parse_size(v: &str, parent: u16) -> Option<u16> {
    let v = v.trim().to_ascii_lowercase();
    let pct = |f: f32| Some(((f * 100.0) as i32).clamp(40, 400) as u16);
    if let Some(n) = v.strip_suffix("px") { return pct(n.trim().parse::<f32>().ok()? / 16.0); }
    if let Some(n) = v.strip_suffix("rem") { return pct(n.trim().parse::<f32>().ok()?); }
    if let Some(n) = v.strip_suffix("em") { return Some(((parent as f32 * n.trim().parse::<f32>().ok()?) as i32).clamp(40, 400) as u16); }
    if let Some(n) = v.strip_suffix("pt") { return pct(n.trim().parse::<f32>().ok()? / 12.0); }
    if let Some(n) = v.strip_suffix('%') { return Some(((parent as f32 * n.trim().parse::<f32>().ok()? / 100.0) as i32).clamp(40, 400) as u16); }
    match v.as_str() {
        "xx-small" => pct(0.6), "x-small" => pct(0.7), "small" => pct(0.85), "medium" => pct(1.0), "large" => pct(1.2),
        "x-large" => pct(1.5), "xx-large" => pct(2.0), "smaller" => Some((parent * 5 / 6).max(40)), "larger" => Some((parent * 6 / 5).min(400)),
        _ => None,
    }
}

// Comprimento CSS simples usado pelo box model. Percentuais ficam fora nesta etapa
// porque dependem da largura/altura do containing block no momento do layout.
fn parse_px(v: &str) -> Option<u16> {
    let v = v.trim().to_ascii_lowercase();
    let n = if let Some(x) = v.strip_suffix("px") { x.trim().parse::<f32>().ok()? }
        else if let Some(x) = v.strip_suffix("rem").or_else(|| v.strip_suffix("em")) { x.trim().parse::<f32>().ok()? * 16.0 }
        else if v == "0" { 0.0 } else { return None };
    if !n.is_finite() || n < 0.0 { return None; }
    // Arredondamento manual compatível com no_std (sem libm/std).
    Some((n.clamp(0.0, 4096.0) + 0.5) as u16)
}
fn parse_signed_px(v: &str) -> Option<i16> {
    let v = v.trim().to_ascii_lowercase();
    let n = if let Some(x) = v.strip_suffix("px") { x.trim().parse::<f32>().ok()? }
        else if let Some(x) = v.strip_suffix("rem").or_else(|| v.strip_suffix("em")) { x.trim().parse::<f32>().ok()? * 16.0 }
        else if v == "0" { 0.0 } else { return None };
    if !n.is_finite() { return None; }
    // Cast float->int trunca em direção a zero; deslocar 0.5 arredonda
    // para o inteiro mais próximo, afastando empates de zero.
    let bounded = n.clamp(-4096.0, 4096.0);
    Some(if bounded >= 0.0 { (bounded + 0.5) as i16 } else { (bounded - 0.5) as i16 })
}
fn parse_box_shorthand(v: &str) -> Option<[u16; 4]> {
    let vals: Vec<u16> = v.split_whitespace().map(parse_px).collect::<Option<Vec<_>>>()?;
    match vals.len() {
        1 => Some([vals[0]; 4]),
        2 => Some([vals[0], vals[1], vals[0], vals[1]]),
        3 => Some([vals[0], vals[1], vals[2], vals[1]]),
        4 => Some([vals[0], vals[1], vals[2], vals[3]]), _ => None,
    }
}
/// Quatro lados de margem/preenchimento/borda; `None` = lado não declarado.
type Sides = [Option<u16>; 4];
fn set_all(sides: &mut Sides, v: Option<[u16; 4]>) { if let Some(v) = v { *sides = v.map(Some); } }
fn set_side(sides: &mut Sides, side: usize, value: Option<u16>) { if value.is_some() { sides[side] = value; } }
fn apply_sides(out: &mut [u16; 4], sides: &Sides) { for i in 0..4 { if let Some(v) = sides[i] { out[i] = v; } } }

fn parse_decls(css: &str, parent_size: u16) -> Decl {
    let mut d = Decl::default();
    for item in css.split(';') {
        let Some((k, v)) = item.split_once(':') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        let vl = v.trim_end_matches("!important").trim().to_ascii_lowercase();
        match k.as_str() {
            "color" => { if let Some(c) = parse_color(v) { d.color = Some(c); } }
            "background-color" => { d.bg = Some(parse_color(v).unwrap_or(0)); }
            "background" => {
                // so a primeira cor encontrada; url()/gradientes sao ignorados
                if let Some(c) = vl.split_whitespace().find_map(parse_color) { d.bg = Some(c); }
                else if vl == "none" || vl == "transparent" { d.bg = Some(0); }
            }
            "font-weight" => { d.bold = match vl.as_str() { "bold" | "bolder" | "600" | "700" | "800" | "900" => Some(true), "normal" | "lighter" | "100" | "200" | "300" | "400" | "500" => Some(false), _ => None }; }
            "font-style" => { d.italic = match vl.as_str() { "italic" | "oblique" => Some(true), "normal" => Some(false), _ => None }; }
            "text-decoration" | "text-decoration-line" => { d.underline = Some(vl.contains("underline")); }
            "font-size" => { if let Some(s) = parse_size(v, parent_size) { d.size = Some(s); } }
            "text-align" => { d.align = match vl.as_str() { "center" => Some(Align::Center), "right" | "end" => Some(Align::Right), "left" | "start" | "justify" => Some(Align::Left), _ => None }; }
            "display" => {
                if vl == "none" { d.hidden = Some(true); }
                else { d.hidden = Some(false); d.display = match vl.as_str() { "block" => Some(Display::Block), "inline" => Some(Display::Inline), "inline-block" => Some(Display::InlineBlock), "flex" => Some(Display::Flex), _ => None }; }
            }
            "position" => d.position = match vl.as_str() { "static" => Some(Position::Static), "relative" => Some(Position::Relative), _ => None },
            "flex-direction" => d.flex_direction = match vl.as_str() { "row" => Some(FlexDirection::Row), "row-reverse" => Some(FlexDirection::RowReverse), "column" => Some(FlexDirection::Column), "column-reverse" => Some(FlexDirection::ColumnReverse), _ => None },
            "justify-content" => d.flex_justify = match vl.as_str() { "flex-start" | "start" => Some(FlexJustify::Start), "center" => Some(FlexJustify::Center), "flex-end" | "end" => Some(FlexJustify::End), "space-between" => Some(FlexJustify::SpaceBetween), "space-around" => Some(FlexJustify::SpaceAround), "space-evenly" => Some(FlexJustify::SpaceEvenly), _ => None },
            "align-items" => d.flex_align = match vl.as_str() { "stretch" => Some(FlexAlign::Stretch), "flex-start" | "start" => Some(FlexAlign::Start), "center" => Some(FlexAlign::Center), "flex-end" | "end" => Some(FlexAlign::End), _ => None },
            "flex-wrap" => d.flex_wrap = match vl.as_str() { "wrap" | "wrap-reverse" => Some(true), "nowrap" => Some(false), _ => None },
            "gap" | "column-gap" | "row-gap" => d.flex_gap = parse_px(v),
            "left" => d.offset[0] = parse_signed_px(v),
            "top" => d.offset[1] = parse_signed_px(v),
            "visibility" => { if vl == "hidden" || vl == "collapse" { d.hidden = Some(true); } }
            "margin" => set_all(&mut d.margin, parse_box_shorthand(v)),
            "padding" => set_all(&mut d.padding, parse_box_shorthand(v)),
            "margin-top" => set_side(&mut d.margin, 0, parse_px(v)),
            "margin-right" => set_side(&mut d.margin, 1, parse_px(v)),
            "margin-bottom" => set_side(&mut d.margin, 2, parse_px(v)),
            "margin-left" => set_side(&mut d.margin, 3, parse_px(v)),
            "padding-top" => set_side(&mut d.padding, 0, parse_px(v)),
            "padding-right" => set_side(&mut d.padding, 1, parse_px(v)),
            "padding-bottom" => set_side(&mut d.padding, 2, parse_px(v)),
            "padding-left" => set_side(&mut d.padding, 3, parse_px(v)),
            "width" => d.width = parse_px(v),
            "height" => d.height = parse_px(v),
            "border" | "border-width" => {
                let parts: Vec<&str> = vl.split_whitespace().collect();
                if let Some(w) = parts.iter().find_map(|x| parse_px(x)) { d.border = [Some(w); 4]; }
                if let Some(c) = parts.iter().find_map(|x| parse_color(x)) { d.border_color = Some(c); }
            }
            "border-top-width" => set_side(&mut d.border, 0, parse_px(v)),
            "border-right-width" => set_side(&mut d.border, 1, parse_px(v)),
            "border-bottom-width" => set_side(&mut d.border, 2, parse_px(v)),
            "border-left-width" => set_side(&mut d.border, 3, parse_px(v)),
            "border-color" => d.border_color = parse_color(v),
            _ => {}
        }
    }
    d
}

/// Elemento como os seletores o veem (o atual ou um ancestral na pilha).
#[derive(Clone, Debug, Default)]
struct El { tag: String, id: String, class: String, attrs: Vec<(String, String)> }

/// Seletor composto: `tag#id.c1.c2[attr=v]:root`.
#[derive(Clone, Debug, Default)]
struct Comp { tag: String, id: String, classes: Vec<String>, /// (nome, operador: 0 existe, `=`, `~`, `^`, `$`, `*`, `|`; valor; sem caixa)
    attrs: Vec<(String, u8, String, bool)>, root: bool, link: bool }
impl Comp {
    fn is_empty(&self) -> bool { self.tag.is_empty() && self.id.is_empty() && self.classes.is_empty() && self.attrs.is_empty() && !self.root && !self.link }
    fn spec(&self) -> u32 { (!self.id.is_empty()) as u32 * 100 + (self.classes.len() + self.attrs.len() + self.root as usize + self.link as usize) as u32 * 10 + (!self.tag.is_empty() && self.tag != "*") as u32 }
    fn matches(&self, e: &El) -> bool {
        (self.tag.is_empty() || self.tag == "*" || self.tag == e.tag)
            && (self.id.is_empty() || self.id == e.id)
            && self.classes.iter().all(|c| e.class.split_whitespace().any(|x| x == c))
            && (!self.root || e.tag == "html")
            && (!self.link || (matches!(e.tag.as_str(), "a" | "area") && attr_value(&e.attrs, "href").is_some()))
            && self.attrs.iter().all(|(n, op, v, ic)| {
                let Some(have) = attr_value(&e.attrs, n) else { return false };
                let (h, v) = if *ic { (have.to_ascii_lowercase(), v.to_ascii_lowercase()) } else { (String::from(have), v.clone()) };
                match op {
                    0 => true,
                    b'=' => h == v,
                    b'~' => h.split_whitespace().any(|x| x == v),
                    b'^' => !v.is_empty() && h.starts_with(v.as_str()),
                    b'$' => !v.is_empty() && h.ends_with(v.as_str()),
                    b'*' => !v.is_empty() && h.contains(v.as_str()),
                    b'|' => h == v || h.starts_with(&(v.clone() + "-")),
                    _ => false,
                }
            })
    }
}

/// Seletor complexo: compostos ligados por descendente (` `) ou filho (`>`). Irmãos (`+`, `~`) e pseudo-classes
/// dinâmicas (`:hover`, `::before`, `:not()`…) descartam a regra — melhor não aplicar do que aplicar errado.
#[derive(Clone, Debug, Default)]
struct Sel { parts: Vec<(u8, Comp)> }
impl Sel {
    fn parse(s: &str) -> Option<Sel> {
        let b = s.trim().as_bytes();
        if b.is_empty() { return None; }
        let mut parts: Vec<(u8, Comp)> = Vec::new();
        let mut comb = b' ';
        let mut cur = Comp::default();
        let mut i = 0;
        let ident = |i: &mut usize| -> String {
            let st = *i;
            while *i < b.len() && (b[*i].is_ascii_alphanumeric() || b[*i] == b'-' || b[*i] == b'_' || b[*i] >= 0x80 || b[*i] == b'\\') {
                if b[*i] == b'\\' { *i += 1; }
                *i += 1;
            }
            String::from_utf8_lossy(&b[st..(*i).min(b.len())]).replace('\\', "")
        };
        let push = |cur: &mut Comp, comb: &mut u8, parts: &mut Vec<(u8, Comp)>| -> bool {
            if cur.is_empty() { return false; }
            parts.push((*comb, core::mem::take(cur)));
            *comb = b' ';
            true
        };
        while i < b.len() {
            let c = b[i];
            match c {
                b' ' | b'\n' | b'\t' | b'\r' | b'>' => {
                    let mut gt = false;
                    while i < b.len() && matches!(b[i], b' ' | b'\n' | b'\t' | b'\r' | b'>') { if b[i] == b'>' { gt = true; } i += 1; }
                    if i >= b.len() { break; }
                    if !push(&mut cur, &mut comb, &mut parts) { return None; }
                    comb = if gt { b'>' } else { b' ' };
                }
                b'+' | b'~' | b',' | b'{' | b'}' => return None,
                b'*' => { i += 1; if cur.tag.is_empty() { cur.tag = String::from("*"); } }
                b'#' => { i += 1; cur.id = ident(&mut i); if cur.id.is_empty() { return None; } }
                b'.' => { i += 1; let n = ident(&mut i); if n.is_empty() { return None; } cur.classes.push(n); }
                b'[' => {
                    let end = i + b[i..].iter().position(|x| *x == b']')?;
                    let inner = core::str::from_utf8(&b[i + 1..end]).ok()?.trim();
                    i = end + 1;
                    let (name, op, val) = match inner.find('=') {
                        None => (inner, 0u8, ""),
                        Some(eq) => {
                            let pre = inner.as_bytes().get(eq.wrapping_sub(1)).copied().filter(|x| b"~^$*|".contains(x));
                            let name = &inner[..if pre.is_some() { eq - 1 } else { eq }];
                            (name, pre.unwrap_or(b'='), inner[eq + 1..].trim())
                        }
                    };
                    let (mut val, mut ic) = (val, false);
                    if let Some(v) = val.strip_suffix(" i").or_else(|| val.strip_suffix(" I")) { val = v.trim(); ic = true; }
                    let val = val.trim_matches(|c| c == '"' || c == '\'');
                    let name = name.trim().to_ascii_lowercase();
                    if name.is_empty() { return None; }
                    cur.attrs.push((name, op, String::from(val), ic));
                }
                b':' => {
                    i += 1;
                    if b.get(i) == Some(&b':') { return None; } // pseudo-elemento
                    let n = ident(&mut i).to_ascii_lowercase();
                    match n.as_str() { "root" => cur.root = true, "link" | "any-link" => cur.link = true, _ => return None }
                    if b.get(i) == Some(&b'(') { return None; }
                }
                _ if c.is_ascii_alphabetic() || c >= 0x80 => { let n = ident(&mut i); if !cur.tag.is_empty() { return None; } cur.tag = n.to_ascii_lowercase(); }
                _ => return None,
            }
        }
        if !push(&mut cur, &mut comb, &mut parts) { return None; }
        Some(Sel { parts })
    }
    fn spec(&self) -> u32 { self.parts.iter().map(|(_, c)| c.spec()).sum() }
    fn last(&self) -> &Comp { &self.parts.last().unwrap().1 }
    /// `anc` = ancestrais do mais externo ao pai.
    fn matches(&self, e: &El, anc: &[&El]) -> bool {
        let n = self.parts.len();
        if !self.parts[n - 1].1.matches(e) { return false; }
        Self::left(&self.parts[..n - 1], self.parts[n - 1].0, anc)
    }
    fn left(parts: &[(u8, Comp)], comb: u8, anc: &[&El]) -> bool {
        let Some(((c2, comp), rest)) = parts.split_last() else { return true };
        if comb == b'>' {
            let Some((p, up)) = anc.split_last() else { return false };
            comp.matches(p) && Self::left(rest, *c2, up)
        } else {
            // `:root x` sem `<html>` explícito na página: o documento é a raiz implícita
            if rest.is_empty() && comp.root && comp.tag.is_empty() && comp.id.is_empty() && comp.classes.is_empty() && comp.attrs.is_empty() { return true; }
            for k in (0..anc.len()).rev() {
                if comp.matches(anc[k]) && Self::left(rest, *c2, &anc[..k]) { return true; }
            }
            false
        }
    }
}

/// Largura (px CSS) em que as condições `@media` são avaliadas: a janela do navegador no Surface Go.
pub const MEDIA_WIDTH: u32 = 1024;

/// Avalia a condição de um `@media` (lista com vírgula = "ou"; `and` = "e"). O que não dá para saber é falso.
pub(crate) fn media_ok(q: &str) -> bool {
    let q = q.to_ascii_lowercase();
    q.split(',').any(|alt| {
        let alt = alt.trim();
        let (neg, alt) = match alt.strip_prefix("not ") { Some(r) => (true, r), None => (false, alt) };
        let alt = alt.strip_prefix("only ").unwrap_or(alt);
        let ok = alt.split(" and ").all(|t| {
            let t = t.trim();
            match t {
                "" | "all" | "screen" => true,
                "print" | "speech" => false,
                _ if t.starts_with('(') => {
                    let inner = t.trim_matches(|c| c == '(' || c == ')');
                    let (k, v) = inner.split_once(':').map(|(a, b)| (a.trim(), b.trim())).unwrap_or((inner.trim(), ""));
                    let px = || -> Option<f32> {
                        if let Some(n) = v.strip_suffix("px") { n.trim().parse().ok() }
                        else if let Some(n) = v.strip_suffix("em").or_else(|| v.strip_suffix("rem")) { n.trim().parse::<f32>().ok().map(|x| x * 16.0) }
                        else { v.parse().ok() }
                    };
                    let w = MEDIA_WIDTH as f32;
                    match k {
                        "min-width" => px().is_some_and(|x| w >= x),
                        "max-width" => px().is_some_and(|x| w <= x),
                        "orientation" => v == "landscape",
                        "prefers-color-scheme" => v == "light",
                        "prefers-reduced-motion" => v == "no-preference",
                        "hover" => v == "hover",
                        "pointer" => v == "fine",
                        _ => false,
                    }
                }
                _ => false,
            }
        });
        ok != neg
    })
}

/// Regras indexadas pela parte mais seletiva do composto da direita (id, senão a 1ª classe, senão a tag; o resto
/// em `any`): cada elemento só testa as regras que podem casar com ele, e milhares de regras não deixam a página lenta.
#[derive(Default)]
struct Sheet { rules: Vec<(Sel, Decl, u32)>, by_id: BTreeMap<String, Vec<u32>>, by_class: BTreeMap<String, Vec<u32>>, by_tag: BTreeMap<String, Vec<u32>>, any: Vec<u32> }
impl Sheet {
    fn add(&mut self, css: &str) {
        // remove comentarios /* */
        let mut clean = String::with_capacity(css.len());
        let mut rest = css;
        while let Some(i) = rest.find("/*") {
            clean.push_str(&rest[..i]);
            rest = match rest[i + 2..].find("*/") { Some(j) => &rest[i + 2 + j + 2..], None => "" };
        }
        clean.push_str(rest);
        self.add_rules(&clean, 0);
    }
    fn add_rules(&mut self, css: &str, depth: u8) {
        let mut s = css;
        loop {
            let Some(open) = s.find('{') else { break };
            let head = s[..open].trim();
            // acha o '}' correspondente (ha aninhamento em @media etc.)
            let mut depth_b = 1;
            let mut end = open + 1;
            for (i, c) in s[open + 1..].char_indices() {
                if c == '{' { depth_b += 1; } else if c == '}' { depth_b -= 1; if depth_b == 0 { end = open + 1 + i; break; } }
                end = open + 1 + i + c.len_utf8(); // fim do CARACTERE (antes `+ 1`: cortava UTF-8 no meio e a GUI abortava)
            }
            let body = &s[open + 1..end.min(s.len())];
            s = if end + 1 <= s.len() { &s[end + 1..] } else { "" };
            // `@import`/`@charset` sem bloco ficam no começo do próximo cabeçalho
            let head = match head.rfind(';') { Some(k) if head.starts_with('@') && !head[k + 1..].trim().is_empty() => head[k + 1..].trim(), _ => head };
            if let Some(q) = head.strip_prefix("@media") {
                if depth < 4 && media_ok(q) { self.add_rules(body, depth + 1); }
                continue;
            }
            if head.starts_with("@supports") || head.starts_with("@layer") { if depth < 4 { self.add_rules(body, depth + 1); } continue; }
            if head.starts_with('@') || body.contains('{') { continue; } // @font-face/@keyframes/aninhamento: não suportado
            let decl = parse_decls(body, 100);
            if decl == Decl::default() { continue; } // nada que o desenho use
            for part in head.split(',') {
                if self.rules.len() >= MAX_RULES { return; }
                if let Some(sel) = Sel::parse(part) {
                    let order = self.rules.len() as u32;
                    let l = sel.last();
                    let key = if !l.id.is_empty() { Some((0, l.id.clone())) } else if let Some(c) = l.classes.first() { Some((1, c.clone())) } else if !l.tag.is_empty() && l.tag != "*" { Some((2, l.tag.clone())) } else { None };
                    match key {
                        Some((0, k)) => self.by_id.entry(k).or_default().push(order),
                        Some((1, k)) => self.by_class.entry(k).or_default().push(order),
                        Some((_, k)) => self.by_tag.entry(k).or_default().push(order),
                        None => self.any.push(order),
                    }
                    self.rules.push((sel, decl.clone(), order));
                }
            }
        }
    }
    fn compute(&self, e: &El, anc: &[&El]) -> Decl {
        if self.rules.is_empty() { return Decl::default(); }
        let mut cand: Vec<u32> = self.any.clone();
        if !e.id.is_empty() { if let Some(v) = self.by_id.get(&e.id) { cand.extend_from_slice(v); } }
        for c in e.class.split_whitespace() { if let Some(v) = self.by_class.get(c) { cand.extend_from_slice(v); } }
        if let Some(v) = self.by_tag.get(&e.tag) { cand.extend_from_slice(v); }
        cand.sort_unstable();
        cand.dedup();
        let mut hit: Vec<&(Sel, Decl, u32)> = cand.iter().map(|&i| &self.rules[i as usize]).filter(|(s, _, _)| s.matches(e, anc)).collect();
        hit.sort_by_key(|(s, _, o)| (s.spec(), *o));
        let mut d = Decl::default();
        for (_, x, _) in hit { d.merge(x); }
        d
    }
}

// ───────────── parser ─────────────
#[derive(Clone)]
struct Style { color: Rgba, bold: bool, italic: bool, underline: bool, size: u16, align: Align, link: u16 }

struct Frame { name: String, /// id/classe/atributos (para seletores com ancestrais)
    el: El, st: Style, bg: Rgba, bx: BoxModel, ol: Option<u32>, hidden: bool, is_block: bool, form: u16, flex_group: u16 }

fn is_block(n: &str) -> bool {
    matches!(n, "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "li" | "blockquote" | "pre" | "table" | "tr" | "section" | "article"
        | "header" | "footer" | "nav" | "main" | "form" | "center" | "dl" | "dt" | "dd" | "figure" | "figcaption" | "address" | "aside" | "body" | "html" | "hr" | "tbody" | "thead" | "tfoot" | "fieldset")
}
fn is_void(n: &str) -> bool { matches!(n, "br" | "hr" | "img" | "input" | "meta" | "link" | "area" | "base" | "col" | "embed" | "source" | "track" | "wbr") }

struct P {
    d: Doc,
    sheet: Sheet,
    stack: Vec<Frame>,
    runs: Vec<Run>,
    chars: usize,
    space: bool,
    pre: bool,
    /// `<audio>`/`<video>` aberto: (é vídeo, primeiro endereço visto, primeiro endereço de formato que tocamos).
    media: Option<(bool, Option<String>, Option<String>)>,
    /// Algum quadro da pilha está escondido (cache: `push` roda por letra).
    hid: bool,
    next_flex_group: u16,
}

/// Formato que o Fer toca (pelo `type` do `<source>` ou pela extensão do endereço). Vazio = não dá para saber: aceita.
pub fn media_playable(src: &str, ty: &str) -> bool {
    let t = ty.to_ascii_lowercase();
    if !t.is_empty() {
        // tocam: MP4 (AAC, H.264, AV1) e WebM/Matroska (Opus, Vorbis, VP8, VP9, AV1); Ogg Theora (`.ogv`) não
        if t.contains("ogv") || t.contains("video/ogg") || (t.starts_with("video/") && !t.contains("mp4") && !t.contains("quicktime") && !t.contains("webm") && !t.contains("matroska")) { return false; }
        if t.starts_with("video/") { return true; }
        return t.contains("ogg") || t.contains("opus") || t.contains("vorbis") || t.contains("flac") || t.contains("mpeg") || t.contains("mp3") || t.contains("wav") || t.contains("mp4") || t.contains("aac") || t.contains("m4a") || t.contains("webm") || t.contains("matroska");
    }
    let l = src.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    !l.ends_with(".ogv")
}

impl P {
    /// Fecha um `<audio>`/`<video>`: vira uma linha com um link para o arquivo (o navegador abre o player ao tocar).
    fn emit_media(&mut self) {
        let Some((video, any, good)) = self.media.take() else { return };
        let Some(src) = good.or(any) else { return };
        if self.stack.iter().any(|f| f.hidden && !matches!(f.name.as_str(), "audio" | "video")) || self.d.links.len() >= MAX_LINKS || self.runs.len() >= MAX_RUNS { return; }
        let name: String = src.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("").chars().take(40).collect();
        let name = if name.is_empty() { String::from(if video { "vídeo" } else { "áudio" }) } else { name };
        let text = if !video { alloc::format!("[Áudio: {name} — tocar]") } else if media_playable(&src, "") { alloc::format!("[Vídeo: {name} — assistir]") } else { alloc::format!("[Vídeo: {name} — baixar]") };
        self.flush();
        self.d.links.push(src);
        let size = self.style().size;
        self.runs.push(Run { text, color: 0xff1a_0dab, bold: true, italic: false, underline: true, size, link: self.d.links.len() as u16, field: 0, image: 0 });
        self.chars += 1;
        self.flush();
    }

    fn style(&self) -> &Style { &self.stack.last().unwrap().st }

    /// Propriedades de bloco derivadas da pilha no momento em que o bloco comeca.
    fn block_props(&self) -> (Kind, Align, Rgba, u8, Option<u32>, BoxModel) {
        let mut kind = Kind::Text;
        let mut indent = 0u8;
        let mut bg = 0;
        let mut item = false;
        for f in self.stack.iter().rev() {
            if !item {
                match f.name.as_str() {
                    "li" | "dt" | "dd" if kind == Kind::Text => { kind = Kind::Item; item = true; }
                    "pre" => { if kind == Kind::Text { kind = Kind::Pre; } }
                    "blockquote" => { if kind == Kind::Text { kind = Kind::Quote; } }
                    n if n.len() == 2 && n.starts_with('h') && n.as_bytes()[1].is_ascii_digit() && kind == Kind::Text => { kind = Kind::Heading(n.as_bytes()[1] - b'0'); }
                    _ => {}
                }
            }
            if bg == 0 && f.is_block && f.bg != 0 { bg = f.bg; }
            if matches!(f.name.as_str(), "ul" | "ol" | "blockquote" | "dd") { indent = indent.saturating_add(1); }
        }
        let ol = self.stack.iter().rev().find(|f| f.name == "li").and_then(|f| f.ol);
        let mut bx = self.stack.iter().rev().find(|f| f.is_block).map(|f| f.bx).unwrap_or_default();
        if let Some(parent) = self.stack.iter().rev().find(|f| f.bx.display == Some(Display::Flex)) {
            bx.flex_group = parent.flex_group;
            bx.flex = Some(FlexStyle {
                direction: parent.bx.flex.map(|v| v.direction).unwrap_or(FlexDirection::Row),
                justify: parent.bx.flex.map(|v| v.justify).unwrap_or(FlexJustify::Start),
                align: parent.bx.flex.map(|v| v.align).unwrap_or(FlexAlign::Stretch),
                wrap: parent.bx.flex.map(|v| v.wrap).unwrap_or(false),
                gap: parent.bx.flex.map(|v| v.gap).unwrap_or(0),
            });
        }
        (kind, self.style().align, bg, indent.min(8), ol, bx)
    }

    fn flush(&mut self) {
        // apara espaco nas pontas
        while let Some(last) = self.runs.last_mut() {
            if last.field != 0 || last.image != 0 { break; }
            let t = last.text.trim_end_matches(' ').len();
            last.text.truncate(t);
            if last.text.is_empty() { self.runs.pop(); } else { break; }
        }
        let had = !self.runs.is_empty();
        if had {
            if self.d.blocks.len() >= MAX_BLOCKS { self.d.cut = true; }
            else {
                let (kind, align, bg, indent, ol, bx) = self.block_props();
                let mut marker = String::new();
                if kind == Kind::Item {
                    marker = match ol { Some(n) => alloc::format!("{n}."), None => String::from("•") };
                }
                let runs = core::mem::take(&mut self.runs);
                self.d.blocks.push(Block { kind, align, bg, indent, marker, runs });
                self.d.boxes.push(bx);
            }
        }
        self.runs.clear();
        self.chars = 0;
        self.space = false;
    }

    fn push_text(&mut self, text: &str) {
        for c in text.chars() { self.push(c); }
    }
    fn push(&mut self, c: char) {
        if self.hid { return; }
        if c == '\n' && self.pre { self.flush_keep_empty(); return; }
        if c.is_whitespace() && !self.pre { if !self.runs.is_empty() { self.space = true; } return; }
        if c.is_control() { return; }
        if self.chars >= MAX_BLOCK_CHARS { return; }
        let st = self.style().clone();
        let mut out = String::new();
        if self.space && !self.pre && !self.runs.is_empty() { out.push(' '); }
        self.space = false;
        out.push(if c == '\t' { ' ' } else { c });
        self.chars += 1;
        if let Some(r) = self.runs.last_mut() {
            if r.color == st.color && r.bold == st.bold && r.italic == st.italic && r.underline == st.underline && r.size == st.size && r.link == st.link && r.field == 0 && r.image == 0 {
                r.text.push_str(&out);
                return;
            }
        }
        if self.runs.len() >= MAX_RUNS { return; }
        // espaco pendente pertence ao novo trecho sem estilo duplicado
        self.runs.push(Run { text: out, color: st.color, bold: st.bold, italic: st.italic, underline: st.underline, size: st.size, link: st.link, field: 0, image: 0 });
    }
    fn push_field(&mut self, n: u16) {
        if self.runs.len() >= MAX_RUNS { return; }
        let st = self.style().clone();
        self.runs.push(Run { text: String::from(" "), color: st.color, bold: false, italic: false, underline: false, size: st.size, link: 0, field: n, image: 0 });
        self.space = false;
        self.chars += 1;
    }
    /// Em `<pre>`, linha vazia tambem conta.
    fn flush_keep_empty(&mut self) {
        if self.runs.is_empty() && self.d.blocks.len() < MAX_BLOCKS {
            let (kind, align, bg, indent, _, bx) = self.block_props();
            self.d.blocks.push(Block { kind, align, bg, indent, marker: String::new(), runs: alloc::vec![plain_run(String::from(" "))] });
            self.d.boxes.push(bx);
        } else { self.flush(); }
    }
}

fn attr_value<'a>(attrs: &'a [(String, String)], k: &str) -> Option<&'a str> { attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()) }

/// Lê `nome=valor` (valor com aspas simples, duplas ou sem aspas) depois do nome da tag.
pub(crate) fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() && out.len() < 24 {
        while i < b.len() && (b[i].is_whitespace() || b[i] == '/') { i += 1; }
        let st = i;
        while i < b.len() && !b[i].is_whitespace() && b[i] != '=' && b[i] != '/' { i += 1; }
        if st == i { i += 1; continue; }
        let name: String = b[st..i].iter().collect::<String>().to_ascii_lowercase();
        while i < b.len() && b[i].is_whitespace() { i += 1; }
        let mut val = String::new();
        if i < b.len() && b[i] == '=' {
            i += 1;
            while i < b.len() && b[i].is_whitespace() { i += 1; }
            if i < b.len() && (b[i] == '"' || b[i] == '\'') {
                let q = b[i]; i += 1;
                while i < b.len() && b[i] != q { val.push(b[i]); i += 1; }
                i += 1;
            } else {
                while i < b.len() && !b[i].is_whitespace() { val.push(b[i]); i += 1; }
            }
        }
        out.push((name, decode(&val)));
    }
    out
}

pub(crate) fn decode(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut o = String::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '&' {
            let mut j = i + 1;
            while j < cs.len() && j - i <= 10 && cs[j] != ';' && !cs[j].is_whitespace() { j += 1; }
            if j < cs.len() && cs[j] == ';' {
                let name: String = cs[i + 1..j].iter().collect();
                if let Some(c) = entity(&name) { o.push(c); i = j + 1; continue; }
            }
        }
        o.push(cs[i]);
        i += 1;
    }
    o
}

/// Procura `pat` (minúsculo, ASCII) em `b` a partir de `from`, sem diferenciar caixa. Devolve um índice de byte.
fn find_ci(b: &[u8], from: usize, pat: &str) -> Option<usize> {
    let p = pat.as_bytes();
    if p.is_empty() || b.len() < p.len() || from > b.len() - p.len() { return None; }
    let first = p[0];
    let mut i = from;
    while i + p.len() <= b.len() {
        if b[i].to_ascii_lowercase() == first && b[i..i + p.len()].iter().zip(p).all(|(a, c)| a.to_ascii_lowercase() == *c) { return Some(i); }
        i += 1;
    }
    None
}

fn link_ok(h: &str) -> bool {
    let h = h.trim();
    let l = h.to_ascii_lowercase();
    !h.is_empty() && !h.starts_with('#') && !l.starts_with("javascript:") && !l.starts_with("mailto:") && !l.starts_with("tel:") && !l.starts_with("data:")
}

pub fn parse(bytes: &[u8]) -> Doc {
    let s = String::from_utf8_lossy(bytes);
    let s: &str = &s;
    // índices são de BYTE: todos os delimitadores (`<`, `>`, `&`, `;`, aspas) são ASCII, então nunca caem no meio de
    // uma letra UTF-8 (antes era um `Vec<char>`: 4 bytes por letra, pesado em páginas grandes)
    let cs = s.as_bytes();
    let root = Style { color: 0, bold: false, italic: false, underline: false, size: 100, align: Align::Left, link: 0 };
    let mut p = P { d: Doc::default(), sheet: Sheet::default(), stack: Vec::new(), runs: Vec::new(), chars: 0, space: false, pre: false, media: None, hid: false, next_flex_group: 1 };
    p.stack.push(Frame { name: String::from("#root"), el: El::default(), st: root, bg: 0, bx: BoxModel::default(), ol: None, hidden: false, is_block: true, form: 0, flex_group: 0 });

    // 1a passada: folhas de estilo (para que regras depois do uso ainda valham)
    let mut k = 0;
    while let Some(i) = find_ci(cs, k, "<style") {
        let Some(gt) = cs[i..].iter().position(|c| *c == b'>') else { break };
        let from = i + gt + 1;
        let end = find_ci(cs, from, "</style").unwrap_or(cs.len());
        p.sheet.add(&s[from..end]);
        k = end.max(from);
        if k >= cs.len() { break; }
    }

    let (mut i, mut in_title) = (0usize, false);
    let mut title = String::new();
    while i < cs.len() {
        let cb = cs[i];
        if cb == b'<' {
            if cs[i..].starts_with(b"<!--") {
                i = match find_ci(cs, i + 4, "-->") { Some(j) => j + 3, None => cs.len() };
                continue;
            }
            if cs.get(i + 1).is_some_and(|c| *c == b'!' || *c == b'?') { // doctype/declaracao
                i = match cs[i..].iter().position(|c| *c == b'>') { Some(j) => i + j + 1, None => cs.len() };
                continue;
            }
            // fim da tag, respeitando aspas
            let mut j = i + 1;
            let mut q = 0u8;
            while j < cs.len() && j - i < 4000 {
                let ch = cs[j];
                if q != 0 { if ch == q { q = 0; } } else if ch == b'"' || ch == b'\'' { q = ch; } else if ch == b'>' { break; }
                j += 1;
            }
            let closed = j < cs.len() && cs[j] == b'>';
            while j < cs.len() && !s.is_char_boundary(j) { j += 1; } // teto de 4000 bytes no meio de uma letra
            let tag: String = String::from(&s[i + 1..j.min(cs.len())]);
            i = if closed { j + 1 } else { j.min(cs.len()) };
            let closing = tag.starts_with('/');
            let body = tag.trim_start_matches('/');
            let name: String = body.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            if name.is_empty() { continue; }
            let attrs = if closing { Vec::new() } else { parse_attrs(&body[name.len()..]) };

            if closing {
                if name == "title" { in_title = false; }
                if name == "br" { continue; }
                let media_close = matches!(name.as_str(), "audio" | "video") && p.media.is_some();
                // fecha até o quadro correspondente (tags mal fechadas: descarta o que ficou aberto por cima)
                if let Some(pos) = p.stack.iter().rposition(|f| f.name == name) {
                    if pos > 0 {
                        let was_block = p.stack[pos..].iter().any(|f| f.is_block);
                        if was_block { p.flush(); }
                        p.stack.truncate(pos);
                        p.hid = p.stack.iter().any(|f| f.hidden);
                        p.pre = p.stack.iter().any(|f| f.name == "pre");
                    }
                }
                if media_close { p.emit_media(); }
                continue;
            }
            match name.as_str() {
                "textarea" if !p.stack.iter().any(|f| f.hidden) && p.d.fields.len() < MAX_FIELDS => {
                    // vira um campo de texto de uma linha (o conteúdo é o valor inicial)
                    let end = find_ci(cs, i, "</textarea").unwrap_or(cs.len());
                    let value = decode(&s[i..end]);
                    i = cs[end..].iter().position(|c| *c == b'>').map_or(cs.len(), |g| end + g + 1);
                    let size = attr_value(&attrs, "cols").and_then(|v| v.parse::<u16>().ok()).unwrap_or(30).clamp(6, 60);
                    let node = attr_value(&attrs, "data-njs").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                    let form = p.stack.last().unwrap().form;
                    p.d.fields.push(Field { form, kind: FieldKind::Text, name: String::from(attr_value(&attrs, "name").unwrap_or("").trim()), value, placeholder: String::from(attr_value(&attrs, "placeholder").unwrap_or("").trim()), size, node });
                    let n = p.d.fields.len() as u16;
                    p.push_field(n);
                    continue;
                }
                "script" | "noscript" | "template" | "svg" | "iframe" | "object" | "canvas" | "style" | "textarea" | "select" => {
                    let close = alloc::format!("</{name}");
                    i = match find_ci(cs, i, &close) { Some(j) => cs[j..].iter().position(|c| *c == b'>').map_or(cs.len(), |g| j + g + 1), None => cs.len() };
                    continue;
                }
                "title" => { in_title = true; continue; }
                "audio" | "video" => {
                    p.emit_media(); // <audio> anterior sem fechamento
                    let src = attr_value(&attrs, "src").map(str::trim).filter(|v| !v.is_empty() && !v.to_ascii_lowercase().starts_with("data:")).map(String::from);
                    p.media = Some((name == "video", src.clone(), src.filter(|v| media_playable(v, ""))));
                }
                "source" => {
                    if let Some(m) = p.media.as_mut() {
                        if let Some(src) = attr_value(&attrs, "src").map(str::trim).filter(|v| !v.is_empty() && !v.to_ascii_lowercase().starts_with("data:")) {
                            if m.1.is_none() { m.1 = Some(String::from(src)); }
                            if m.2.is_none() && media_playable(src, attr_value(&attrs, "type").unwrap_or("")) { m.2 = Some(String::from(src)); }
                        }
                    }
                    continue;
                }
                "br" => { if !p.stack.iter().any(|f| f.hidden) { if p.runs.is_empty() && p.pre { p.flush_keep_empty(); } else if p.runs.is_empty() { /* br solto: espaco vertical minimo ignorado */ } else { p.flush(); } } continue; }
                "hr" => {
                    p.flush();
                    if p.d.blocks.len() < MAX_BLOCKS && !p.stack.iter().any(|f| f.hidden) { p.d.blocks.push(Block { kind: Kind::Rule, align: Align::Left, bg: 0, indent: 0, marker: String::new(), runs: Vec::new() }); p.d.boxes.push(BoxModel::default()); }
                    continue;
                }
                "input" | "button" => {
                    let ty = attr_value(&attrs, "type").unwrap_or(if name == "button" { "submit" } else { "text" }).trim().to_ascii_lowercase();
                    let (fname, fval) = (attr_value(&attrs, "name").unwrap_or("").trim(), attr_value(&attrs, "value").unwrap_or(""));
                    let mut label = String::new();
                    if name == "button" {
                        let end = find_ci(cs, i, "</button").unwrap_or(cs.len());
                        let mut intag = false;
                        for ch in s[i..end].chars() { if ch == '<' { intag = true; } else if ch == '>' { intag = false; label.push(' '); } else if !intag { label.push(ch); } }
                        i = cs[end.min(cs.len())..].iter().position(|c| *c == b'>').map_or(cs.len(), |g| end + g + 1);
                        label = label.split_whitespace().collect::<Vec<_>>().join(" ");
                    }
                    let form = p.stack.last().unwrap().form;
                    let hidden = p.stack.iter().any(|f| f.hidden);
                    let node = attr_value(&attrs, "data-njs").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                    match ty.as_str() {
                        "hidden" => { if form != 0 && !fname.is_empty() && p.d.forms[form as usize - 1].hidden.len() < 32 { p.d.forms[form as usize - 1].hidden.push((String::from(fname), String::from(fval))); } }
                        "text" | "search" | "email" | "url" | "tel" | "number" | "" if name == "input" && !hidden && p.d.fields.len() < MAX_FIELDS => {
                            let size = attr_value(&attrs, "size").and_then(|v| v.parse::<u16>().ok()).unwrap_or(20).clamp(6, 60);
                            p.d.fields.push(Field { form, kind: FieldKind::Text, name: String::from(fname), value: String::from(fval), placeholder: String::from(attr_value(&attrs, "placeholder").unwrap_or("").trim()), size, node });
                            let n = p.d.fields.len() as u16;
                            p.push_field(n);
                        }
                        "submit" | "image" | "button" | "reset" if !hidden && p.d.fields.len() < MAX_FIELDS && (ty == "submit" || ty == "image" || node != 0) => {
                            // `type="button"`/`reset` só faz algo com JavaScript (`node`); sem ele o botão nem aparece
                            let kind = if ty == "submit" || ty == "image" { FieldKind::Submit } else { FieldKind::Button };
                            let lbl = if name == "button" && !label.is_empty() { label } else if !fval.trim().is_empty() { String::from(fval.trim()) } else if kind == FieldKind::Submit { String::from("Enviar") } else { String::from("OK") };
                            p.d.fields.push(Field { form, kind, name: String::from(fname), value: lbl, placeholder: String::new(), size: 0, node });
                            let n = p.d.fields.len() as u16;
                            p.push_field(n);
                        }
                        _ => {}
                    }
                    continue;
                }
                "img" => {
                    if !p.stack.iter().any(|f| f.hidden) {
                        let alt = attr_value(&attrs, "alt").unwrap_or("").trim();
                        let lbl = if alt.is_empty() { String::from("[imagem]") } else { alloc::format!("[{}]", alt.chars().take(80).collect::<String>()) };
                        let src = attr_value(&attrs, "src").unwrap_or("").trim();
                        let dim = |k: &str| attr_value(&attrs, k).and_then(|v| v.trim_end_matches("px").trim().parse::<u16>().ok()).unwrap_or(0);
                        if !src.is_empty() && !src.to_ascii_lowercase().starts_with("data:") && p.d.images.len() < MAX_IMAGES && p.runs.len() < MAX_RUNS {
                            p.d.images.push(ImageRef { src: String::from(src), alt: String::from(alt), w: dim("width"), h: dim("height") });
                            if p.space { if let Some(r) = p.runs.last_mut() { r.text.push(' '); } }
                            let st = p.style().clone();
                            p.runs.push(Run { text: lbl, color: 0xff70_7078, bold: false, italic: true, underline: false, size: st.size, link: st.link, field: 0, image: p.d.images.len() as u16 });
                            p.space = false;
                            p.chars += 1;
                        } else {
                            let mut st = p.style().clone();
                            st.color = 0xff70_7078; st.italic = true;
                            let save = p.stack.last().unwrap().st.clone();
                            p.stack.last_mut().unwrap().st = st;
                            p.push_text(&lbl);
                            p.stack.last_mut().unwrap().st = save;
                        }
                    }
                    continue;
                }
                _ => {}
            }
            if is_void(&name) { continue; }
            if p.stack.len() >= MAX_DEPTH { continue; }

            // estilo computado
            let parent = p.style().clone();
            let el = El { tag: name.clone(), id: String::from(attr_value(&attrs, "id").unwrap_or("")), class: String::from(attr_value(&attrs, "class").unwrap_or("")), attrs: attrs.clone() };
            let mut d = { let anc: Vec<&El> = p.stack[1..].iter().map(|f| &f.el).collect(); p.sheet.compute(&el, &anc) };
            if let Some(inline) = attr_value(&attrs, "style") { d.merge(&parse_decls(inline, parent.size)); }
            let mut st = parent.clone();
            match name.as_str() {
                "b" | "strong" | "th" => st.bold = true,
                "i" | "em" | "cite" | "dfn" | "var" => st.italic = true,
                "u" | "ins" => st.underline = true,
                "h1" => { st.bold = true; st.size = 200; }
                "h2" => { st.bold = true; st.size = 150; }
                "h3" => { st.bold = true; st.size = 117; }
                "h4" | "h5" | "h6" => { st.bold = true; }
                "small" => st.size = (parent.size * 5 / 6).max(40),
                "big" => st.size = (parent.size * 6 / 5).min(400),
                "center" => st.align = Align::Center,
                "code" | "kbd" | "samp" | "tt" => { st.color = if parent.color == 0 { 0xff9a_3412 } else { parent.color }; }
                "a" => {
                    if let Some(h) = attr_value(&attrs, "href").filter(|h| link_ok(h)) {
                        if p.d.links.len() < MAX_LINKS { p.d.links.push(String::from(h.trim())); st.link = p.d.links.len() as u16; st.underline = true; st.color = 0xff1a_0dab; }
                    }
                }
                _ => {}
            }
            // atributos legados
            if let Some(a) = attr_value(&attrs, "align") {
                match a.to_ascii_lowercase().as_str() { "center" => st.align = Align::Center, "right" => st.align = Align::Right, "left" => st.align = Align::Left, _ => {} }
            }
            if name == "font" { if let Some(c) = attr_value(&attrs, "color").and_then(parse_color) { st.color = c; } }
            let mut bg = attr_value(&attrs, "bgcolor").and_then(parse_color).unwrap_or(0);
            if let Some(c) = d.color { st.color = c; }
            if let Some(b) = d.bold { st.bold = b; }
            if let Some(it) = d.italic { st.italic = it; }
            if let Some(u) = d.underline { st.underline = u; }
            if let Some(sz) = d.size { st.size = sz; }
            if let Some(a) = d.align { st.align = a; }
            if let Some(b) = d.bg { bg = b; }
            let mut bx = BoxModel::default();
            apply_sides(&mut bx.margin, &d.margin);
            apply_sides(&mut bx.padding, &d.padding);
            apply_sides(&mut bx.border, &d.border);
            if let Some(v) = d.border_color { bx.border_color = v; }
            bx.width = d.width; bx.height = d.height;
            bx.display = d.display; bx.position = d.position.unwrap_or_default();
            bx.offset = [d.offset[0].unwrap_or(0), d.offset[1].unwrap_or(0)];
            if d.display == Some(Display::Flex) || d.flex_direction.is_some() || d.flex_justify.is_some() || d.flex_align.is_some() || d.flex_wrap.is_some() || d.flex_gap.is_some() {
                bx.flex = Some(FlexStyle { direction: d.flex_direction.unwrap_or_default(), justify: d.flex_justify.unwrap_or_default(), align: d.flex_align.unwrap_or_default(), wrap: d.flex_wrap.unwrap_or(false), gap: d.flex_gap.unwrap_or(0) });
            }
            // o texto de reserva dentro de <audio>/<video> ("seu navegador não suporta…") não aparece: vira o link do player
            let hidden = d.hidden == Some(true) || attrs.iter().any(|(k, _)| k == "hidden") || matches!(name.as_str(), "audio" | "video");
            let blk = match d.display {
                Some(Display::Inline) => false,
                Some(Display::Block | Display::InlineBlock | Display::Flex) => true,
                None => is_block(&name),
            };
            if blk { p.flush(); }
            if name == "body" || name == "html" { if bg != 0 { p.d.bg = bg; } bg = 0; }
            if name == "pre" { p.pre = true; }
            if matches!(name.as_str(), "td" | "th") { if let Some(r) = p.runs.last_mut() { r.text.push_str("  "); p.space = false; } }
            let mut ol = match name.as_str() { "ol" => Some(attr_value(&attrs, "start").and_then(|s| s.parse::<u32>().ok()).unwrap_or(1)), _ => None };
            if name == "li" {
                // numero deste item = contador da lista pai (so <ol>); o contador avanca
                let n = p.stack.len();
                ol = None;
                if let Some(f) = p.stack[..n].iter_mut().rev().find(|f| matches!(f.name.as_str(), "ul" | "ol")) {
                    if let Some(v) = f.ol { ol = Some(v); f.ol = Some(v + 1); }
                }
            }
            let flex_group = if bx.display == Some(Display::Flex) { let id = p.next_flex_group; p.next_flex_group = p.next_flex_group.wrapping_add(1).max(1); id } else { 0 };
            let mut form = p.stack.last().unwrap().form;
            if name == "form" && p.d.forms.len() < MAX_FORMS {
                let get = !attr_value(&attrs, "method").is_some_and(|m| m.trim().eq_ignore_ascii_case("post"));
                p.d.forms.push(Form { action: String::from(attr_value(&attrs, "action").unwrap_or("").trim()), get, hidden: Vec::new(), node: attr_value(&attrs, "data-njs").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0) });
                form = p.d.forms.len() as u16;
            }
            p.stack.push(Frame { name: name.clone(), el, st, bg, bx, ol, hidden, is_block: blk, form, flex_group });
            p.hid |= hidden;
            continue;
        }
        if cb == b'&' {
            let mut j = i + 1;
            while j < cs.len() && j - i <= 10 && cs[j] != b';' && !cs[j].is_ascii_whitespace() && cs[j] != b'<' { j += 1; }
            if j < cs.len() && cs[j] == b';' {
                if let Some(ch) = entity(&s[i + 1..j]) {
                    if in_title { title.push(ch); } else { p.push(ch); }
                    i = j + 1;
                    continue;
                }
            }
        }
        let c = if cb < 0x80 { cb as char } else { s[i..].chars().next().unwrap_or('\u{fffd}') };
        if in_title { if !c.is_control() && title.chars().count() < 120 { title.push(if c.is_whitespace() { ' ' } else { c }); } } else { p.push(c); }
        i += c.len_utf8();
    }
    p.emit_media();
    p.flush();
    let mut d = p.d;
    d.title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    d
}

#[cfg(test)]
mod tests;

/// C23: `<meta http-equiv="refresh" content="N; url=...">` do documento: `(segundos, endereço como está escrito)`.
/// O que está dentro de `<noscript>` é ignorado: o Fer roda JavaScript, e páginas como a do Google põem ali o desvio
/// para quem não roda ("ative o JavaScript"). Só olha os primeiros 256 KiB (o `<head>`). Sem endereço = recarregar a
/// própria página (`""`).
pub fn meta_refresh(b: &[u8]) -> Option<(u32, String)> {
    let b = &b[..b.len().min(256 * 1024)];
    let lower: Vec<u8> = b.iter().map(|c| c.to_ascii_lowercase()).collect();
    let (mut i, mut noscript) = (0usize, 0u32);
    while let Some(p) = lower[i..].iter().position(|&c| c == b'<') {
        let at = i + p;
        let rest = &lower[at..];
        let end = rest.iter().position(|&c| c == b'>').map_or(lower.len(), |e| at + e);
        if rest.starts_with(b"<noscript") { noscript += 1; }
        else if rest.starts_with(b"</noscript") { noscript = noscript.saturating_sub(1); }
        else if rest.starts_with(b"<body") { break; }
        else if noscript == 0 && rest.starts_with(b"<meta") {
            let tag = core::str::from_utf8(&b[at..end]).unwrap_or("");
            let tl = core::str::from_utf8(&lower[at..end]).unwrap_or("");
            if tl.contains("http-equiv") && tl.contains("refresh") {
                let val = attr(tag, "content")?;
                let (n, url) = match val.split_once(|c| c == ';' || c == ',') { Some((n, u)) => (n, u.trim()), None => (val.as_str(), "") };
                let secs = n.trim().split('.').next().unwrap_or("").parse::<u32>().ok()?;
                let url = url.strip_prefix("url").or_else(|| url.strip_prefix("URL")).or_else(|| url.strip_prefix("Url")).map(|r| r.trim_start().trim_start_matches('=').trim()).unwrap_or(url);
                return Some((secs, String::from(url.trim_matches(|c| c == '\'' || c == '"'))));
            }
        }
        i = end.max(at + 1);
        if i >= lower.len() { break; }
    }
    None
}

/// Valor de um atributo dentro de uma tag (aspas simples, duplas ou nenhuma).
fn attr(tag: &str, name: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(p) = low[from..].find(name) {
        let k = from + p;
        let before = low.as_bytes().get(k.wrapping_sub(1)).copied().unwrap_or(b' ');
        let after = &tag[k + name.len()..];
        let after_t = after.trim_start();
        if (before == b' ' || before == b'\t' || before == b'\n') && after_t.starts_with('=') {
            let v = after_t[1..].trim_start();
            return Some(match v.chars().next() {
                Some(q @ ('"' | '\'')) => v[1..].split(q).next().unwrap_or("").into(),
                _ => v.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("").into(),
            });
        }
        from = k + name.len();
    }
    None
}
