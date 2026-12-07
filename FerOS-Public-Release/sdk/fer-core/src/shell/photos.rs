//! App **Imagens**: visualizador de `.jpg`/`.jpeg`/`.png` (do sistema e de pendrives), com anterior/próxima (botões ou deslizar o dedo),
//! zoom 2× com arrasto e **"Usar como papel de parede"**.
//!
//! O núcleo é puro: o shell PEDE a imagem (`take_photo_request`, com o tamanho máximo útil) e o laço principal da GUI entrega os pixels já
//! reduzidos (`set_photo`). A foto original pode ter 12 megapixels; aqui só chega o que cabe na tela (até 2×, para o zoom).
use super::*;

/// Máximo de imagens da pasta guardadas para anterior/próxima.
const MAX_SIBLINGS: usize = 400;

pub fn is_image_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !n.starts_with("._") && ["jpg", "jpeg", "png"].iter().any(|e| n.ends_with(&format!(".{e}")))
}

/// Pedido de decodificação para a GUI.
#[derive(Clone, Debug, PartialEq)]
pub struct PhotoReq { pub path: String, pub max_w: u32, pub max_h: u32 }

/// Resposta da GUI: pixels `0xFFRRGGBB` já com a orientação EXIF aplicada, e as dimensões da imagem original.
pub struct PhotoData { pub w: u32, pub h: u32, pub px: Vec<u32>, pub orig_w: u32, pub orig_h: u32 }

pub(super) struct PhotoState {
    pub path: String,
    siblings: Vec<String>,
    idx: usize,
    pub img: Option<Canvas>,
    orig: (u32, u32),
    err: Option<String>,
    want: Option<PhotoReq>,
    zoom: bool,
    pan: (f32, f32),
    pan0: (f32, f32),
    /// C3.187: o Imagens em processo próprio (lado da interface), a imagem que ele ainda vai pedir e o papel de parede chegando em pedaços.
    pub remote: super::webremote::AppRemote,
    pub pending: Option<(String, Vec<String>)>,
    pub wall_buf: Vec<u8>,
    /// C3.187, lado do app: papel de parede pronto (no tamanho da tela) para mandar à interface.
    pub wall_out: Option<Canvas>,
}
impl PhotoState {
    pub fn new() -> PhotoState { PhotoState { path: String::new(), siblings: Vec::new(), idx: 0, img: None, orig: (0, 0), err: None, want: None, zoom: false, pan: (0.0, 0.0), pan0: (0.0, 0.0), remote: Default::default(), pending: None, wall_buf: Vec::new(), wall_out: None } }
}

struct Lay { area: Rect, bar: Rect, prev: Rect, next: Rect, zoom: Rect, wall: Rect, info: Rect }
fn lay(body: Rect, u: f32) -> Lay {
    let bar_h = 118.0 * u;
    let bar = Rect::new(body.x, body.y + body.h - bar_h, body.w, bar_h);
    let area = Rect::new(body.x, body.y, body.w, body.h - bar_h);
    let by = bar.y + 44.0 * u;
    let bh = 46.0 * u;
    let (pw, zw) = (64.0 * u, 74.0 * u);
    let prev = Rect::new(body.x + 14.0 * u, by, pw, bh);
    let next = Rect::new(body.x + body.w - 14.0 * u - pw, by, pw, bh);
    let zoom = Rect::new(prev.x + pw + 10.0 * u, by, zw, bh);
    let wall = Rect::new(zoom.x + zw + 10.0 * u, by, next.x - 10.0 * u - (zoom.x + zw + 10.0 * u), bh);
    let info = Rect::new(body.x + 12.0 * u, bar.y + 8.0 * u, body.w - 24.0 * u, 30.0 * u);
    Lay { area, bar, prev, next, zoom, wall, info }
}

/// Retângulo da imagem dentro da área (encaixada; com zoom, 2× e deslocada por `pan`).
fn img_rect(area: Rect, iw: f32, ih: f32, zoom: bool, pan: (f32, f32)) -> Rect {
    let fit = (area.w / iw).min(area.h / ih);
    let z = if zoom { 2.0 } else { 1.0 };
    let (w, h) = (iw * fit * z, ih * fit * z);
    let (mx, my) = (((w - area.w) / 2.0).max(0.0), ((h - area.h) / 2.0).max(0.0));
    let (px, py) = (pan.0.clamp(-mx, mx), pan.1.clamp(-my, my));
    Rect::new(area.cx() - w / 2.0 + px, area.cy() - h / 2.0 + py, w, h)
}

