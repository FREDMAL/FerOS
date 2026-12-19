//! C3.193: o navegador desenha as páginas com o motor de CSS (`netcore::web`): caixas, cores de fundo, bordas
//! arredondadas, flex, grid, colunas e fontes de cada elemento, como num navegador.
//!
//! O resto do navegador não muda:
//! - o `Doc` (`netcore::html`) continua dono dos links, campos, formulários e imagens;
//! - os scripts falam com o `Doc`;
//! - o motor desenha, e as áreas de toque apontam para os índices do `Doc`, achados pelo endereço do link, pelo
//!   `src` da imagem e pela ordem/nome do campo.
//!
//! As folhas externas (`<link rel=stylesheet>`) são baixadas pelo `net-svc` como texto (modo `MODE_SCRIPT`), até
//! `MAX_SHEETS` por página. Cada uma que chega refaz o estilo.
//!
//! C3.195: imagens de fundo (repetidas e cortadas na caixa), imagens que só o CSS pede (`BTab::extra`, inclusive
//! `data:` em base64) e as fontes do Fer: FerUi, Ferlibri e FerCon conforme o `font-family` da página.
use super::*;
use alloc::rc::Rc;
use netcore::web::{self, Item, Prepared, R as WR};

/// Folhas externas pedidas por página.
pub(super) const MAX_SHEETS: usize = 12;
/// HTML maior que isto fica no desenho antigo (o motor faria o layout inteiro de uma vez).
pub(super) const MAX_WEB_HTML: usize = 3 << 20;
/// Imagens que só o CSS pede, por página (além das do `Doc`).
const MAX_EXTRA_IMGS: usize = 32;
/// Teto de ladrilhos de uma imagem de fundo repetida por quadro (ladrilho minúsculo numa caixa enorme).
const MAX_TILES: usize = 600;
/// Largura da janela em px CSS: o tamanho da página dividido pela escala da interface, dentro destes limites.
const MIN_VW: f32 = 360.0;
const MAX_VW: f32 = 1440.0;

#[derive(Clone)]
pub(super) enum CssState { Pending, Wait(u32), Ready(Rc<String>), Failed }

pub(super) struct WebView {
    /// (largura CSS, escala, versão das imagens, das folhas e do HTML).
    key: (u32, u32, u32, u32, u32),
    prep_key: (u32, u32, u32),
    prep: Rc<Prepared>,
    page: web::Page,
    /// índice do motor -> índice do `Doc` (+1; 0 = sem par)
    links: Vec<u16>,
    fields: Vec<Option<usize>>,
    imgs: Vec<Option<ImgSlot>>,
    pub at: f32,
}

/// Endereços das folhas externas da página, já resolvidos.
pub(super) fn scan_sheets(html: &[u8], page_url: &str) -> Vec<(String, CssState)> {
    let Ok(base) = netcore::Url::parse(page_url) else { return Vec::new() };
    let mut out: Vec<(String, CssState)> = Vec::new();
    for href in web::dom::stylesheet_links(html) {
        if out.len() >= MAX_SHEETS { break; }
        if let Ok(u) = netcore::resolve(&base, &href) {
            let s = u.to_string();
            if !out.iter().any(|(x, _)| *x == s) { out.push((s, CssState::Pending)); }
        }
    }
    out
}

/// Onde está a imagem de um item do motor: nas do `Doc` ou nas que só o CSS pediu.
#[derive(Clone, Copy)]
enum ImgSlot { Doc(usize), Extra(usize) }

fn img_state<'a>(t: &'a BTab, extra: &'a [(String, ImgState)], s: Option<ImgSlot>) -> Option<&'a ImgState> {
    match s? { ImgSlot::Doc(i) => t.imgs.get(i), ImgSlot::Extra(i) => extra.get(i).map(|e| &e.1) }
}

/// `data:image/...;base64,....` -> bytes (só base64; o resto não é imagem que o Fer decodifique).
pub(super) fn data_url_bytes(u: &str) -> Option<Vec<u8>> {
    let (head, data) = u.split_once(',')?;
    if !head.to_ascii_lowercase().ends_with(";base64") { return None; }
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in data.bytes() {
        let v = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' | b'-' => 62, b'/' | b'_' => 63, b'=' => break, _ => continue } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); acc &= (1 << bits) - 1; }
        if out.len() > 4 << 20 { return None; }
    }
    Some(out)
}

