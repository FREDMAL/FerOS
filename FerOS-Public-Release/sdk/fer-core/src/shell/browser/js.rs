//! Ponte entre o navegador e o motor de JavaScript (`jscore`).
//!
//! Uma página com `<script>` ganha um [`jscore::Page`]: o DOM é montado a partir do HTML, os scripts rodam em ordem
//! (os externos são baixados pelo `net-svc` no modo `MODE_SCRIPT`, um por vez, antes das imagens), e o desenho passa a
//! vir do DOM serializado de volta para HTML (`Page::html`) e lido pelo mesmo `netcore::html` de sempre.
//!
//! * Elementos com ouvinte de clique viram links `fer-js:N`; campos, botões e formulários levam `data-njs="N"`.
//! * O que o usuário digita vai para o DOM e dispara `input`; botões disparam `click`; o envio dispara `submit`
//!   (e só navega se nenhum script cancelar).
//! * Timers rodam a cada quadro da aba visível; mudanças no DOM redesenham no máximo 4 vezes por segundo.
//! * `alert()` vira um aviso na tela; `location.href = …`, `history.back()` e `location.reload()` navegam.
//! * `localStorage` vale por origem enquanto o sistema estiver ligado.
//! * Cada fase (carregar, um toque, uma rodada de timers) tem um teto de passos: página pesada não trava a tela.
use super::*;
use alloc::boxed::Box;
use jscore::{Nav, Page, Step};
use jscore::stack::on_big_stack as big;

/// HTML acima disto abre sem scripts (o DOM de uma página gigante não cabe com folga no heap do app).
pub(super) const MAX_JS_HTML: usize = 6 << 20;
/// Intervalo mínimo entre dois redesenhos causados por timers.
const RENDER_GAP: f32 = 0.25;
/// Janela que os scripts enxergam (`innerWidth`, `matchMedia`): a mesma largura dos `@media` do CSS.
const VIEWPORT: (u32, u32) = (html::MEDIA_WIDTH, 700);
/// Linhas guardadas do console de cada aba.
const MAX_LOG: usize = 200;

pub(super) struct JsTab {
    pub page: Page,
    /// `BrowserState::now` quando a página abriu (os timers contam a partir daí).
    t0: f32,
    /// Script externo a pedir e pedido em andamento.
    want: Option<String>,
    pub wait: Option<u32>,
    origin: String,
    rendered_at: f32,
    /// O DOM mudou e o desenho ainda não.
    pending: bool,
    /// Primeiro desenho depois de carregar ainda não feito (é quando se compara com a página sem scripts).
    first: bool,
    /// Letras de texto da página sem scripts (para detectar script que esconde tudo esperando o resto do site).
    static_chars: usize,
    pub log: Vec<String>,
    /// Identifica a página para as respostas de fetch/XHR (a aba pode ter trocado de página nesse meio-tempo).
    pub serial: u32,
    /// C3.183: a carga cedeu a vez (`Step::Yield`) e continua no próximo quadro.
    pub resume: bool,
    /// C3.183: digitação ainda não avisada ao script: (campo, primeira tecla, última tecla).
    pub typed: Option<(usize, f32, f32)>,
    /// C24: hora (ms da página) do último quadro de `requestAnimationFrame`.
    raf_at: f64,
}
impl JsTab {
    /// Ainda baixando ou rodando os scripts da carga?
    pub fn loading(&self) -> bool { self.want.is_some() || self.wait.is_some() || self.resume }
}

/// C3.183: o `input` da página sai quando a digitação para por este tempo (s)...
pub(super) const TYPE_QUIET: f32 = 0.15;
/// ...ou, digitando sem parar, no máximo a cada este tempo (s). A letra aparece no campo na hora, sempre.
pub(super) const TYPE_MAX_WAIT: f32 = 0.5;

/// A página tem scripts?
pub(super) fn wants_js(body: &[u8]) -> bool {
    body.len() <= MAX_JS_HTML && body.windows(7).any(|w| w.eq_ignore_ascii_case(b"<script"))
}

