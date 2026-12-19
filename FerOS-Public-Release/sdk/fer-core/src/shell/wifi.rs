//! Wi-Fi no shell: o que a GUI sabe do `net-svc` (estado, redes da varredura, mensagens) e a janela de senha com teclado na tela.
//! Puro como o resto do shell: o laco principal entrega o que chegou do servico (`wifi_state`, `wifi_net`, `wifi_msg`) e busca os
//! pedidos do usuario (`take_wifi_request`). Nada aqui inventa "Conectado": so mostra o que o servico disse.
use super::*;
use netcore::proto::wifi as pw;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WifiRequest { Enable, Disable, Scan, Connect { ssid: String, pass: String }, Disconnect, Status }

#[derive(Clone, Debug, Default)]
pub struct WifiInfo {
    /// `pw::S_*`; `None` = o servico ainda nao respondeu.
    pub state: Option<u8>,
    pub ssid: String,
    pub rssi: i8,
    pub channel: u8,
    pub ip: [u8; 4],
    pub nets: Vec<pw::Net>,
    /// C22.6: a rede guardada no disco (`/config/wifi.cfg`), vazia se nenhuma.
    pub saved_ssid: String,
    /// Redes chegando (a lista so troca quando a ultima chega).
    incoming: Vec<pw::Net>,
}

impl WifiInfo {
    pub fn on(&self) -> bool { matches!(self.state, Some(s) if s >= pw::S_STARTING && s != pw::S_FAILED) }
    pub fn label(&self) -> String {
        match self.state {
            None => "Consultando o serviço de rede…".into(),
            Some(pw::S_NO_CHIP) => "Indisponível: este aparelho não tem o Wi-Fi Qualcomm QCA6174".into(),
            Some(pw::S_OFF) => "Desligado".into(),
            Some(pw::S_STARTING) => "Ligando: carregando o firmware…".into(),
            Some(pw::S_READY) => "Ligado · não conectado".into(),
            Some(pw::S_SCANNING) => "Procurando redes…".into(),
            Some(pw::S_CONNECTING) => format!("Conectando a {}…", self.ssid),
            Some(pw::S_LINK) => format!("Conectado a {} · pedindo endereço (DHCP)…", self.ssid),
            Some(pw::S_ONLINE) => format!("Conectado a {}", self.ssid),
            Some(pw::S_FAILED) => "Não ligou (veja a mensagem); toque para tentar de novo".into(),
            Some(x) => format!("Estado {}", x),
        }
    }
}

pub(super) fn sec_label(sec: u8) -> &'static str { match sec { pw::SEC_OPEN => "Aberta", pw::SEC_WPA2 => "WPA2", _ => "Não suportada (WEP/WPA3/Empresarial)" } }

/// Janela de senha.
#[derive(Clone, Debug, Default)]
pub(super) struct Prompt { pub ssid: String, pub text: String, pub shift: bool, pub sym: bool, pub show: bool }

const ROWS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm._@"];
const SYMS: [&str; 4] = ["1234567890", "!#$%&*()/=", "+;:'\"?<>[]", "{}~^`|\\,_@"];
/// Teclas especiais da ultima fileira.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum K { Ch(char), Shift, Sym, Back, Space, Cancel, Ok, Show, Enter, Hide }

/// As 4 fileiras de caracteres (compartilhadas pela janela de senha e pelo teclado da barra da janela).
pub(super) fn char_keys(x0: f32, top: f32, width: f32, kh: f32, gap: f32, shift: bool, sym: bool) -> Vec<(Rect, K)> {
    let kw = (width - 9.0 * gap) / 10.0;
    let rows = if sym { SYMS } else { ROWS };
    let mut keys = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (i, c) in row.chars().enumerate() {
            let c = if shift && !sym { c.to_ascii_uppercase() } else { c };
            keys.push((Rect::new(x0 + i as f32 * (kw + gap), top + r as f32 * (kh + gap), kw, kh), K::Ch(c)));
        }
    }
    keys
}

