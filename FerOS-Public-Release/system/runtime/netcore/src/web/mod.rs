//! Motor de páginas com CSS de verdade (C3.193).
//!
//! Até a C3.192 o navegador lia o HTML como uma lista de parágrafos de texto: cores, negrito e alguns tamanhos, mas
//! nada de caixas. Os sites apareciam "como escrita". Este motor faz o caminho de um navegador:
//! 1. HTML -> árvore ([`dom`]);
//! 2. CSS da página (`<style>`, `<link rel=stylesheet>` baixado, `style=`) + a folha padrão do navegador
//!    -> estilo de cada elemento ([`css`], [`style`]);
//! 3. caixas -> posições ([`layout`]): bloco, linha, flex, grid, tabela, flutuantes (com o texto contornando) e
//!    posicionadas;
//! 4. uma lista do que desenhar (retângulos, bordas, textos, imagens, campos, links), em px CSS.
//!
//! Tudo aqui é lógica pura (sem tela, sem rede), testada no host. Quem desenha (o navegador em `fer-core`) mede o
//! texto com as fontes dele e pinta a lista.
pub mod css;
pub mod dom;
pub mod layout;
pub mod style;

use alloc::string::String;
use alloc::vec::Vec;

pub use css::Viewport;
pub use layout::{bg_tile, BgLen, BgSize, FieldKind, Font, Item, Measure, Page, WebField, WebImage, R};

/// Documento já com estilos calculados (refazer só o layout é barato: imagens chegando, largura igual).
pub struct Prepared {
    pub dom: dom::Dom,
    pub styled: style::Styled,
    pub vp: Viewport,
    pub title: String,
    /// Folhas externas (`<link rel=stylesheet>`) como escritas na página.
    pub sheets: Vec<String>,
}

/// Lê o HTML e calcula os estilos. `external`: o texto das folhas externas já baixadas, na ordem da página.
pub fn prepare(html: &[u8], external: &[&str], vp: Viewport) -> Prepared { prepare_dom(dom::parse(html), external, vp) }

/// C24 (um DOM só): prepara direto a árvore que os scripts montaram, sem análise de novo.
pub fn prepare_tree(t: &html5::Tree, external: &[&str], vp: Viewport) -> Prepared { prepare_dom(dom::from_tree(t), external, vp) }

fn prepare_dom(mut dom: dom::Dom, external: &[&str], vp: Viewport) -> Prepared {
    let mut ua = css::Sheet::default();
    ua.add(style::UA_CSS, vp);
    let mut author = css::Sheet::default();
    for e in external { author.add(e, vp); }
    for s in &dom.styles { author.add(s, vp); }
    let mut styled = style::compute(&dom, &ua, &author, vp);
    // `::before`/`::after` entram na árvore como filhos de verdade (o layout não precisa saber deles)
    style::insert_pseudos(&mut dom, &mut styled);
    let title = dom.title.clone();
    let sheets = dom.sheets.clone();
    Prepared { dom, styled, vp, title, sheets }
}

/// Faz o layout de um documento preparado.
pub fn layout(p: &Prepared, m: &mut dyn Measure, img_size: &dyn Fn(&str) -> Option<(f32, f32)>) -> Page {
    let vp = p.vp;
    let mut ctx = layout::Ctx::new(&p.dom, &p.styled.styles, m, vp, img_size);
    let root = p.dom.nodes[0].children.iter().copied().find(|&c| p.dom.is_element(c) && p.dom.tag(c) == "html")
        .or_else(|| p.dom.nodes[0].children.iter().copied().find(|&c| p.dom.is_element(c)));
    let mut height = 0.0f32;
    if let Some(r) = root {
        let d = ctx.block(r, 0.0, 0.0, vp.w, None, Some(vp.h));
        height = d.h;
    } else {
        // só texto solto
        let s = style::Style { display: style::Display::Block, ..style::Style::initial() };
        let _ = s;
    }
    let mut page = core::mem::take(&mut ctx.page);
    // o que passou da altura (absolutos, margens) também conta para a rolagem
    for it in &page.items {
        let bottom = match it {
            Item::Rect { r, .. } | Item::Border { r, .. } | Item::Image { r, .. } | Item::Field { r, .. } | Item::BgImage { clip: r, .. } => r.y + r.h,
            Item::Text { y, size, .. } => y + size * 1.3,
            _ => 0.0,
        };
        if bottom.is_finite() { height = height.max(bottom); }
    }
    page.width = vp.w;
    page.height = height.max(1.0);
    page.bg = canvas_bg(p);
    page
}

/// Fundo da tela: o do `<html>` ou, se não tiver, o do `<body>` (como os navegadores propagam).
fn canvas_bg(p: &Prepared) -> u32 {
    let find = |tag: &str| (0..p.dom.nodes.len()).find(|&n| p.dom.tag(n) == tag).and_then(|n| p.styled.styles[n].as_ref()).map(|s| s.bg).filter(|c| c >> 24 != 0);
    find("html").or_else(|| find("body")).unwrap_or(0xffff_ffff)
}

/// Atalho: prepara e faz o layout de uma vez.
pub fn render(html: &[u8], external: &[&str], vp: Viewport, m: &mut dyn Measure, img_size: &dyn Fn(&str) -> Option<(f32, f32)>) -> (Prepared, Page) {
    let p = prepare(html, external, vp);
    let page = layout(&p, m, img_size);
    (p, page)
}

#[cfg(test)]
mod tests;