fn origin(url: &str) -> String {
    let (proto, host, _, port, ..) = jscore::page::url_parts(url);
    if port.is_empty() { format!("{proto}//{host}") } else { format!("{proto}//{host}:{port}") }
}

fn text_chars(d: &Doc) -> usize { d.blocks.iter().flat_map(|b| b.runs.iter()).map(|r| r.text.trim().len()).sum() }

/// Resultado de rodar código da página.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Fx { pub redrawn: bool, pub navigated: bool }

impl BrowserState {
    /// Chegou o HTML de uma página com scripts (a aba já mostra a versão sem scripts): monta o DOM e começa.
    pub(super) fn js_start(&mut self, ti: usize, body: &[u8]) {
        let t = &mut self.tabs[ti];
        let Load::Page { doc, .. } = &t.load else { return };
        let static_chars = text_chars(doc);
        let src = String::from_utf8_lossy(body);
        let (url, epoch) = (t.url.clone(), self.epoch_ms);
        let mut page = big(|| Page::new(&src, &url, epoch, 0, VIEWPORT));
        let org = origin(&t.url);
        if let Some((_, st)) = self.storage.iter().find(|(o, _)| *o == org) { page.rt.host.storage = st.clone(); }
        let serial = self.next_serial;
        self.next_serial = self.next_serial.wrapping_add(1).max(1);
        let t = &mut self.tabs[ti];
        t.js = Some(Box::new(JsTab { page, t0: self.now, want: None, wait: None, origin: org, rendered_at: self.now, pending: false, first: true, static_chars, log: Vec::new(), serial, resume: false, typed: None, raf_at: -1.0 }));
        self.js_drive(ti);
    }

    /// Roda os scripts até o próximo externo (ou até o fim) e aplica os efeitos.
    pub(super) fn js_drive(&mut self, ti: usize) {
        let Some(js) = self.tabs[ti].js.as_mut() else { return };
        match big(|| js.page.run()) {
            Step::NeedScript(u) => js.want = Some(u),
            // C3.183: a carga cedeu a vez (prazo da fatia): continua no próximo quadro
            Step::Yield => { js.resume = true; js.pending = true; }
            Step::Done => js.pending = true,
        }
        let done = !js.loading();
        self.js_effects(ti, done);
    }

    /// Pede o próximo script externo (aba atual primeiro). Endereço https sem TLS disponível: segue sem ele.
    pub(super) fn next_script(&mut self) -> bool {
        loop {
            if !self.has_slot() || self.net.state != 2 { return false; }
            let order: Vec<usize> = core::iter::once(self.cur).chain(0..self.tabs.len()).collect();
            let Some(ti) = order.into_iter().find(|&i| self.tabs.get(i).and_then(|t| t.js.as_ref()).is_some_and(|j| j.want.is_some() && j.wait.is_none())) else { return false };
            let tls = self.net.tls;
            let js = self.tabs[ti].js.as_mut().unwrap();
            let u = js.want.take().unwrap();
            match netcore::Url::parse(&u) {
                Ok(p) if !p.tls || tls => {
                    let id = self.send(np::MODE_SCRIPT, u, Vec::new());
                    if let Some(js) = self.tabs[ti].js.as_mut() { js.wait = Some(id); }
                    return true;
                }
                _ => { big(|| js.page.script_loaded(None)); self.js_drive(ti); }
            }
        }
    }