/// Rotulo e cor de fundo de uma tecla especial (ou de caractere).
pub(super) fn key_face(k: K, shift: bool, sym: bool) -> (Color, String) {
    match k {
        K::Ch(c) => (rgb(0x34, 0x3a, 0x46), String::from(c)),
        K::Shift => (if shift { ACCENT } else { rgb(0x2a, 0x2f, 0x39) }, "Maiúsc".into()),
        K::Sym => (if sym { ACCENT } else { rgb(0x2a, 0x2f, 0x39) }, if sym { "abc".into() } else { "?123".into() }),
        K::Space => (rgb(0x34, 0x3a, 0x46), "espaço".into()),
        K::Back => (rgb(0x2a, 0x2f, 0x39), "Apagar".into()),
        K::Enter => (ACCENT, "Enter".into()),
        K::Hide => (rgb(0x2a, 0x2f, 0x39), "Ocultar".into()),
        K::Show => (rgb(0x2a, 0x2f, 0x39), "Mostrar".into()),
        K::Cancel => (rgb(0x2a, 0x2f, 0x39), "Cancelar".into()),
        K::Ok => (ACCENT, "Conectar".into()),
    }
}

pub(super) struct PromptGeo { pub dialog: Rect, pub field: Rect, pub keys: Vec<(Rect, K)> }

pub(super) fn prompt_geo(body: Rect, u: f32, p: &Prompt) -> PromptGeo {
    let w = (body.w - 24.0 * u).min(720.0 * u);
    let kh = (40.0 * u).min((body.h - 170.0 * u) / 6.6);
    let h = 120.0 * u + 6.0 * (kh + 6.0 * u);
    let dialog = Rect::new(body.x + (body.w - w) * 0.5, body.y + (body.h - h).max(0.0) * 0.5, w, h.min(body.h));
    let field = Rect::new(dialog.x + 16.0 * u, dialog.y + 48.0 * u, dialog.w - 32.0 * u, 40.0 * u);
    let top = field.y + field.h + 12.0 * u;
    let gap = 6.0 * u;
    let kw = (dialog.w - 32.0 * u - 9.0 * gap) / 10.0;
    let mut keys = char_keys(dialog.x + 16.0 * u, top, dialog.w - 32.0 * u, kh, gap, p.shift, p.sym);
    // fileira 5: Shift, ?123, espaco, apagar
    let y5 = top + 4.0 * (kh + gap);
    let x0 = dialog.x + 16.0 * u;
    let wide = kw * 1.5 + gap * 0.5;
    keys.push((Rect::new(x0, y5, wide, kh), K::Shift));
    keys.push((Rect::new(x0 + wide + gap, y5, wide, kh), K::Sym));
    let sp_x = x0 + 2.0 * (wide + gap);
    let back_w = wide;
    let sp_w = dialog.x + dialog.w - 16.0 * u - back_w - gap - sp_x;
    keys.push((Rect::new(sp_x, y5, sp_w, kh), K::Space));
    keys.push((Rect::new(sp_x + sp_w + gap, y5, back_w, kh), K::Back));
    // fileira 6: Mostrar, Cancelar, Conectar
    let y6 = y5 + kh + gap;
    let bw = (dialog.w - 32.0 * u - 2.0 * gap) / 3.0;
    keys.push((Rect::new(x0, y6, bw, kh), K::Show));
    keys.push((Rect::new(x0 + bw + gap, y6, bw, kh), K::Cancel));
    keys.push((Rect::new(x0 + 2.0 * (bw + gap), y6, bw, kh), K::Ok));
    PromptGeo { dialog, field, keys }
}