fn button(cv: &mut Canvas, fonts: &mut Fonts, u: f32, r: Rect, label: &str, on: bool, primary: bool) {
    let bg = if primary { rgb(0x3a, 0x6d, 0xe0) } else if on { rgb(0x44, 0x3c, 0x6e) } else { rgb(0x26, 0x26, 0x30) };
    cv.rrect(r, 14.0 * u, Paint::Solid(bg), 1.0);
    let t = fonts.fit(Weight::Semi, 16.0 * u, label, r.w - 10.0 * u);
    cv.text(fonts, Weight::Semi, 16.0 * u, &t, r.cx(), r.cy() - 9.0 * u, Align::Center, TEXT);
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &PhotoState) {
    let l = lay(body, u);
    cv.rrect(body, 0.0, Paint::Solid(rgb(0, 0, 0)), 1.0);
    match (&st.img, &st.err) {
        (Some(img), _) => {
            let r = img_rect(l.area, img.w as f32, img.h as f32, st.zoom, st.pan);
            let saved = cv.get_clip();
            cv.clip_intersect(l.area);
            cv.blit_scaled(img, r, 0.0, 1.0);
            cv.set_clip_raw(saved);
        }
        (None, Some(e)) => {
            cv.text(fonts, Weight::Light, 24.0 * u, "Não foi possível abrir a imagem", l.area.cx(), l.area.cy() - 30.0 * u, Align::Center, TEXT);
            let t = fonts.fit(Weight::Regular, 15.0 * u, e, l.area.w - 40.0 * u);
            cv.text(fonts, Weight::Regular, 15.0 * u, &t, l.area.cx(), l.area.cy() + 8.0 * u, Align::Center, DIM);
        }
        (None, None) => { cv.text(fonts, Weight::Light, 24.0 * u, "Carregando…", l.area.cx(), l.area.cy() - 14.0 * u, Align::Center, DIM); }
    }
    cv.rrect(l.bar, 0.0, Paint::Solid(rgb(0x12, 0x12, 0x16)), 1.0);
    cv.line(l.bar.x, l.bar.y, l.bar.x + l.bar.w, l.bar.y, 1.0, argb(40, 255, 255, 255));
    let name = st.path.rsplit('/').next().unwrap_or("");
    let mut s = format!("{}  ·  {}/{}", name, st.idx + 1, st.siblings.len().max(1));
    if st.orig.0 > 0 { s.push_str(&format!("  ·  {}×{}", st.orig.0, st.orig.1)); }
    let t = fonts.fit(Weight::Regular, 15.0 * u, &s, l.info.w);
    cv.text(fonts, Weight::Regular, 15.0 * u, &t, l.info.cx(), l.info.y + 4.0 * u, Align::Center, TEXT);
    let multi = st.siblings.len() > 1;
    for (r, dir) in [(l.prev, -1.0f32), (l.next, 1.0)] {
        cv.rrect(r, 14.0 * u, Paint::Solid(rgb(0x26, 0x26, 0x30)), 1.0);
        let c = if multi { TEXT } else { rgb(0x58, 0x58, 0x60) };
        let (cx, cy) = (r.cx(), r.cy());
        cv.polyline(&[(cx - 5.0 * u * dir, cy - 11.0 * u), (cx + 6.0 * u * dir, cy), (cx - 5.0 * u * dir, cy + 11.0 * u)], 3.0 * u, c);
    }
    button(cv, fonts, u, l.zoom, if st.zoom { "2×" } else { "1×" }, st.zoom, false);
    button(cv, fonts, u, l.wall, "Papel de parede", false, st.img.is_some());
}

impl Shell {
    pub(super) fn photos_active(&self) -> bool { self.foreground() == Some(AppId::Gallery) }