    /// Manda os fetch/XHR na fila enquanto houver vaga (deixa uma vaga livre para páginas e scripts).
    pub(super) fn next_fetch(&mut self) {
        while self.inflight.len() + 1 < np::MAX_PARALLEL && self.net.state == 2 && !self.fetch_q.is_empty() {
            let (serial, r) = self.fetch_q.remove(0);
            let tls_ok = self.net.tls || !r.url.starts_with("https:");
            if !tls_ok || r.body.len() > netcore::MAX_FETCH_BODY {
                self.deliver_fetch(serial, r.id, 0, "", &[]);
                continue;
            }
            let spec = netcore::FetchSpec { method: r.method, content_type: r.content_type, url: r.url, headers: r.headers }.encode();
            let id = self.send(np::MODE_FETCH, spec, r.body);
            self.fetch_map.push((id, serial, r.id));
        }
    }
    /// Entrega a resposta de um fetch/XHR à página `serial` (se ela ainda existe).
    fn deliver_fetch(&mut self, serial: u32, req: u32, status: u16, ctype: &str, body: &[u8]) {
        let Some(ti) = self.tabs.iter().position(|t| t.js.as_ref().is_some_and(|j| j.serial == serial)) else { return };
        let js = self.tabs[ti].js.as_mut().unwrap();
        if big(|| js.page.request_done(req, status, ctype, body)) { js.pending = true; }
        self.js_effects(ti, false);
    }
    /// Resposta do `net-svc` a um fetch/XHR? (`true` = era, já tratada)
    pub(super) fn js_fetch_done(&mut self, d: &np::Done, body: Option<&[u8]>) -> bool {
        let Some(k) = self.fetch_map.iter().position(|x| x.0 == d.id) else { return false };
        let (_, serial, req) = self.fetch_map.remove(k);
        let ok = (d.error == 0 || d.error == np::E_TRUNCATED) && d.status != 0;
        if ok { self.deliver_fetch(serial, req, d.status, &d.name, body.unwrap_or(&[])); } else { self.deliver_fetch(serial, req, 0, "", &[]); }
        true
    }

    /// Resposta do `net-svc` a um pedido de script? (`true` = era, já tratada)
    pub(super) fn js_script_done(&mut self, d: &np::Done, body: Option<&[u8]>) -> bool {
        let Some(ti) = self.tabs.iter().position(|t| t.js.as_ref().is_some_and(|j| j.wait == Some(d.id))) else { return false };
        let ok = d.error == 0 && (200..300).contains(&d.status);
        let code = body.filter(|_| ok).map(|b| String::from_utf8_lossy(b).into_owned());
        let js = self.tabs[ti].js.as_mut().unwrap();
        js.wait = None;
        big(|| js.page.script_loaded(code.as_deref()));
        self.js_drive(ti);
        true
    }

    /// Depois de qualquer código da página rodar: avisos, console, `localStorage`, navegação e redesenho
    /// (`force` = já, por ser uma ação do usuário ou o fim da carga; senão no máximo a cada `RENDER_GAP`).
    pub(super) fn js_effects(&mut self, ti: usize, force: bool) -> Fx {
        let now = self.now;
        let mut fx = Fx::default();
        let Some(js) = self.tabs[ti].js.as_mut() else { return fx };
        self.alerts.extend(js.page.take_alerts());
        for l in js.page.take_log() { js.log.push(l); self.console_dirty = true; }
        if js.log.len() > MAX_LOG { let cut = js.log.len() - MAX_LOG; js.log.drain(..cut); }
        let st = js.page.rt.host.storage.clone();
        match self.storage.iter_mut().find(|(o, _)| *o == js.origin) {
            Some(e) => e.1 = st,
            None if !st.is_empty() => { if self.storage.len() >= 32 { self.storage.remove(0); } self.storage.push((js.origin.clone(), st)); }
            None => {}
        }
        let nav = js.page.take_nav();
        let serial = js.serial;
        for r in js.page.take_requests() { self.fetch_q.push((serial, r)); }
        if js.page.dirty() { js.pending = true; }
        let loading = js.loading();
        // `document.title = …` não muda o DOM: o título da aba acompanha mesmo sem redesenho
        let title = js.page.title();
        if let (Some(tt), Load::Page { doc, .. }) = (title, &mut self.tabs[ti].load) { if doc.title != tt { doc.title = tt; } }
        let Some(js) = self.tabs[ti].js.as_mut() else { return fx };
        if js.pending && (force || now - js.rendered_at >= RENDER_GAP) {
            fx.redrawn = self.js_render(ti);
            if !loading { if let Some(js) = self.tabs[ti].js.as_mut() { js.first = false; } }
        }
        if let Some(n) = nav {
            fx.navigated = true;
            match n {
                Nav::Go(u) if u.starts_with("http://") || u.starts_with("https://") => {
                    if ti == self.cur { self.go(&u); } else { let t = &mut self.tabs[ti]; t.url = u.clone(); t.hist.truncate(t.hpos + 1); t.hist.push(u); t.hpos = t.hist.len() - 1; t.reset_load(np::MODE_PAGE); }
                }
                Nav::Go(_) => fx.navigated = false,
                Nav::Back => { if ti == self.cur { self.back(); } }
                Nav::Reload => self.tabs[ti].reset_load(np::MODE_PAGE),
            }
        }
        fx
    }

