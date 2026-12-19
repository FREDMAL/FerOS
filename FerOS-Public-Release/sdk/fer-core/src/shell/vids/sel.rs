//! C27.5: **escolher e agir** na biblioteca do Vídeos, do mesmo jeito do Arquivos:
//!
//! * um toque **seleciona** a capa; o **segundo toque nela abre** o vídeo (clicar duas vezes);
//! * **segurar** uma capa a marca, mostra um **quadradinho** em cada capa e abre o menu (Abrir, Copiar, Favoritar,
//!   Selecionar tudo, Excluir). Com os quadradinhos à vista, cada toque marca ou desmarca;
//! * **segurar e arrastar** passa pelas capas e marca todas as que o dedo tocar (perto da borda a lista rola);
//! * a barra de baixo vira a barra de seleção.
//!
//! "Copiar" põe os arquivos na área de transferência do **Arquivos** (lá, "Colar aqui"). "Excluir" pede confirmação e
//! usa a mesma tarefa do Arquivos, na interface.
use super::*;
use crate::filesproto as fp;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::shell) enum VAct { Open, Copy, Fav, SelectAll, Delete, DeleteConfirm, Cancel, Close }

impl VAct {
    fn label(self, all: bool, fav: bool) -> &'static str {
        match self {
            VAct::Open => "Abrir",
            VAct::Copy => "Copiar",
            VAct::Fav => if fav { "Tirar dos favoritos" } else { "Favoritar" },
            VAct::SelectAll => if all { "Desmarcar tudo" } else { "Selecionar tudo" },
            VAct::Delete => "Excluir",
            VAct::DeleteConfirm => "Excluir de vez",
            VAct::Cancel => "Cancelar",
            VAct::Close => "",
        }
    }
}

pub(in crate::shell) struct VMenu { pub at: (f32, f32), pub acts: Vec<VAct> }
/// Dedo parado numa capa: quando começou, onde, e se já "pegou"; `base` = o que estava marcado antes do arrasto.
pub(in crate::shell) struct VHeld { pub t0: f32, pub path: String, pub x: f32, pub y: f32, pub picked: bool, pub sweep: bool, pub last: (f32, f32) }

#[derive(Default)]
pub(in crate::shell) struct VSel {
    /// Capa selecionada por um toque (o próximo toque nela abre).
    pub sel: Option<String>,
    pub multi: bool,
    pub marks: Vec<String>,
    pub menu: Option<VMenu>,
    pub held: Option<VHeld>,
    hinted: bool,
}

impl VSel {
    pub fn clear(&mut self) { self.multi = false; self.marks.clear(); self.menu = None; self.held = None; }
}

const MENU_W: f32 = 250.0;
const ROW_H: f32 = 48.0;
const DANGER: Color = rgb(0xff, 0x6b, 0x6b);
const ROXO: Color = rgb(0x9b, 0x4d, 0xf5);

fn menu_geom(u: f32, body: Rect, m: &VMenu) -> (Rect, Vec<Rect>) {
    let (w, ih, pad) = (MENU_W * u, ROW_H * u, 6.0 * u);
    let h = m.acts.len() as f32 * ih + 2.0 * pad;
    let x = m.at.0.min(body.x + body.w - w - 8.0 * u).max(body.x + 8.0 * u);
    let y = m.at.1.min(body.y + body.h - h - 8.0 * u).max(body.y + 8.0 * u);
    (Rect::new(x, y, w, h), (0..m.acts.len()).map(|i| Rect::new(x + pad, y + pad + i as f32 * ih, w - 2.0 * pad, ih)).collect())
}

/// Botões da barra de seleção, na linha da barra de baixo: ✕ à esquerda, os outros à direita.
pub(in crate::shell) fn sel_bar(l: &VLay, u: f32) -> [(Rect, VAct); 5] {
    let (h, y) = (38.0 * u, l.bar.cy() - 19.0 * u);
    let ws = [148.0, 92.0, 108.0, 92.0].map(|w| w * u);
    let gap = 10.0 * u;
    let mut x = l.bar.x + l.bar.w - 16.0 * u - ws.iter().sum::<f32>() - 3.0 * gap;
    let mut r = [(Rect::new(l.bar.x + 12.0 * u, y, h, h), VAct::Close); 5];
    for (i, (w, a)) in ws.into_iter().zip([VAct::SelectAll, VAct::Copy, VAct::Fav, VAct::Delete]).enumerate() {
        r[i + 1] = (Rect::new(x, y, w, h), a);
        x += w + gap;
    }
    r
}