pub(super) fn draw_prompt(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, p: &Prompt) {
    cv.rrect(body, 0.0, Paint::Solid(argb(170, 0, 0, 0)), 1.0);
    let g = prompt_geo(body, u, p);
    let d = g.dialog;
    cv.rrect(d, 14.0 * u, Paint::Solid(rgb(0x22, 0x26, 0x2e)), 1.0);
    cv.rrect_stroke(d, 14.0 * u, 1.0 * u, argb(60, 255, 255, 255));
    cv.text(fonts, Weight::Semi, 17.0 * u, &format!("Senha de \"{}\"", p.ssid), d.x + 16.0 * u, d.y + 14.0 * u, Align::Left, TEXT);
    let f = g.field;
    cv.rrect(f, 8.0 * u, Paint::Solid(rgb(0x14, 0x17, 0x1d)), 1.0);
    cv.rrect_stroke(f, 8.0 * u, 1.4 * u, ACCENT);
    let shown: String = if p.show { p.text.clone() } else { p.text.chars().map(|_| '•').collect() };
    let n = p.text.chars().count();
    let hint = if n == 0 { "8 a 63 caracteres".into() } else { shown };
    cv.text(fonts, Weight::Regular, 16.0 * u, &hint, f.x + 12.0 * u, f.cy() - 10.0 * u, Align::Left, if n == 0 { DIM } else { TEXT });
    cv.text(fonts, Weight::Regular, 11.0 * u, &format!("{}/63", n), f.x + f.w - 10.0 * u, f.cy() - 7.0 * u, Align::Right, if (8..=63).contains(&n) { DIM } else { rgb(0xff, 0x9a, 0x8a) });
    for (r, k) in &g.keys {
        let (fill, label): (Color, String) = match *k {
            K::Show => (rgb(0x2a, 0x2f, 0x39), if p.show { "Ocultar".into() } else { "Mostrar".into() }),
            K::Ok => (if (8..=63).contains(&n) { ACCENT } else { rgb(0x2a, 0x2f, 0x39) }, "Conectar".into()),
            k => key_face(k, p.shift, p.sym),
        };
        cv.rrect(*r, 7.0 * u, Paint::Solid(fill), 1.0);
        cv.text(fonts, Weight::Semi, 14.0 * u, &label, r.cx(), r.cy() - 9.0 * u, Align::Center, TEXT);
    }
}