    /// Redesenha a aba a partir do DOM: imagens já baixadas são reaproveitadas pelo endereço, a rolagem e o foco
    /// ficam. `false` se a página voltou a ser a versão sem scripts.
    fn js_render(&mut self, ti: usize) -> bool {
        let now = self.now;
        let t = &mut self.tabs[ti];
        let Some(js) = t.js.as_mut() else { return false };
        js.pending = false;
        js.rendered_at = now;
        let tree = big(|| js.page.tree());
        let src = big(|| js.page.html());
        let mut doc = html::parse(src.as_bytes());
        if let Some(tt) = js.page.title() { doc.title = tt; }
        // script que esconde a página inteira (esperando código que não rodou aqui): fica a versão sem scripts
        if js.first && !js.loading() && js.static_chars > 2000 && text_chars(&doc) * 4 < js.static_chars {
            js.log.push("[aviso] os scripts esconderam quase toda a página: mostrando a versão sem JavaScript".into());
            t.js = None;
            t.tree = None;
            return false;
        }
        let Load::Page { doc: old, .. } = &mut t.load else { return false };
        let mut prev: Vec<(String, ImgState)> = old.images.iter().map(|i| i.src.clone()).zip(t.imgs.drain(..)).collect();
        t.imgs = doc.images.iter().map(|im| match prev.iter().position(|(s, _)| *s == im.src) { Some(k) => prev.swap_remove(k).1, None => ImgState::Pending }).collect();
        t.vals = doc.fields.iter().map(|f| f.value.clone()).collect();
        if t.focus.is_some_and(|f| doc.fields.get(f).is_none_or(|x| x.kind != html::FieldKind::Text)) { t.focus = None; }
        *old = doc;
        *t.wrap.borrow_mut() = None;
        // C3.193: o motor de CSS desenha o DOM dos scripts (mesmas folhas de estilo, estilo refeito)
        t.src = Some(alloc::rc::Rc::new(src.into_bytes()));
        t.tree = Some(alloc::rc::Rc::new(tree));
        t.src_ver = t.src_ver.wrapping_add(1);
        t.img_ver = t.img_ver.wrapping_add(1);
        true
    }

    /// Timers da aba atual (chamado a cada quadro com o navegador na frente).
    /// A aba da frente pediu `requestAnimationFrame` (e a carga já terminou).
    pub(super) fn wants_frame(&self) -> bool { self.tabs.get(self.cur).and_then(|t| t.js.as_ref()).is_some_and(|js| !js.loading() && js.page.wants_frame()) }

    /// `frame`: esta volta é um quadro do Compasso; `self.now` é então a hora em que ele aparece na tela, e é com ela
    /// que os `requestAnimationFrame` rodam (C24, N2½; antes eram um timer de 16 ms fora de fase com a tela).
    pub(super) fn js_tick(&mut self, frame: bool) -> Fx {
        let ti = self.cur;
        let now = self.now;
        let Some(js) = self.tabs.get_mut(ti).and_then(|t| t.js.as_mut()) else { return Fx::default() };
        if js.loading() { return Fx::default(); }
        let t_ms = ((now - js.t0).max(0.0) * 1000.0) as f64;
        let ms = t_ms as u64;
        let due = js.page.next_timer().is_some_and(|d| d <= ms);
        if due { big(|| js.page.tick(ms)); }
        // um quadro só por instante (o mesmo alvo duas vezes não roda de novo)
        let raf = frame && js.page.wants_frame() && t_ms > js.raf_at;
        if raf { js.raf_at = t_ms; big(|| js.page.frame(t_ms)); }
        if due || raf || js.pending { self.js_effects(ti, false) } else { Fx::default() }
    }