    /// Abre `path` no app Imagens. `siblings` são as imagens da mesma pasta (caminhos completos, em ordem) para anterior/próxima.
    pub(super) fn photos_open(&mut self, path: &str, siblings: Vec<String>, from: Rect) {
        let mut sib = siblings;
        sib.truncate(MAX_SIBLINGS);
        // C3.187: o processo do Imagens decodifica; aqui só fica o pedido
        if self.photos_remote() { self.photos_open_remote(path, sib, from); return; }
        if !sib.iter().any(|s| s == path) { sib.clear(); sib.push(path.into()); }
        self.photos.idx = sib.iter().position(|s| s == path).unwrap_or(0);
        self.photos.siblings = sib;
        self.photos_load(path.into());
        self.win_open(AppId::Gallery, from);
        self.dirty = true;
    }
    pub(super) fn photos_load(&mut self, path: String) {
        let (w, h) = (self.w as u32, self.h as u32);
        self.photos.path = path.clone();
        self.photos.img = None;
        self.photos.err = None;
        self.photos.orig = (0, 0);
        self.photos.zoom = false;
        self.photos.pan = (0.0, 0.0);
        self.photos.want = Some(PhotoReq { path, max_w: w * 2, max_h: h * 2 });
        self.dirty = true;
    }
    pub fn take_photo_request(&mut self) -> Option<PhotoReq> { self.photos.want.take() }
    /// Resposta do pedido de `take_photo_request`. Resposta de uma imagem que o usuário já deixou para trás é ignorada.
    pub fn set_photo(&mut self, path: &str, res: Result<PhotoData, String>) {
        if self.photos.path != path { return; }
        match res {
            Ok(d) if d.w > 0 && d.h > 0 && d.px.len() >= (d.w * d.h) as usize => {
                let mut c = Canvas::new(d.w as usize, d.h as usize);
                c.px.copy_from_slice(&d.px[..(d.w * d.h) as usize]);
                self.photos.img = Some(c);
                self.photos.orig = (d.orig_w, d.orig_h);
                self.photos.err = None;
            }
            Ok(_) => { self.photos.img = None; self.photos.err = Some("imagem vazia".into()); }
            Err(e) => { self.photos.img = None; self.photos.err = Some(e); }
        }
        self.dirty = true;
    }
    pub fn photo_path(&self) -> &str { &self.photos.path }

    fn photos_step(&mut self, d: i32) {
        let n = self.photos.siblings.len();
        if n < 2 { return; }
        let i = (self.photos.idx as i32 + d).rem_euclid(n as i32) as usize;
        self.photos.idx = i;
        let p = self.photos.siblings[i].clone();
        self.photos_load(p);
    }

    /// Usa a foto como papel de parede (recorta o centro para preencher a tela).
    pub(super) fn photos_set_wallpaper(&mut self) {
        let Some(img) = self.photos.img.as_ref() else { self.say("Espere a imagem carregar".into()); return; };
        // C3.187: no processo do Imagens o papel de parede vai para a interface, já no tamanho da tela
        if self.app_mode { self.photos.wall_out = Some(cover(img, self.w, self.h)); self.say("Trocando o papel de parede…".into()); return; }
        let mut c = Canvas::new(img.w, img.h);
        c.px.copy_from_slice(&img.px);
        self.set_wallpaper_image(c);
        self.say("Papel de parede trocado".into());
    }

    pub(super) fn photos_press(&mut self) { self.photos.pan0 = self.photos.pan; }
    pub(super) fn photos_drag(&mut self, x: f32, y: f32) {
        if self.photos_remote() { self.remote_pointer(super::mediaremote::RemoteApp::Photos, x, y, true, false); return; }
        if !self.photos.zoom { return; }
        self.photos.pan = (self.photos.pan0.0 + x - self.start.0, self.photos.pan0.1 + y - self.start.1);
        self.dirty = true;
    }
    /// Soltou o dedo depois de arrastar: sem zoom, um deslize horizontal passa para a imagem vizinha.
    pub(super) fn photos_release(&mut self, x: f32, y: f32) {
        if self.photos.zoom { return; }
        let (dx, dy) = (x - self.start.0, y - self.start.1);
        if dx.abs() > 90.0 * self.u && dx.abs() > dy.abs() * 1.5 { self.photos_step(if dx < 0.0 { 1 } else { -1 }); }
    }
    pub(super) fn photos_tap(&mut self, x: f32, y: f32) {
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let l = lay(body, self.u);
        if l.prev.contains(x, y) { self.photos_step(-1); }
        else if l.next.contains(x, y) { self.photos_step(1); }
        else if l.zoom.contains(x, y) { self.photos.zoom = !self.photos.zoom; self.photos.pan = (0.0, 0.0); }
        else if l.wall.contains(x, y) { self.photos_set_wallpaper(); }
        else if l.area.contains(x, y) && self.photos.img.is_some() { self.photos.zoom = !self.photos.zoom; self.photos.pan = (0.0, 0.0); }
        self.dirty = true;
    }
    pub(super) fn photos_key(&mut self, k: Key) -> bool {
        if self.photos_remote() { self.remote_key(super::mediaremote::RemoteApp::Photos, k); return true; }
        match k { Key::Right => { self.photos_step(1); true } Key::Left => { self.photos_step(-1); true } _ => false }
    }
}

