//! O compositor: redesenha só o **dano**, de cima para baixo, recortando cada janela pela parte que ainda falta pintar.
//! Assim nenhum pixel é pintado duas vezes e uma janela coberta não custa nada (`BView` com recorte de região).
use crate::decor::{self, Canvas};
use crate::desktop::Desktop;
use crate::region::Region;

/// O buffer de conteúdo de uma janela (área clonada do cliente ou buffer do próprio servidor).
pub struct Buf<'a> { pub px: &'a [u32], pub w: i32, pub h: i32, pub stride: usize }

pub trait Buffers { fn buffer(&self, id: u32) -> Option<Buf<'_>>; }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComposeStats { pub windows_drawn: u32, pub pixels: i64, pub background_pixels: i64 }

/// C3.176: o que cada janela tem de pintar neste quadro (regiões **disjuntas**: a parte do dano que é dela e que
/// nenhuma janela acima cobre) e o que sobra para o fundo. Como as partes não se tocam, cada janela pode ser pintada
/// pela própria thread ao mesmo tempo que as outras (o `ServerWindow` do BeOS).
#[derive(Clone, Debug, Default)]
pub struct Plan { pub parts: alloc::vec::Vec<(u32, Region)>, pub background: Region }

pub fn plan(d: &Desktop, damage: &Region, screen: crate::region::Rect) -> Plan {
    let mut p = Plan::default();
    let mut rest = damage.intersect_rect(screen);
    for w in d.visible().iter().rev() {
        if rest.is_empty() { break; }
        let shape = d.shape(w.id);
        let part = rest.intersect_region(&shape);
        rest.subtract_region(&shape);
        if !part.is_empty() { p.parts.push((w.id, part)); }
    }
    p.background = rest;
    p
}

/// Pinta a parte `part` da janela `id` (moldura, abas e conteúdo) — o trabalho de uma thread de janela.
pub fn draw_window(cv: &mut Canvas, d: &Desktop, id: u32, buf: Option<Buf<'_>>, part: &Region) -> i64 {
    let Some(w) = d.get(id) else { return 0 };
    let mut px = 0;
    for clip in part.rects() {
        px += clip.area();
        decor::draw_frame(cv, d, w, *clip);
        let c = w.content;
        let inside = clip.intersect(&c);
        if inside.is_empty() { continue; }
        match &buf {
            Some(b) => {
                let (vw, vh) = (c.w.min(b.w), c.h.min(b.h));
                cv.blit(b.px, vw, vh, b.stride, c.x, c.y, inside);
                // conteudo maior que o buffer (nao deveria): o resto fica escuro
                if vw < c.w { cv.fill(crate::region::Rect::new(c.x + vw, c.y, c.w - vw, c.h), inside, 0x00202020); }
                if vh < c.h { cv.fill(crate::region::Rect::new(c.x, c.y + vh, c.w, c.h - vh), inside, 0x00202020); }
            }
            None => cv.fill(c, inside, 0x00202020),
        }
    }
    px
}

/// Pinta `damage` no `cv` numa thread só. `background` desenha o fundo nas partes que nenhuma janela cobre.
pub fn compose(cv: &mut Canvas, d: &Desktop, bufs: &dyn Buffers, damage: &Region, background: &mut dyn FnMut(&mut Canvas, crate::region::Rect)) -> ComposeStats {
    let mut st = ComposeStats::default();
    let p = plan(d, damage, cv.bounds());
    for (id, part) in &p.parts {
        st.windows_drawn += 1;
        st.pixels += draw_window(cv, d, *id, bufs.buffer(*id), part);
    }
    for r in p.background.rects() { st.background_pixels += r.area(); background(cv, *r); }
    st
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::region::Rect;
    use std::vec;
    use std::vec::Vec;

    struct Solid(Vec<(u32, Vec<u32>, i32, i32)>);
    impl Buffers for Solid {
        fn buffer(&self, id: u32) -> Option<Buf<'_>> { self.0.iter().find(|b| b.0 == id).map(|b| Buf { px: &b.1, w: b.2, h: b.3, stride: b.2 as usize }) }
    }

    #[test]
    fn composes_top_down_without_overdraw_and_respects_clipping() {
        let mut d = Desktop::new(Rect::new(0, 0, 640, 400));
        let a = d.add(1, "A", 200, 120);
        let b = d.add(2, "B", 200, 120);
        let bufs = Solid(vec![(a, vec![0x00AA0000; 200 * 120], 200, 120), (b, vec![0x0000BB00; 200 * 120], 200, 120)]);
        let mut px = vec![0u32; 640 * 400];
        let mut cv = Canvas::new(&mut px, 640, 400, 640);
        let damage = d.take_damage();
        let st = compose(&mut cv, &d, &bufs, &damage, &mut |cv, r| cv.fill(r, r, decor::DESKTOP));
        let (ca, cb) = (d.get(a).unwrap().content, d.get(b).unwrap().content);
        let at = |x: i32, y: i32| px[y as usize * 640 + x as usize];
        assert_eq!(at(ca.x + 2, ca.y + 2), 0x00AA0000, "A visivel fora da sobreposicao");
        let o = ca.intersect(&cb);
        assert_eq!(at(o.right() - 2, o.bottom() - 2), 0x0000BB00, "B por cima de A");
        assert_eq!(at(639, 399), decor::DESKTOP);
        assert_eq!(st.pixels + st.background_pixels, 640 * 400, "cada pixel pintado exatamente uma vez");
        // dano pequeno so dentro de A: so A e desenhada
        let mut d2 = d.clone();
        d2.invalidate(a, Rect::new(1, 1, 10, 10));
        let damage = d2.take_damage();
        let mut px2 = vec![0u32; 640 * 400];
        let mut cv = Canvas::new(&mut px2, 640, 400, 640);
        let st = compose(&mut cv, &d2, &bufs, &damage, &mut |cv, r| cv.fill(r, r, decor::DESKTOP));
        assert_eq!((st.windows_drawn, st.pixels, st.background_pixels), (1, 100, 0));
    }

    #[test]
    fn plan_parts_are_disjoint_and_cover_the_damage_exactly_once() {
        let mut d = Desktop::new(Rect::new(0, 0, 640, 400));
        let ids: Vec<u32> = (0..4).map(|i| d.add(i, "J", 220, 140)).collect();
        d.set_edge(ids[1], Some(crate::desktop::Edge::Right));
        let damage = Region::from_rect(Rect::new(0, 0, 640, 400));
        let p = plan(&d, &damage, Rect::new(0, 0, 640, 400));
        let mut all: Vec<Rect> = p.parts.iter().flat_map(|(_, g)| g.rects().iter().copied()).collect();
        all.extend(p.background.rects().iter().copied());
        for i in 0..all.len() { for j in i + 1..all.len() { assert!(all[i].intersect(&all[j]).is_empty(), "partes se sobrepoem"); } }
        assert_eq!(all.iter().map(|r| r.area()).sum::<i64>(), 640 * 400);
        // pintar as partes em qualquer ordem (como threads) da o mesmo que a passada unica
        let bufs = Solid(ids.iter().map(|&i| (i, vec![0x0010_0000 * i; 220 * 140], 220, 140)).collect());
        let mut one = vec![0u32; 640 * 400];
        compose(&mut Canvas::new(&mut one, 640, 400, 640), &d, &bufs, &damage, &mut |cv, r| cv.fill(r, r, decor::DESKTOP));
        let mut par = vec![0u32; 640 * 400];
        let mut cv = Canvas::new(&mut par, 640, 400, 640);
        for (id, part) in p.parts.iter().rev() { draw_window(&mut cv, &d, *id, bufs.buffer(*id), part); }
        for r in p.background.rects() { cv.fill(*r, *r, decor::DESKTOP); }
        assert!(one == par);
    }

    #[test]
    fn screen_format_converts_colors_and_brightness() {
        let mut px = vec![0u32; 4];
        let mut cv = Canvas::new(&mut px, 2, 2, 2);
        cv.fmt = decor::PixFmt { red: 0, green: 8, blue: 16, bright: 128 };
        cv.fill(Rect::new(0, 0, 1, 1), Rect::new(0, 0, 2, 2), 0x00FF_8040);
        cv.blit(&[0x0000_00FF], 1, 1, 1, 1, 0, Rect::new(0, 0, 2, 2));
        cv.blit_raw(&[0x0012_3456], 1, 1, 1, 0, 1, Rect::new(0, 0, 2, 2));
        assert_eq!(px[0], 0x0020_407F, "RGB -> BGR com metade do brilho");
        assert_eq!(px[1], 0x007F_0000);
        assert_eq!(px[2], 0x0012_3456, "camada da GUI vai crua");
    }

    #[test]
    fn edge_tabs_are_painted_on_the_chosen_edge() {
        let mut d = Desktop::new(Rect::new(0, 0, 640, 400));
        let a = d.add(1, "TESTE", 200, 120);
        d.set_edge(a, Some(crate::desktop::Edge::Left));
        let bufs = Solid(vec![(a, vec![0x00112233; 200 * 120], 200, 120)]);
        let mut px = vec![0u32; 640 * 400];
        let mut cv = Canvas::new(&mut px, 640, 400, 640);
        d.focus = Some(a);
        let damage = Region::from_rect(Rect::new(0, 0, 640, 400));
        compose(&mut cv, &d, &bufs, &damage, &mut |cv, r| cv.fill(r, r, decor::DESKTOP));
        let t = d.tabs(a)[0].1;
        assert_eq!(px[(t.y + 2) as usize * 640 + (t.x + 2) as usize], decor::TAB_ACTIVE, "aba amarela (em foco) na borda esquerda");
        assert_eq!(px[(t.y - 3) as usize * 640 + (t.x + 2) as usize], decor::DESKTOP, "acima da aba e fundo");
    }
}