/// Realce da capa (um toque), do que está marcado e o quadradinho. `pr` = a capa.
pub(super) fn draw_card(cv: &mut Canvas, u: f32, st: &VidsState, path: &str, pr: Rect) {
    let o = &st.pick;
    let marked = o.marks.iter().any(|m| m == path);
    let held = o.held.as_ref().is_some_and(|h| h.picked && h.path == path);
    if marked { cv.rrect(pr, 10.0 * u, Paint::Solid(ROXO), 0.28); }
    if marked || held || (!o.multi && o.sel.as_deref() == Some(path)) { cv.rrect_stroke(pr.inset(-3.0 * u), 12.0 * u, 3.0 * u, if marked || held { ROXO } else { WHITE }); }
    if o.multi || held { super::super::files::checkbox(cv, pr.x + 20.0 * u, pr.y + 20.0 * u, u, marked || held, ROXO); }
}

/// A barra de seleção (devolve `true` se tomou o lugar da barra de baixo).
pub(super) fn draw_bar(cv: &mut Canvas, fonts: &mut Fonts, u: f32, st: &VidsState, l: &VLay) -> bool {
    let o = &st.pick;
    if !o.multi { return false; }
    cv.rrect(l.bar, 0.0, Paint::Solid(rgb(0x26, 0x22, 0x36)), 1.0);
    let all = o.marks.len() >= st.visible().len();
    let fav = o.marks.iter().all(|m| st.favs.contains(m));
    let bar = sel_bar(l, u);
    for (r, a) in &bar {
        if *a == VAct::Close {
            let (x, y, k) = (r.cx(), r.cy(), 7.0 * u);
            cv.line(x - k, y - k, x + k, y + k, 2.2 * u, WHITE);
            cv.line(x + k, y - k, x - k, y + k, 2.2 * u, WHITE);
            continue;
        }
        let danger = *a == VAct::Delete;
        cv.rrect(*r, 10.0 * u, Paint::Solid(if danger { rgb(0x4a, 0x2a, 0x34) } else { rgb(0x3a, 0x35, 0x50) }), 1.0);
        let t = if *a == VAct::Fav && fav { "Desfavoritar" } else { a.label(all, false) };
        cv.text(fonts, Weight::Semi, 14.0 * u, t, r.cx(), r.cy() - 9.0 * u, Align::Center, if danger { DANGER } else { WHITE });
    }
    let x = bar[0].0.x + bar[0].0.w + 8.0 * u;
    let s = format!("{} selecionado{}", o.marks.len(), if o.marks.len() == 1 { "" } else { "s" });
    let s = super::super::files::fit(fonts, Weight::Semi, 16.0 * u, &s, (bar[1].0.x - x - 8.0 * u).max(30.0 * u));
    cv.text(fonts, Weight::Semi, 16.0 * u, &s, x, l.bar.cy() - 10.0 * u, Align::Left, WHITE);
    true
}

pub(super) fn draw_menu(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &VidsState) {
    let Some(m) = &st.pick.menu else { return };
    let (panel, rows) = menu_geom(u, body, m);
    let all = st.pick.marks.len() >= st.visible().len();
    let fav = !st.pick.marks.is_empty() && st.pick.marks.iter().all(|p| st.favs.contains(p));
    cv.rrect(body, 0.0, Paint::Solid(rgb(0, 0, 0)), 0.30);
    cv.shadow(panel, 16.0 * u, 22.0 * u, 6.0 * u, argb(190, 0, 0, 0));
    cv.rrect(panel, 16.0 * u, Paint::Solid(rgb(0x2b, 0x27, 0x3a)), 1.0);
    cv.rrect_stroke(panel, 16.0 * u, 1.0 * u, rgb(0x4a, 0x44, 0x62));
    for (r, a) in rows.iter().zip(&m.acts) {
        let danger = matches!(a, VAct::Delete | VAct::DeleteConfirm);
        cv.text(fonts, Weight::Regular, 18.0 * u, a.label(all, fav), r.x + 16.0 * u, r.cy() - 11.0 * u, Align::Left, if danger { DANGER } else { WHITE });
    }
}