/// (só testes) retângulo do botão de papel de parede.
#[cfg(test)]
pub(super) fn lay_for_tests(body: Rect, u: f32) -> (Rect,) { (lay(body, u).wall,) }

/// Redimensiona `src` para cobrir `w`×`h` (recorte central), interpolação bilinear.
pub fn cover(src: &Canvas, w: usize, h: usize) -> Canvas {
    let mut out = Canvas::new(w, h);
    if src.w == 0 || src.h == 0 || w == 0 || h == 0 { return out; }
    let k = (w as f32 / src.w as f32).max(h as f32 / src.h as f32);
    let (ox, oy) = ((src.w as f32 * k - w as f32) / 2.0, (src.h as f32 * k - h as f32) / 2.0);
    for y in 0..h {
        let fy = ((y as f32 + 0.5 + oy) / k - 0.5).clamp(0.0, (src.h - 1) as f32);
        let (y0, ty) = (fy as usize, fy - fy.floor());
        let y1 = (y0 + 1).min(src.h - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5 + ox) / k - 0.5).clamp(0.0, (src.w - 1) as f32);
            let (x0, tx) = (fx as usize, fx - fx.floor());
            let x1 = (x0 + 1).min(src.w - 1);
            let (a, b, c, d) = (src.px[y0 * src.w + x0], src.px[y0 * src.w + x1], src.px[y1 * src.w + x0], src.px[y1 * src.w + x1]);
            let mut o = 0xFF00_0000u32;
            for sh in [16u32, 8, 0] {
                let ch = |p: u32| ((p >> sh) & 255) as f32;
                let top = ch(a) + (ch(b) - ch(a)) * tx;
                let bot = ch(c) + (ch(d) - ch(c)) * tx;
                o |= ((top + (bot - top) * ty + 0.5) as u32 & 255) << sh;
            }
            out.px[y * w + x] = o;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_names() {
        assert!(is_image_name("A.JPG") && is_image_name("b.jpeg") && is_image_name("c.png") && !is_image_name("._x.jpg") && !is_image_name("d.txt") && !is_image_name("jpg"));
    }
    #[test]
    fn cover_fills_and_crops_the_center() {
        // 4x2: esquerda vermelha, direita azul -> alvo 2x2 pega o centro (metade de cada)
        let mut s = Canvas::new(4, 2);
        for y in 0..2 { for x in 0..4 { s.px[y * 4 + x] = if x < 2 { 0xFFFF0000 } else { 0xFF0000FF }; } }
        let c = cover(&s, 2, 2);
        assert_eq!((c.w, c.h), (2, 2));
        assert!(c.px[0] >> 16 & 255 > 200 && c.px[1] & 255 > 200, "{:08x} {:08x}", c.px[0], c.px[1]);
        assert_eq!(cover(&Canvas::new(0, 0), 3, 3).px.len(), 9);
    }
    #[test]
    fn zoomed_rect_is_clamped_and_fit_rect_is_centered() {
        let a = Rect::new(0.0, 0.0, 400.0, 300.0);
        let r = img_rect(a, 800.0, 400.0, false, (50.0, 50.0));
        assert!((r.w - 400.0).abs() < 0.01 && (r.h - 200.0).abs() < 0.01 && (r.y - 50.0).abs() < 0.01 && r.x.abs() < 0.01, "sem zoom o pan não vale");
        let z = img_rect(a, 800.0, 400.0, true, (9999.0, 9999.0));
        assert!(z.x <= 0.0 && z.x + z.w >= 400.0 - 0.01 && (z.y + z.h) >= 300.0 - 0.01 && z.y <= 0.01, "{:?}", z);
        let z2 = img_rect(a, 800.0, 400.0, true, (-9999.0, -9999.0));
        assert!(z2.x + z2.w >= 400.0 - 0.01 && z2.x <= 0.01);
    }
}