impl Shell {
    // ───────────── vindo do laco principal ─────────────
    pub fn wifi_state(&mut self, s: pw::State) {
        let w = &mut self.settings.wifi;
        let changed = w.state != Some(s.state) || w.ssid != s.ssid || w.ip != s.ip;
        // C22.9: o sinal mudou de faixa: só o ícone da barra de status muda (antes o ícone ficava velho)
        let bars_changed = pw::bars(w.rssi) != pw::bars(s.rssi);
        let was_online = w.state == Some(pw::S_ONLINE);
        let old_ssid = w.ssid.clone();
        w.state = Some(s.state);
        w.ssid = s.ssid;
        w.rssi = s.rssi;
        w.channel = s.channel;
        w.ip = s.ip;
        if s.state < pw::S_READY || s.state == pw::S_FAILED { w.nets.clear(); }
        if s.state == pw::S_ONLINE && !was_online {
            let (ip, ssid) = (w.ip, w.ssid.clone());
            self.say(format!("Wi-Fi: conectado · IP {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]));
            self.push_notice("Wi-Fi conectado", &format!("{ssid} · IP {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]));
        }
        if was_online && s.state != pw::S_ONLINE { self.push_notice("Wi-Fi desconectado", if old_ssid.is_empty() { "Sem rede" } else { &old_ssid }); }
        if changed { self.dirty = true; } else if bars_changed { let r = self.status_icons_rect(); self.request_redraw_rect(r); }
    }
    pub fn wifi_net(&mut self, n: pw::Net) {
        let w = &mut self.settings.wifi;
        if n.total == 0 { w.nets.clear(); w.incoming.clear(); self.dirty = true; return; }
        if n.index == 0 { w.incoming.clear(); }
        w.incoming.push(n.clone());
        if n.index + 1 == n.total { w.nets = core::mem::take(&mut w.incoming); self.dirty = true; }
    }
    pub fn wifi_msg(&mut self, text: String) { self.say(text); }
    /// C22.6: o laço principal conta qual rede está guardada (aparece em Rede e internet, com "esquecer").
    pub fn set_wifi_saved(&mut self, ssid: &str) { if self.settings.wifi.saved_ssid != ssid { self.settings.wifi.saved_ssid = ssid.into(); self.dirty = true; } }
    pub fn wifi_info(&self) -> &WifiInfo { &self.settings.wifi }
    pub fn take_wifi_request(&mut self) -> Option<WifiRequest> { if self.settings.wifi_out.is_empty() { None } else { Some(self.settings.wifi_out.remove(0)) } }
    pub(super) fn wifi_push(&mut self, r: WifiRequest) { if self.settings.wifi_out.len() < 8 { self.settings.wifi_out.push(r); } }

    /// Chave "Wi-Fi" (Ajustes e painel rapido).
    pub(super) fn wifi_toggle(&mut self) {
        match self.settings.wifi.state {
            Some(pw::S_NO_CHIP) => { self.sound(Sound::Error); self.say("Este aparelho não tem o Wi-Fi Qualcomm QCA6174".into()); }
            None => { self.wifi_push(WifiRequest::Status); self.say("O serviço de rede ainda não respondeu".into()); }
            Some(pw::S_STARTING) => self.say("Aguarde: o Wi-Fi está ligando".into()),
            Some(_) if self.settings.wifi.on() => { self.sound(Sound::Click); self.wifi_push(WifiRequest::Disable); }
            Some(_) => {
                self.sound(Sound::Click);
                self.settings.wifi.state = Some(pw::S_STARTING);
                self.wifi_push(WifiRequest::Enable);
                self.say("Ligando o Wi-Fi…".into());
            }
        }
        self.dirty = true;
    }

    /// Toque numa rede da lista.
    pub(super) fn wifi_pick(&mut self, i: usize) {
        let Some(n) = self.settings.wifi.nets.get(i).cloned() else { return };
        self.sound(Sound::Click);
        if self.settings.wifi.ssid == n.ssid && matches!(self.settings.wifi.state, Some(pw::S_LINK | pw::S_ONLINE | pw::S_CONNECTING)) {
            self.say(format!("Já conectado a {}", n.ssid));
            return;
        }
        match n.sec {
            pw::SEC_OPEN => { self.wifi_push(WifiRequest::Connect { ssid: n.ssid.clone(), pass: String::new() }); self.say(format!("Conectando a {}…", n.ssid)); }
            pw::SEC_WPA2 => { self.settings.prompt = Some(Prompt { ssid: n.ssid, ..Default::default() }); }
            _ => { self.sound(Sound::Error); self.say(format!("{}: segurança não suportada (só redes abertas e WPA2-Pessoal)", n.ssid)); }
        }
        self.dirty = true;
    }

    fn prompt_submit(&mut self) {
        let Some(p) = self.settings.prompt.as_ref() else { return };
        let n = p.text.chars().count();
        if !(8..=63).contains(&n) || p.text.len() > pw::MAX_PASS { self.sound(Sound::Error); self.say("A senha WPA2 tem de 8 a 63 caracteres (até 62 bytes)".into()); return; }
        let p = self.settings.prompt.take().unwrap();
        self.say(format!("Conectando a {}…", p.ssid));
        self.wifi_push(WifiRequest::Connect { ssid: p.ssid, pass: p.text });
    }

    /// Teclado fisico com a janela de senha aberta. `true` = consumiu.
    pub(super) fn prompt_key(&mut self, k: Key) -> bool {
        let Some(p) = self.settings.prompt.as_mut() else { return false };
        match k {
            Key::Char(c) if !c.is_control() => { if p.text.len() + c.len_utf8() <= pw::MAX_PASS { p.text.push(c); } }
            Key::Backspace => { p.text.pop(); }
            Key::Escape => { self.settings.prompt = None; }
            Key::Enter => self.prompt_submit(),
            _ => {}
        }
        self.dirty = true;
        true
    }

    /// Toque com a janela de senha aberta (sempre consome).
    pub(super) fn prompt_tap(&mut self, x: f32, y: f32) {
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let Some(p) = self.settings.prompt.clone() else { return };
        let g = prompt_geo(body, self.u, &p);
        let Some(k) = g.keys.iter().find(|(r, _)| r.contains(x, y)).map(|(_, k)| *k) else {
            if !g.dialog.contains(x, y) { self.settings.prompt = None; }
            self.dirty = true;
            return;
        };
        self.sound(Sound::Click);
        let p = self.settings.prompt.as_mut().unwrap();
        match k {
            K::Ch(c) => { if p.text.len() < pw::MAX_PASS { p.text.push(c); } if p.shift { p.shift = false; } }
            K::Space => { if p.text.len() < pw::MAX_PASS { p.text.push(' '); } }
            K::Back => { p.text.pop(); }
            K::Shift => p.shift = !p.shift,
            K::Sym => p.sym = !p.sym,
            K::Show => p.show = !p.show,
            K::Cancel => self.settings.prompt = None,
            K::Ok | K::Enter => self.prompt_submit(),
            K::Hide => {}
        }
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shell() -> Shell { Shell::new(1024, 768) }

    #[test]
    fn toggle_requests_enable_and_disable_only_from_real_states() {
        let mut s = shell();
        s.wifi_toggle();
        assert_eq!(s.take_wifi_request(), Some(WifiRequest::Status), "sem resposta do servico: so pergunta");
        s.wifi_state(pw::State { state: pw::S_NO_CHIP, ..Default::default() });
        s.wifi_toggle();
        assert_eq!(s.take_wifi_request(), None, "sem chip: nao pede nada");
        s.wifi_state(pw::State { state: pw::S_OFF, ..Default::default() });
        s.wifi_toggle();
        assert_eq!(s.take_wifi_request(), Some(WifiRequest::Enable));
        assert_eq!(s.wifi_info().state, Some(pw::S_STARTING));
        s.wifi_state(pw::State { state: pw::S_READY, ..Default::default() });
        s.wifi_toggle();
        assert_eq!(s.take_wifi_request(), Some(WifiRequest::Disable));
    }

    #[test]
    fn scan_list_arrives_whole_and_picking_asks_for_the_password() {
        let mut s = shell();
        s.wifi_state(pw::State { state: pw::S_READY, ..Default::default() });
        let nets = [("Casa", pw::SEC_WPA2), ("Cafe", pw::SEC_OPEN), ("Velha", pw::SEC_UNSUPPORTED)];
        for (i, (n, sec)) in nets.iter().enumerate() {
            s.wifi_net(pw::Net { index: i as u8, total: 3, rssi: -50, sec: *sec, channel: 6, ssid: (*n).into() });
            assert_eq!(s.wifi_info().nets.len(), if i == 2 { 3 } else { 0 }, "a lista so troca inteira");
        }
        s.wifi_pick(1);
        assert_eq!(s.take_wifi_request(), Some(WifiRequest::Connect { ssid: "Cafe".into(), pass: String::new() }));
        s.wifi_pick(2);
        assert_eq!(s.take_wifi_request(), None, "WEP/WPA3 nao: so explica");
        s.wifi_pick(0);
        assert!(s.settings.prompt.is_some());
        for c in "curta".chars() { s.prompt_key(Key::Char(c)); }
        s.prompt_key(Key::Enter);
        assert_eq!(s.take_wifi_request(), None, "senha curta nao vai");
        for c in "-ok!".chars() { s.prompt_key(Key::Char(c)); }
        s.prompt_key(Key::Enter);
        assert_eq!(s.take_wifi_request(), Some(WifiRequest::Connect { ssid: "Casa".into(), pass: "curta-ok!".into() }));
        assert!(s.settings.prompt.is_none());
    }

    #[test]
    fn on_screen_keyboard_types_with_shift_and_symbols() {
        let mut s = shell();
        s.settings.prompt = Some(Prompt { ssid: "Casa".into(), ..Default::default() });
        let body = win::body_rect(s.w as f32, s.h as f32, s.u);
        let tap = |s: &mut Shell, want: K| {
            let g = prompt_geo(body, s.u, s.settings.prompt.as_ref().unwrap());
            let r = g.keys.iter().find(|(_, k)| *k == want).expect("tecla").0;
            assert!(r.y + r.h <= body.y + body.h + 0.5, "tecla dentro da janela");
            s.prompt_tap(r.cx(), r.cy());
        };
        tap(&mut s, K::Shift);
        tap(&mut s, K::Ch('A'));
        tap(&mut s, K::Ch('b'));
        tap(&mut s, K::Sym);
        tap(&mut s, K::Ch('#'));
        tap(&mut s, K::Back);
        tap(&mut s, K::Ch('!'));
        tap(&mut s, K::Space);
        assert_eq!(s.settings.prompt.as_ref().unwrap().text, "Ab! ");
        tap(&mut s, K::Cancel);
        assert!(s.settings.prompt.is_none());
        assert_eq!(s.take_wifi_request(), None);
    }
}