impl Shell {
    fn vids_card_at(&self, x: f32, y: f32) -> Option<String> {
        // a estrela fica por cima da capa: nela não se "segura"
        match self.vids.hits.borrow().iter().rev().find(|(r, _)| r.contains(x, y)).map(|h| h.1) { Some(VHit::Card(i)) => self.vids.items.get(i).map(|it| it.m.path.clone()), _ => None }
    }
    fn vids_mark(&mut self, p: &str) { if !self.vids.pick.marks.iter().any(|m| m == p) { self.vids.pick.marks.push(p.into()); } self.vids.pick.multi = true; self.dirty = true; }

    /// Um toque numa capa: seleciona; o segundo na mesma abre; em seleção, marca ou desmarca.
    pub(super) fn vids_card_tap(&mut self, path: &str) {
        let o = &mut self.vids.pick;
        if o.multi {
            if let Some(k) = o.marks.iter().position(|m| m == path) { o.marks.remove(k); } else { o.marks.push(path.into()); }
            o.multi = !o.marks.is_empty();
        } else if o.sel.as_deref() == Some(path) {
            self.toast = None; // a dica não fica por cima do filme
            self.vids_play(path);
        } else {
            o.sel = Some(path.into());
            if !core::mem::replace(&mut o.hinted, true) { self.say("Toque de novo para abrir. Segure para copiar ou selecionar vários".into()); }
        }
        self.dirty = true;
    }

    /// O dedo desceu na biblioteca. `true` = o menu está aberto (modal).
    pub(super) fn vids_sel_press(&mut self, x: f32, y: f32) -> bool {
        self.vids.pick.held = None;
        if self.vids.pick.menu.is_some() { return true; }
        if let Some(path) = self.vids_card_at(x, y) { self.vids.pick.held = Some(VHeld { t0: self.time, path, x, y, picked: false, sweep: false, last: (x, y) }); }
        false
    }

    /// O dedo andou. `true` = é da seleção (não rola a lista).
    pub(super) fn vids_sel_move(&mut self, x: f32, y: f32) -> bool {
        if self.vids.pick.menu.is_some() { return true; }
        let slop = TAP_SLOP * self.u.max(1.0);
        let Some(h) = self.vids.pick.held.as_mut() else { return false };
        let moved = (x - h.x).abs() > slop || (y - h.y).abs() > slop;
        if !h.picked { if moved { self.vids.pick.held = None; } return false; }
        h.last = (x, y);
        if moved && !h.sweep { h.sweep = true; let p = h.path.clone(); self.vids_mark(&p); }
        self.vids_sweep(x, y);
        true
    }
    fn vids_sweep(&mut self, x: f32, y: f32) {
        if !self.vids.pick.held.as_ref().is_some_and(|h| h.sweep) { return; }
        if let Some(p) = self.vids_card_at(x, y) { self.vids_mark(&p); }
        self.dirty = true;
    }

    /// O dedo subiu. `true` = a seleção tratou (não é toque nem rolagem).
    pub(super) fn vids_sel_release(&mut self, x: f32, y: f32) -> bool {
        if let Some(m) = self.vids.pick.menu.take() {
            let (_, rows) = menu_geom(self.u, win::body_rect(self.w as f32, self.h as f32, self.u), &m);
            if let Some(i) = rows.iter().position(|r| r.contains(x, y)) { self.vids_act(m.acts[i], m.at); }
            self.dirty = true;
            return true; // modal: o toque fora só fecha o menu
        }
        let Some(h) = self.vids.pick.held.take() else { return false };
        if !h.picked { return false; }
        if !h.sweep {
            self.vids_mark(&h.path);
            let mut acts = Vec::new();
            if self.vids.pick.marks.len() == 1 { acts.push(VAct::Open); }
            acts.extend([VAct::Copy, VAct::Fav, VAct::SelectAll, VAct::Delete]);
            self.vids.pick.menu = Some(VMenu { at: (h.x, h.y), acts });
        }
        self.dirty = true;
        true
    }