/// Mede o texto com as fontes do Fer, na escala da tela.
struct FontMeasure<'a> { fonts: &'a mut Fonts, scale: f32 }
fn weight(f: web::Font) -> Weight {
    match f {
        web::Font::Regular => Weight::Regular, web::Font::Bold => Weight::Bold, web::Font::Light => Weight::Light, web::Font::Mono => Weight::Mono,
        web::Font::Doc => Weight::Doc, web::Font::DocBold => Weight::DocBold,
    }
}
impl web::Measure for FontMeasure<'_> {
    fn width(&mut self, s: &str, size: f32, f: web::Font) -> f32 { self.fonts.width(weight(f), size * self.scale, s) / self.scale }
}

pub(super) fn usable(t: &BTab) -> bool { t.src.as_ref().is_some_and(|s| s.len() <= MAX_WEB_HTML && html::looks_like_html(s)) }

impl BrowserState {
    /// Pede a próxima folha externa pendente (aba atual primeiro). `true` se pediu uma.
    pub(super) fn next_css(&mut self) -> bool {
        if !self.css_engine || !self.has_slot() || self.net.state != 2 { return false; }
        let order: Vec<usize> = core::iter::once(self.cur).chain(0..self.tabs.len()).collect();
        let Some((ti, k)) = order.into_iter().find_map(|i| self.tabs.get(i).and_then(|t| t.css.iter().position(|c| matches!(c.1, CssState::Pending)).map(|k| (i, k)))) else { return false };
        let url = self.tabs[ti].css[k].0.clone();
        let tls_ok = self.net.tls || !url.starts_with("https:");
        if !tls_ok { self.tabs[ti].css[k].1 = CssState::Failed; self.tabs[ti].css_ver = self.tabs[ti].css_ver.wrapping_add(1); return true; }
        let id = self.send(np::MODE_SCRIPT, url, Vec::new());
        self.tabs[ti].css[k].1 = CssState::Wait(id);
        true
    }

    /// Resposta de uma folha externa. `true` se era uma.
    pub(super) fn css_done(&mut self, d: &np::Done, body: Option<&[u8]>) -> bool {
        for t in self.tabs.iter_mut() {
            if let Some(k) = t.css.iter().position(|c| matches!(c.1, CssState::Wait(id) if id == d.id)) {
                let ok = d.error == 0 && (200..300).contains(&d.status);
                t.css[k].1 = match body.filter(|_| ok) { Some(b) => CssState::Ready(Rc::new(String::from_utf8_lossy(b).into_owned())), None => CssState::Failed };
                t.css_ver = t.css_ver.wrapping_add(1);
                return true;
            }
        }
        false
    }
}

/// O índice do campo do `Doc` para cada campo do motor: pelo nó do script, senão pela ordem com o mesmo tipo e nome.
fn map_fields(page: &web::Page, doc: &Doc) -> Vec<Option<usize>> {
    let mut used = alloc::vec![false; doc.fields.len()];
    let mut next = 0usize;
    page.fields.iter().map(|f| {
        let kind = match f.kind { web::FieldKind::Text => html::FieldKind::Text, web::FieldKind::Submit => html::FieldKind::Submit, web::FieldKind::Button => html::FieldKind::Button };
        let hit = if f.node != 0 { doc.fields.iter().position(|d| d.node == f.node) } else { None }
            .or_else(|| (next..doc.fields.len()).chain(0..next).find(|&i| !used[i] && doc.fields[i].kind == kind && doc.fields[i].name == f.name));
        if let Some(i) = hit { used[i] = true; next = i + 1; }
        hit
    }).collect()
}

/// Desenha a página com o motor. Devolve `false` se não deu (o chamador usa o desenho antigo).
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, l: &Lay, st: &BrowserState, t: &BTab, doc: &Doc, status: u16, cut: bool) -> bool {
    // C32: a página é conteúdo: as cores, os cantos e as fontes dela não mudam com o estilo do sistema
    let (r0, f0) = (cv.raw, fonts.raw);
    cv.raw = true;
    fonts.raw = true;
    let ok = draw_page(cv, fonts, u, l, st, t, doc, status, cut);
    cv.raw = r0;
    fonts.raw = f0;
    ok
}