    /// Toque num elemento com ouvinte (`fer-js:N`).
    pub(super) fn js_click(&mut self, ti: usize, n: u32) -> Fx {
        let Some(js) = self.tabs[ti].js.as_mut() else { return Fx::default() };
        if let Some(u) = big(|| js.page.click(n)) { js.page.rt.host.navigate = Some(u); }
        self.js_effects(ti, true)
    }

    /// Toque num botão de uma página com scripts. `true` = algum script cancelou a ação padrão.
    pub(super) fn js_press(&mut self, ti: usize, n: u32) -> (bool, Fx) {
        let Some(js) = self.tabs[ti].js.as_mut() else { return (false, Fx::default()) };
        let prevented = big(|| js.page.press(n));
        (prevented, self.js_effects(ti, true))
    }

    /// Envio de formulário: dispara `submit`. `true` = cancelado.
    pub(super) fn js_submit(&mut self, ti: usize, form: u32) -> (bool, Fx) {
        let Some(js) = self.tabs[ti].js.as_mut() else { return (false, Fx::default()) };
        let prevented = big(|| js.page.submit(form));
        (prevented, self.js_effects(ti, true))
    }

    /// C3.183: uma tecla num campo da página: o valor já está em `vals` (aparece na hora); o script só fica sabendo
    /// depois (`js_typed_flush`), uma vez por pausa da digitação. Antes cada tecla rodava o `input` da página na hora.
    pub(super) fn js_type_later(&mut self, ti: usize, fi: usize) {
        let now = self.now;
        let prev = match self.tabs.get_mut(ti).and_then(|t| t.js.as_mut()) {
            Some(js) => match js.typed { Some((f, first, _)) if f == fi => { js.typed = Some((f, first, now)); return; } p => { js.typed = Some((fi, now, now)); p } },
            None => return,
        };
        // trocou de campo: o anterior é avisado já
        if let Some((f, ..)) = prev { self.js_typed(ti, f); }
    }
    /// Avisa o script da digitação pendente se ela pausou (ou se `force`: Enter, envio, toque fora). `true` se avisou.
    pub(super) fn js_typed_flush(&mut self, ti: usize, force: bool) -> bool {
        let now = self.now;
        let Some(js) = self.tabs.get_mut(ti).and_then(|t| t.js.as_mut()) else { return false };
        let Some((fi, first, last)) = js.typed else { return false };
        if !force && now - last < TYPE_QUIET && now - first < TYPE_MAX_WAIT { return false; }
        js.typed = None;
        self.js_typed(ti, fi);
        true
    }
    /// C3.183: continua UMA carga que cedeu a vez (uma por quadro). `true` se rodou.
    pub(super) fn js_resume(&mut self) -> bool {
        let Some(ti) = (0..self.tabs.len()).map(|k| (self.cur + k) % self.tabs.len()).find(|&i| self.tabs[i].js.as_ref().is_some_and(|j| j.resume)) else { return false };
        if let Some(js) = self.tabs[ti].js.as_mut() { js.resume = false; }
        self.js_drive(ti);
        true
    }

    /// O texto do campo `fi` mudou.
    pub(super) fn js_typed(&mut self, ti: usize, fi: usize) {
        let t = &mut self.tabs[ti];
        let Load::Page { doc, .. } = &t.load else { return };
        let Some(node) = doc.fields.get(fi).map(|f| f.node).filter(|n| *n != 0) else { return };
        let v = t.vals.get(fi).cloned().unwrap_or_default();
        let Some(js) = t.js.as_mut() else { return };
        if big(|| js.page.typed(node, &v)) { js.pending = true; }
        self.js_effects(ti, false);
    }

    /// Console de todas as abas com scripts, para o arquivo `/downloads/js-console.txt` (só quando mudou).
    pub fn take_console(&mut self) -> Option<String> {
        if !core::mem::take(&mut self.console_dirty) { return None; }
        let mut out = String::from("Console JavaScript do navegador do Fer (erros e console.log das páginas)\n");
        for t in &self.tabs {
            let Some(js) = t.js.as_ref() else { continue };
            out.push_str(&format!("\n== {} ==\n", t.url));
            for l in &js.log { out.push_str(l); out.push('\n'); }
        }
        Some(out)
    }
}