    /// A cada quadro: "pega" a capa quando o dedo ficou parado; marcando perto da borda, rola a lista.
    pub(in crate::shell) fn vids_sel_update(&mut self, dt: f32) {
        if !self.vids_active() || self.vids.player || self.vids_lib_remote() { return; }
        let (now, down) = (self.time, self.down);
        let Some(h) = self.vids.pick.held.as_mut() else { return };
        if down && !h.picked && now - h.t0 >= super::super::files::LONG_PRESS {
            h.picked = true;
            self.vids.drag = None; // daqui em diante não é mais rolagem
            self.dirty = true;
            self.sound(Sound::ToggleOn);
            return;
        }
        if !h.sweep { return; }
        let (x, y) = h.last;
        let u = self.u;
        let l = lay(win::body_rect(self.w as f32, self.h as f32, u), u);
        let edge = 56.0 * u;
        let dy = if y < l.grid.y + edge { -1.0 } else if y > l.grid.y + l.grid.h - edge { 1.0 } else { 0.0 };
        if dy != 0.0 {
            let s0 = self.vids.scroll;
            self.vids.scroll = (s0 + dy * 420.0 * u * dt).clamp(0.0, self.vids.max_scroll.get());
            if self.vids.scroll != s0 { self.vids_sweep(x, y); self.dirty = true; }
        }
    }

    /// Toque na barra de seleção. `true` = era dela.
    pub(super) fn vids_sel_bar_tap(&mut self, x: f32, y: f32) -> bool {
        if !self.vids.pick.multi { return false; }
        let l = lay(win::body_rect(self.w as f32, self.h as f32, self.u), self.u);
        if !l.bar.contains(x, y) { return false; }
        if let Some((r, a)) = sel_bar(&l, self.u).into_iter().find(|(r, _)| r.inset(-5.0 * self.u).contains(x, y)) { self.vids_act(a, (r.x, r.y)); }
        true
    }

    fn vids_act(&mut self, a: VAct, at: (f32, f32)) {
        let marks = self.vids.pick.marks.clone();
        let plural = |k: usize| if k == 1 { String::from("1 vídeo") } else { format!("{k} vídeos") };
        match a {
            VAct::Cancel => {}
            VAct::Close => self.vids.pick.clear(),
            VAct::Open => { if let Some(p) = marks.first() { self.vids.pick.clear(); self.vids_play(&p.clone()); } }
            VAct::SelectAll => {
                let vis: Vec<String> = self.vids.visible().into_iter().map(|i| self.vids.items[i].m.path.clone()).collect();
                if marks.len() >= vis.len() { self.vids.pick.clear(); } else { self.vids.pick.marks = vis; self.vids.pick.multi = true; }
            }
            VAct::Fav => {
                // todos já favoritos: tira; senão, põe os que faltam
                let tira = marks.iter().all(|m| self.vids.favs.contains(m));
                for p in &marks { if self.vids.favs.contains(p) == tira { self.vids_toggle_fav(p); } }
                self.vids.pick.clear();
                self.say(format!("{} {}", plural(marks.len()), if tira { "fora dos favoritos" } else { "nos favoritos" }));
            }
            VAct::Copy => {
                if marks.is_empty() { return; }
                let (n, text) = (marks.len(), marks.join("\n"));
                if text.len() > fp::data_cap(fp::MIN) { self.say("Seleção grande demais para copiar de uma vez".into()); return; }
                if self.app_mode { self.vids.out.push(fp::Op::Ctl { code: fp::CTL_CLIP, a0: 0, a1: 0, data: text.into_bytes() }); } else { self.files_clip_from_app(marks); }
                self.vids.pick.clear();
                self.say(format!("Copiado: {}. No Arquivos, abra a pasta de destino e toque em \"Colar aqui\"", plural(n)));
            }
            VAct::Delete => self.vids.pick.menu = Some(VMenu { at, acts: alloc::vec![VAct::DeleteConfirm, VAct::Cancel] }),
            VAct::DeleteConfirm => {
                if marks.is_empty() { return; }
                let n = marks.len();
                if self.app_mode {
                    let text = marks.join("\n");
                    if text.len() > fp::data_cap(fp::MIN) { self.say("Seleção grande demais para excluir de uma vez".into()); return; }
                    self.vids.out.push(fp::Op::Ctl { code: fp::CTL_VIDS_DELETE, a0: 0, a1: 0, data: text.into_bytes() });
                } else if !self.files_delete_paths(marks) { self.say("Espere terminar a operação de arquivos atual".into()); return; }
                self.vids.pick.clear();
                self.vids.pick.sel = None;
                self.say(format!("Excluindo {}…", plural(n)));
            }
        }
        self.dirty = true;
    }