#[allow(clippy::too_many_arguments)]
fn draw_page(cv: &mut Canvas, fonts: &mut Fonts, u: f32, l: &Lay, st: &BrowserState, t: &BTab, doc: &Doc, status: u16, cut: bool) -> bool {
    let Some(src) = t.src.as_ref() else { return false };
    let vw = (l.page.w / u).clamp(MIN_VW, MAX_VW);
    let scale = l.page.w / vw;
    let vh = l.page.h / scale;
    let key = (vw as u32, scale.to_bits(), t.img_ver, t.css_ver, t.src_ver);
    let prep_key = (vw as u32, t.css_ver, t.src_ver);
    {
        let mut cache = t.web.borrow_mut();
        let stale = cache.as_ref().map(|c| c.key) != Some(key);
        // só imagens chegaram: segura o layout atual um instante (várias imagens viram um layout só)
        let only_imgs = cache.as_ref().is_some_and(|c| c.prep_key == prep_key && (c.key.0, c.key.1) == (key.0, key.1));
        if stale && (!only_imgs || st.now - cache.as_ref().map_or(0.0, |c| c.at) >= super::RELAYOUT_MIN_S) {
            let prep = match cache.as_ref().filter(|c| c.prep_key == prep_key) {
                Some(c) => c.prep.clone(),
                None => {
                    let ext: Vec<Rc<String>> = t.css.iter().filter_map(|(_, c)| if let CssState::Ready(s) = c { Some(s.clone()) } else { None }).collect();
                    let refs: Vec<&str> = ext.iter().map(|s| s.as_str()).collect();
                    let vp = web::Viewport { w: vw, h: vh };
                    let bytes: &[u8] = src;
                    match t.tree.as_deref() {
                        Some(tree) => Rc::new(jscore::stack::on_big_stack(|| web::prepare_tree(tree, &refs, vp))),
                        None => Rc::new(jscore::stack::on_big_stack(|| web::prepare(bytes, &refs, vp))),
                    }
                }
            };
            let extra = t.extra.borrow();
            let sizes = |s: &str| -> Option<(f32, f32)> {
                let st = match doc.images.iter().position(|im| im.src == s) { Some(i) => t.imgs.get(i), None => extra.iter().find(|e| e.0 == s).map(|e| &e.1) };
                match st { Some(ImgState::Ready(c)) => Some((c.w as f32, c.h as f32)), _ => None }
            };
            let page = {
                let mut m = FontMeasure { fonts, scale };
                let p = &*prep;
                jscore::stack::on_big_stack(|| web::layout(p, &mut m, &sizes))
            };
            let links = page.links.iter().map(|h| doc.links.iter().position(|d| d == h).map_or(0, |i| (i + 1).min(u16::MAX as usize) as u16)).collect();
            let fields = map_fields(&page, doc);
            drop(extra);
            // imagens que o `Doc` não conhece (fundos do CSS, `content: url()`, além do teto dele): fila própria
            {
                let mut ex = t.extra.borrow_mut();
                for im in &page.images {
                    if ex.len() >= MAX_EXTRA_IMGS { break; }
                    if !doc.images.iter().any(|d| d.src == im.src) && !ex.iter().any(|e| e.0 == im.src) { ex.push((im.src.clone(), ImgState::Pending)); }
                }
            }
            let ex = t.extra.borrow();
            let imgs = page.images.iter().map(|im| doc.images.iter().position(|d| d.src == im.src).map(ImgSlot::Doc)
                .or_else(|| ex.iter().position(|e| e.0 == im.src).map(ImgSlot::Extra))).collect();
            drop(ex);
            *cache = Some(WebView { key, prep_key, prep, page, links, fields, imgs, at: st.now });
        }
    }
    let cache = t.web.borrow();
    let Some(v) = cache.as_ref() else { return false };
    let page = &v.page;
    let paper = page.bg;
    cv.rrect(l.page, 0.0, Paint::Solid(col(if paper >> 24 == 0 { 0xffff_ffff } else { paper | 0xff00_0000 })), 1.0);
    let mut yy = l.page.y;
    let note_x = l.page.x + 12.0 * u;
    if status >= 400 || cut || doc.cut {
        let note = if status >= 400 { format!("HTTP {}", status) } else { String::from("Página cortada: não coube inteira no espaço livre do disco") };
        cv.text(fonts, Weight::Regular, 12.0 * u, &note, note_x, yy + 4.0 * u, Align::Left, rgb(0xc0, 0x60, 0x10));
        yy += 20.0 * u;
    }
    if let Some(n) = t.notice { cv.text(fonts, Weight::Regular, 12.0 * u, n, note_x, yy + 4.0 * u, Align::Left, rgb(0xc0, 0x60, 0x10)); yy += 20.0 * u; }
    let bottom = l.page.y + l.page.h;
    let view = (bottom - yy).max(1.0);
    let total = page.height * scale;
    t.metrics.set((total, view));
    let scroll = t.scroll.clamp(0.0, (total - view).max(0.0));
    let area = Rect::new(l.page.x, yy, l.page.w, bottom - yy);
    let clip0 = cv.get_clip();
    cv.clip_intersect(area);
    let (ox, oy) = (l.page.x, yy - scroll);
    let sr = |r: &WR| Rect::new(ox + r.x * scale, oy + r.y * scale, r.w * scale, r.h * scale);
    let mut hits = t.hits.borrow_mut();
    let mut fhits = t.fhits.borrow_mut();
    let vis = |r: Rect| -> Option<Rect> { let y1 = r.y.max(area.y); let y2 = (r.y + r.h).min(area.y + area.h); if y2 > y1 { Some(Rect::new(r.x, y1, r.w, y2 - y1)) } else { None } };
    let mut clips: Vec<(i32, i32, i32, i32)> = Vec::new();
    let dark_paper = dark(paper);
    let extra = t.extra.borrow();
    for it in &page.items {
        match it {
            Item::Nop => {}
            Item::PushClip(r) => { clips.push(cv.get_clip()); cv.clip_intersect(sr(r)); }
            Item::PopClip => { if let Some(c) = clips.pop() { cv.set_clip_raw(c); } }
            Item::Rect { r, color, radius, grad } => {
                let rc = sr(r);
                if rc.y > bottom || rc.y + rc.h < area.y || rc.w < 0.5 || rc.h < 0.5 { continue; }
                let paint = match grad { Some((a, b)) => Paint::VGrad(col(*a), col(*b)), None => Paint::Solid(col(*color)) };
                cv.rrect(rc, radius * scale, paint, 1.0);
            }
            Item::Border { r, w, c, radius } => {
                let rc = sr(r);
                if rc.y > bottom || rc.y + rc.h < area.y { continue; }
                let uniform = w.iter().all(|x| (x - w[0]).abs() < 0.01) && c.iter().all(|x| *x == c[0]);
                if uniform && w[0] > 0.0 {
                    let th = (w[0] * scale).max(1.0);
                    cv.rrect_stroke(Rect::new(rc.x + th * 0.5, rc.y + th * 0.5, rc.w - th, rc.h - th), (radius * scale - th * 0.5).max(0.0), th, col(c[0]));
                } else {
                    let (t0, t1, t2, t3) = (w[0] * scale, w[1] * scale, w[2] * scale, w[3] * scale);
                    let edge = |cv: &mut Canvas, r: Rect, k: usize| if r.w > 0.0 && r.h > 0.0 && c[k] >> 24 != 0 { cv.rrect(r, 0.0, Paint::Solid(col(c[k])), 1.0); };
                    if t0 > 0.0 { edge(cv, Rect::new(rc.x, rc.y, rc.w, t0.max(1.0)), 0); }
                    if t2 > 0.0 { edge(cv, Rect::new(rc.x, rc.y + rc.h - t2.max(1.0), rc.w, t2.max(1.0)), 2); }
                    if t3 > 0.0 { edge(cv, Rect::new(rc.x, rc.y, t3.max(1.0), rc.h), 3); }
                    if t1 > 0.0 { edge(cv, Rect::new(rc.x + rc.w - t1.max(1.0), rc.y, t1.max(1.0), rc.h), 1); }
                }
            }
            Item::Text { x, y, size, font, color, text, underline, strike, link, w } => {
                let px = size * scale;
                let (tx, ty) = (ox + x * scale, oy + y * scale);
                if ty > bottom || ty + px * 1.4 < area.y { continue; }
                let c = col(*color);
                cv.text(fonts, weight(*font), px, text, tx, ty, Align::Left, c);
                let tw = w * scale;
                if *underline { cv.line(tx, ty + px * 1.08, tx + tw, ty + px * 1.08, (px / 14.0).max(1.0), c); }
                if *strike { cv.line(tx, ty + px * 0.62, tx + tw, ty + px * 0.62, (px / 14.0).max(1.0), c); }
                if *link != 0 {
                    if let Some(&id) = v.links.get(*link as usize - 1) { if id != 0 { if let Some(r) = vis(Rect::new(tx, ty, tw, px * 1.25)) { hits.push((r, id)); } } }
                }
            }
            Item::Image { r, img, link } => {
                let rc = sr(r);
                if rc.y > bottom || rc.y + rc.h < area.y { continue; }
                let di = v.imgs.get(*img as usize - 1).copied().flatten();
                match img_state(t, &extra, di) {
                    Some(ImgState::Ready(c)) => cv.blit_scaled(c, rc, 0.0, 1.0),
                    _ => cv.rrect(rc, 2.0 * u, Paint::Solid(if dark_paper { rgb(0x3a, 0x3a, 0x40) } else { rgb(0xe8, 0xea, 0xed) }), 1.0),
                }
                if *link != 0 { if let Some(&id) = v.links.get(*link as usize - 1) { if id != 0 { if let Some(vr) = vis(rc) { hits.push((vr, id)); } } } }
            }
            Item::BgImage { r, clip, img, size, pos, rx, ry } => {
                let cr = sr(clip);
                if cr.y > bottom || cr.y + cr.h < area.y || cr.w < 0.5 || cr.h < 0.5 { continue; }
                let di = v.imgs.get(*img as usize - 1).copied().flatten();
                let Some(ImgState::Ready(c)) = img_state(t, &extra, di) else { continue };
                let tile = web::bg_tile(*r, (c.w as f32, c.h as f32), *size, *pos);
                let tr = sr(&tile);
                if tr.w < 0.5 || tr.h < 0.5 { continue; }
                let c0 = cv.get_clip();
                cv.clip_intersect(cr);
                cv.clip_intersect(area);
                // ladrilhos: a partir do primeiro, para trás e para frente até cobrir a caixa (só o que aparece)
                let span = |start: f32, len: f32, lo: f32, hi: f32, rep: bool| -> (f32, usize) {
                    if !rep { return (start, 1); }
                    let first = start - ((start - lo) / len).ceil().max(0.0) * len;
                    (first, (((hi - first) / len).ceil().max(1.0)) as usize)
                };
                // ladrilhos em pixels inteiros, encostados uns nos outros: sem a borda meio-transparente de cada cópia
                // (que viraria uma grade de linhas finas)
                let snap = |x0: f32, y0: f32, w: f32, h: f32, i: usize, j: usize| -> Rect {
                    let (xa, xb) = ((x0 + i as f32 * w).round(), (x0 + (i + 1) as f32 * w).round());
                    let (ya, yb) = ((y0 + j as f32 * h).round(), (y0 + (j + 1) as f32 * h).round());
                    Rect::new(xa, ya, (xb - xa).max(1.0), (yb - ya).max(1.0))
                };
                let vis_top = cr.y.max(area.y);
                let vis_bot = (cr.y + cr.h).min(area.y + area.h);
                let (x0, nx) = span(tr.x, tr.w, cr.x, cr.x + cr.w, *rx);
                let (y0, ny) = span(tr.y, tr.h, vis_top, vis_bot, *ry);
                if nx.saturating_mul(ny) <= MAX_TILES {
                    for j in 0..ny { for i in 0..nx { cv.blit_scaled(c, snap(x0, y0, tr.w, tr.h, i, j), 0.0, 1.0); } }
                } else {
                    // ladrilho pequeno numa caixa grande: junta kx x ky ladrilhos num só (menos cópias por quadro)
                    let (kx, ky) = (nx.div_ceil(24).max(1), ny.div_ceil(24).max(1));
                    let (bw, bh) = (c.w * kx, c.h * ky);
                    if bw <= 2048 && bh <= 2048 {
                        let mut px = alloc::vec![0u32; bw * bh];
                        for y in 0..bh { let src = &c.px[(y % c.h) * c.w..(y % c.h + 1) * c.w]; for x in 0..kx { px[y * bw + x * c.w..y * bw + (x + 1) * c.w].copy_from_slice(src); } }
                        let big = Canvas::from_px(bw, bh, px);
                        let (bwf, bhf) = (tr.w * kx as f32, tr.h * ky as f32);
                        for j in 0..ny.div_ceil(ky) { for i in 0..nx.div_ceil(kx) { cv.blit_scaled(&big, snap(x0, y0, bwf, bhf, i, j), 0.0, 1.0); } }
                    }
                }
                cv.set_clip_raw(c0);
            }
            Item::Hit { r, link } => {
                if let Some(&id) = v.links.get(*link as usize - 1) { if id != 0 { if let Some(vr) = vis(sr(r)) { hits.push((vr, id)); } } }
            }
            Item::Field { r, field, size, color } => {
                let rc = sr(r);
                let Some(fi) = v.fields.get(*field as usize).copied().flatten() else { continue };
                if let Some(vr) = vis(rc) { fhits.push((vr, fi)); }
                if *size <= 0.0 { continue; } // botão: o rótulo já veio do CSS
                let f = &doc.fields[fi];
                if f.kind != html::FieldKind::Text { continue; }
                let focused = t.focus == Some(fi);
                let px = size * scale;
                let val = t.vals.get(fi).map(String::as_str).unwrap_or("");
                let (txt, c) = if val.is_empty() { (f.placeholder.as_str(), col(0xff75_7575)) } else { (val, col(*color)) };
                let shown = fit_tail(fonts, px, txt, (rc.w - 4.0 * u).max(1.0), focused && !val.is_empty());
                let ty = rc.y + (rc.h - px * 1.2) * 0.5;
                let c0 = cv.get_clip();
                cv.clip_intersect(rc);
                cv.text(fonts, Weight::Regular, px, &shown, rc.x, ty, Align::Left, c);
                if focused {
                    let cw = if val.is_empty() { 0.0 } else { fonts.width(Weight::Regular, px, &shown) };
                    cv.line(rc.x + cw + 1.0, ty, rc.x + cw + 1.0, ty + px * 1.2, 1.4 * u, ACCENT);
                }
                cv.set_clip_raw(c0);
            }
        }
    }
    while let Some(c) = clips.pop() { cv.set_clip_raw(c); }
    cv.set_clip_raw(clip0);
    if let Some((track, thumb)) = scrollbar(l.page, u, total, view, scroll) {
        let active = matches!(st.drag, Some(BDrag::Bar { .. })) || t.vel.abs() > 1.0 || matches!(st.drag, Some(BDrag::Page { moved: true, .. }));
        let (wd, a) = if matches!(st.drag, Some(BDrag::Bar { .. })) { (8.0 * u, 200) } else if active { (5.0 * u, 150) } else { (4.0 * u, 90) };
        let base = if dark_paper { (255, 255, 255) } else { (0, 0, 0) };
        cv.rrect(Rect::new(track.x + track.w - wd, track.y, wd, track.h), wd * 0.5, Paint::Solid(argb(if active { 30 } else { 14 }, base.0, base.1, base.2)), 1.0);
        cv.rrect(Rect::new(thumb.x + thumb.w - wd, thumb.y, wd, thumb.h), wd * 0.5, Paint::Solid(argb(a, base.0, base.1, base.2)), 1.0);
    }
    true
}

impl WebView {
    #[cfg(test)]
    pub(super) fn items_len(&self) -> usize { self.page.items.len() }
    #[cfg(test)]
    pub(super) fn page_has_text(&self, t: &str) -> bool { self.page.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text.contains(t))) }
}

/// A página no motor ficou velha (imagens, folhas ou HTML novos): precisa redesenhar.
pub(super) fn stale(t: &BTab) -> bool {
    t.web.borrow().as_ref().is_some_and(|c| (c.key.2, c.key.3, c.key.4) != (t.img_ver, t.css_ver, t.src_ver))
}