    /// Uma tarefa de arquivos terminou na interface: a biblioteca confere o que existe.
    pub(in crate::shell) fn vids_files_changed(&mut self) {
        if self.vids_remote() { self.vids.remote.push(crate::webproto::ToApp::Event { code: crate::webproto::EV_VIDS_RESCAN, arg: 0 }); }
        else if self.vids.scanned_once { self.vids.scan_req = true; }
    }
    /// Outro app copiou arquivos: vão para a área de transferência do Arquivos (o de dentro ou o separado).
    pub(in crate::shell) fn files_clip_from_app(&mut self, paths: Vec<String>) {
        if self.files_remote() {
            self.files.clip_in = paths.into_iter().filter(|p| fp::path_ok(p)).collect::<Vec<_>>().join("\n");
            self.files.remote.push(crate::webproto::ToApp::Event { code: crate::webproto::EV_CLIP, arg: 0 });
        } else { self.files_clip_paths(paths); }
    }
    /// O Arquivos separado pega o que outro app copiou (uma vez).
    pub fn files_take_clip(&mut self) -> String { core::mem::take(&mut self.files.clip_in) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Shell {
        let mut s = Shell::new(1800, 1200);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.win_open(AppId::Videos, Rect::new(0.0, 0.0, 10.0, 10.0));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        let _ = s.vids_wants_scan();
        for k in 0..24 { s.vids_add(VidMeta { path: format!("/videos/filme-{k:02}.mp4"), size: 1 << 30, secs: 90.0, width: 1920, height: 1080, codec: "H.264".into() }); }
        s.vids_scan_done();
        s.render();
        s
    }
    fn card(s: &Shell, i: usize) -> (f32, f32) { let r = s.vids_hit_rect(VHit::Card(i)).expect("capa"); (r.cx(), r.y + r.h * 0.4) }
    fn tap(s: &mut Shell, (x, y): (f32, f32)) { s.pointer_down(x, y); s.update(0.05); s.pointer_up(x, y); s.render(); }
    fn hold(s: &mut Shell, (x, y): (f32, f32)) { s.pointer_down(x, y); for _ in 0..40 { s.update(1.0 / 60.0); } }
    fn act(s: &mut Shell, a: VAct) {
        let m = s.vids.pick.menu.as_ref().expect("menu aberto");
        let i = m.acts.iter().position(|x| *x == a).unwrap_or_else(|| panic!("sem {a:?}"));
        let r = menu_geom(s.u, win::body_rect(s.w as f32, s.h as f32, s.u), m).1[i];
        tap(s, (r.cx(), r.cy()));
    }
    fn bar(s: &mut Shell, a: VAct) {
        let l = lay(win::body_rect(s.w as f32, s.h as f32, s.u), s.u);
        let r = sel_bar(&l, s.u).into_iter().find(|b| b.1 == a).unwrap().0;
        tap(s, (r.cx(), r.cy()));
    }

    #[test]
    fn c275_um_toque_seleciona_e_o_segundo_abre() {
        let mut s = lib();
        let (a, b) = (card(&s, 0), card(&s, 1));
        tap(&mut s, a);
        assert!(!s.vids.player && s.vids.pick.sel.as_deref() == Some("/videos/filme-00.mp4"), "um toque não abre");
        tap(&mut s, b);
        assert!(!s.vids.player && s.vids.pick.sel.as_deref() == Some("/videos/filme-01.mp4"), "tocar outra só troca a seleção");
        // o dedo anda um pouco entre descer e subir (normal numa tela de toque) e ainda é um toque
        s.pointer_down(b.0, b.1); s.pointer_move(b.0 + 11.0, b.1 + 5.0); s.pointer_up(b.0 + 11.0, b.1 + 5.0);
        assert!(s.vids.player && s.vids.cur.as_deref() == Some("/videos/filme-01.mp4"), "o segundo toque abre");
    }

    #[test]
    fn c275_segurar_marca_abre_o_menu_e_os_quadradinhos_escolhem_quais() {
        let mut s = lib();
        let p = card(&s, 0);
        hold(&mut s, p);
        s.pointer_up(p.0, p.1);
        s.render();
        assert_eq!(s.vids.pick.menu.as_ref().unwrap().acts, [VAct::Open, VAct::Copy, VAct::Fav, VAct::SelectAll, VAct::Delete]);
        // tocar fora fecha o menu, e o que está atrás não recebe o toque
        let q = card(&s, 10);
        tap(&mut s, q);
        assert!(s.vids.pick.menu.is_none() && s.vids.pick.multi && s.vids.pick.marks == ["/videos/filme-00.mp4"]);
        let before = s.render().px.clone();
        let q = card(&s, 2);
        tap(&mut s, q);
        assert_eq!(s.vids.pick.marks.len(), 2, "o quadradinho marca");
        assert!(s.render().px != before);
        tap(&mut s, q);
        assert_eq!(s.vids.pick.marks.len(), 1, "e desmarca");
        assert!(!s.vids.player, "em seleção nada abre");
        // selecionar tudo e copiar: vai para a área de transferência do Arquivos, com os caminhos inteiros
        bar(&mut s, VAct::SelectAll);
        assert_eq!(s.vids.pick.marks.len(), 24);
        bar(&mut s, VAct::Copy);
        assert!(!s.vids.pick.multi);
        let (names, cut) = s.files_clip_names().expect("copiado");
        assert!(!cut && names.len() == 24 && names[0].starts_with("/videos/"));
    }

    #[test]
    fn c275_segurar_e_arrastar_marca_as_capas_por_onde_passa_e_mover_antes_rola() {
        let mut s = lib();
        let (a, c) = (card(&s, 0), card(&s, 2));
        hold(&mut s, a);
        for k in 1..=20 { let t = k as f32 / 20.0; s.pointer_move(a.0 + (c.0 - a.0) * t, a.1); s.update(1.0 / 60.0); }
        s.pointer_up(c.0, a.1);
        assert_eq!(s.vids.pick.marks, ["/videos/filme-00.mp4", "/videos/filme-01.mp4", "/videos/filme-02.mp4"]);
        assert!(s.vids.pick.menu.is_none() && s.vids.scroll == 0.0);
        bar(&mut s, VAct::Close);
        assert!(!s.vids.pick.multi);
        // andar logo = rolagem, como sempre
        s.render();
        s.pointer_down(a.0, 700.0); for k in 1..30 { s.pointer_move(a.0, 700.0 - k as f32 * 10.0); s.update(1.0 / 60.0); } s.pointer_up(a.0, 410.0);
        assert!(s.vids.scroll > 100.0 && !s.vids.pick.multi);
    }

    #[test]
    fn c275_excluir_pede_confirmacao_e_a_biblioteca_varre_de_novo() {
        let mut s = lib();
        let p = card(&s, 3);
        hold(&mut s, p);
        s.pointer_up(p.0, p.1);
        act(&mut s, VAct::Delete);
        assert!(!s.fs_busy());
        act(&mut s, VAct::Cancel);
        assert!(!s.fs_busy() && s.vids.pick.multi, "cancelar não apaga e mantém a seleção");
        bar(&mut s, VAct::Delete);
        act(&mut s, VAct::DeleteConfirm);
        assert!(s.fs_busy());
        let mut v = crate::fsjobs::mem::MemVfs::new();
        v.dir("/videos");
        v.file("/videos/filme-03.mp4", &[1; 10]);
        let mut n = 0;
        while s.fs_busy() && n < 1000 { s.fs_work(&mut v, 4096); n += 1; }
        assert!(v.get("/videos/filme-03.mp4").is_none());
        assert!(s.vids_wants_scan(), "varre de novo depois de apagar");
    }
}
