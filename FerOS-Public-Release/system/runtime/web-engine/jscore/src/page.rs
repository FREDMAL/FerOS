//! Uma página com scripts: monta o DOM, roda os `<script>` em ordem (pedindo ao navegador os externos, um por vez),
//! dispara `DOMContentLoaded`/`load`, entrega o HTML atual para o desenhista, trata cliques em elementos com
//! ouvintes e roda os timers.
use crate::dom::{self, NodeKind, DOC};
use crate::rt::*;
use crate::value::Value;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

/// Teto de código de uma página (todos os scripts somados) e de um script externo.
pub const MAX_PAGE_JS: usize = 2 << 20;
/// Passos de JavaScript para carregar a página inteira, para cada ação do usuário e para cada rodada de timers.
pub const LOAD_STEPS: u64 = 40_000_000;
pub const EVENT_STEPS: u64 = 15_000_000;
pub const TIMER_STEPS: u64 = 4_000_000;
/// C3.183: prazos em tempo real (ms) de cada fase, quando a GUI deu um relógio. Uma tecla num campo nunca segura a tela
/// mais que `TYPE_MS`; os timers, no máximo `TIMER_MS` por quadro; cada script da carga, `SCRIPT_MS`, e a carga cede a
/// vez (`Step::Yield`) a cada `LOAD_SLICE_MS` para a tela continuar respondendo.
pub const TYPE_MS: u64 = 50;
pub const EVENT_MS: u64 = 400;
pub const TIMER_MS: u64 = 12;
pub const REPLY_MS: u64 = 120;
pub const SCRIPT_MS: u64 = 1500;
pub const LOAD_SLICE_MS: u64 = 60;

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Nav { Go(String), Back, Reload }

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Precisa do script externo neste endereço (já resolvido): o navegador baixa e chama `script_loaded`.
    NeedScript(String),
    /// C3.183: a carga passou do tempo da fatia: o navegador chama `run` de novo no próximo quadro.
    Yield,
    Done,
}

pub struct Page {
    pub rt: Rt,
    scripts: Vec<u32>,
    next: usize,
    waiting: bool,
    loaded: bool,
    js_bytes: usize,
    /// Mensagens novas do console (o navegador grava num registro).
    pub log_from: usize,
    /// C31: `<script type="module">` (rodam depois dos clássicos, em ordem, antes do `DOMContentLoaded`).
    modules: Vec<u32>,
    modules_started: bool,
}

fn is_js(ty: Option<&str>) -> bool {
    match ty.map(|t| t.trim().to_ascii_lowercase()) {
        None => true,
        Some(t) => t.is_empty() || matches!(t.as_str(), "text/javascript" | "application/javascript" | "application/x-javascript" | "text/ecmascript" | "application/ecmascript" | "text/jscript"),
    }
}

impl Page {
    pub fn new(html: &str, url: &str, epoch_ms: u64, tz_offset_min: i32, viewport: (u32, u32)) -> Page {
        let mut rt = Rt::new();
        rt.host.url = url.into();
        rt.host.epoch_ms = epoch_ms;
        rt.host.tz_offset_min = tz_offset_min;
        rt.host.viewport = viewport;
        rt.budget = LOAD_STEPS;
        // o documento em branco do motor sai: entra o da página
        rt.dom.nodes.truncate(1);
        rt.dom.nodes[0].children.clear();
        rt.node_objs.truncate(1);
        rt.dom.parse_document(html);
        // atributos on… do HTML viram ouvintes
        let mut handlers = Vec::new();
        for n in rt.dom.descendants(DOC) {
            if let NodeKind::Element { attrs, .. } = &rt.dom.nodes[n as usize].kind {
                for (k, v) in attrs { if k.len() > 2 && k.starts_with("on") { handlers.push((n, k[2..].to_string(), v.clone())); } }
            }
        }
        for (n, ev, code) in handlers { dom::compile_handler(&mut rt, n, &ev, &code); }
        // C31: com módulos funcionando, `<script nomodule>` (a versão antiga para navegadores sem módulos) não roda
        let scripts = rt.dom.descendants(DOC).into_iter().filter(|n| rt.dom.tag(*n) == "script" && is_js(rt.dom.attr(*n, "type")) && rt.dom.attr(*n, "nomodule").is_none()).collect();
        let modules = rt.dom.descendants(DOC).into_iter().filter(|n| rt.dom.tag(*n) == "script" && rt.dom.attr(*n, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("module"))).collect();
        rt.dom.dirty = false;
        Page { rt, scripts, next: 0, waiting: false, loaded: false, js_bytes: 0, log_from: 0, modules, modules_started: false }
    }

    /// Roda os scripts até precisar de um externo (ou até o fim).
    pub fn run(&mut self) -> Step {
        let slice_end = self.rt.clock.map(|c| c().saturating_add(LOAD_SLICE_MS));
        let mut ran = false;
        while self.next < self.scripts.len() {
            if self.waiting { return Step::Done; }
            // já rodou algo nesta fatia e o tempo dela acabou: devolve a tela (a GUI chama de novo no próximo quadro)
            if ran && slice_end.zip(self.rt.clock).is_some_and(|(e, c)| c() >= e) { return Step::Yield; }
            let s = self.scripts[self.next];
            if let Some(src) = self.rt.dom.attr(s, "src") {
                if !src.trim().is_empty() {
                    let url = resolve_url(&self.rt.host.url, src.trim());
                    if url.starts_with("http://") || url.starts_with("https://") {
                        self.waiting = true;
                        return Step::NeedScript(url);
                    }
                }
                self.next += 1;
                continue;
            }
            let code = self.rt.dom.text_content(s);
            self.exec(s, &code);
            self.next += 1;
            ran = true;
        }
        // C31: os módulos baixam pela rede da página (como um fetch) e rodam em ordem; a carga só termina com eles
        if !self.modules.is_empty() {
            if !self.modules_started { self.modules_started = true; self.start_modules(); self.rt.run_jobs(); }
            if !self.rt.host.modules_done { return Step::Done; }
        }
        self.finish_load();
        Step::Done
    }

    /// `DOMContentLoaded` e `load` (uma vez).
    fn finish_load(&mut self) {
        if self.loaded { return; }
        self.loaded = true;
        self.rt.dom.dirty = true;
        let budget = self.rt.budget;
        self.rt.phase(0, EVENT_MS);
        self.rt.budget = budget;
        dom::dispatch(&mut self.rt, DOC, "DOMContentLoaded", None);
        dom::dispatch(&mut self.rt, DOC, "load", None);
    }

    /// C31: entrega a lista de `<script type="module">` ao carregador (endereço; código, se for embutido).
    fn start_modules(&mut self) {
        let mut items = Vec::new();
        for (i, &n) in self.modules.clone().iter().enumerate() {
            let pair = match self.rt.dom.attr(n, "src").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                Some(src) => vec![Value::str(&resolve_url(&self.rt.host.url, &src)), Value::Undef],
                None => {
                    let code = self.rt.dom.text_content(n);
                    if self.js_bytes + code.len() > MAX_PAGE_JS { continue; }
                    self.js_bytes += code.len();
                    let base = self.rt.host.url.split('#').next().unwrap_or("").to_string();
                    vec![Value::str(&format!("{base}#module-{i}")), Value::str(&code)]
                }
            };
            if let Ok(a) = self.rt.new_array(pair) { items.push(a); }
        }
        let budget = self.rt.budget;
        self.rt.phase(0, SCRIPT_MS);
        self.rt.budget = budget;
        let Ok(list) = self.rt.new_array(items) else { self.rt.host.modules_done = true; return };
        let g = Value::Obj(self.rt.global);
        match self.rt.get(&g, "__fer_module_page") {
            Ok(f) if self.rt.is_callable(&f) => { let _ = self.rt.call_task(&f, Value::Undef, &[list]); }
            _ => self.rt.host.modules_done = true,
        }
    }
    /// C31: os módulos terminaram depois de uma resposta da rede: fecha a carga.
    fn modules_settled(&mut self) {
        if self.modules_started && !self.loaded && self.rt.host.modules_done && self.next >= self.scripts.len() && !self.waiting { self.finish_load(); }
    }

    /// Chegou o script externo pedido (`None` = falhou: segue sem ele).
    pub fn script_loaded(&mut self, body: Option<&str>) {
        if !self.waiting { return; }
        self.waiting = false;
        let s = self.scripts[self.next];
        match body {
            Some(code) => self.exec(s, code),
            None => { let src = self.rt.dom.attr(s, "src").unwrap_or("").to_string(); self.rt.console.push(format!("[aviso] não consegui baixar o script {src}")); }
        }
        self.next += 1;
    }

    fn exec(&mut self, node: u32, code: &str) {
        if self.js_bytes + code.len() > MAX_PAGE_JS { self.rt.console.push("[aviso] scripts demais nesta página: o resto não roda".into()); return; }
        self.js_bytes += code.len();
        // C3.183: cada script tem o seu prazo (o teto de passos da carga continua somando)
        let budget = self.rt.budget;
        self.rt.phase(0, SCRIPT_MS);
        self.rt.budget = budget;
        let g = self.rt.global;
        self.rt.define(g, "\0current_script", Value::Num(node as f64), false);
        self.rt.obj_mut(g).props.remove("\0write_anchor");
        let _ = self.rt.run_script(code);
        self.rt.obj_mut(g).props.remove("\0current_script");
    }

    /// Nós com ouvinte de clique (viram links no desenho).
    pub fn clickable(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.rt.listeners.iter().filter(|l| &*l.1 == "click" && l.0 != u32::MAX).map(|l| l.0).collect();
        // links `javascript:` também
        for n in self.rt.dom.descendants(DOC) { if self.rt.dom.tag(n) == "a" && self.rt.dom.attr(n, "href").is_some_and(|h| h.trim_start().to_ascii_lowercase().starts_with("javascript:")) { v.push(n); } }
        v.sort_unstable();
        v.dedup();
        v
    }

    /// HTML atual para o desenhista.
    pub fn html(&mut self) -> String { let c = self.clickable(); self.rt.dom.dirty = false; self.rt.dom.to_html(&c) }
    /// A árvore do DOM para o motor de CSS (sem passar por HTML). Não limpa `dirty`: vai junto com [`Page::html`].
    pub fn tree(&self) -> html5::Tree { let c = self.clickable(); self.rt.dom.to_tree(&c) }
    pub fn dirty(&self) -> bool { self.rt.dom.dirty }

    /// Toque num elemento com ouvinte (`fer-js:N`). Devolve para onde navegar, se for o caso (um `<a href>` cujo
    /// clique ninguém cancelou).
    pub fn click(&mut self, n: u32) -> Option<String> {
        if n as usize >= self.rt.dom.nodes.len() { return None; }
        self.phase(EVENT_STEPS, EVENT_MS);
        let prevented = dom::dispatch(&mut self.rt, n, "click", None);
        if prevented { return None; }
        // o <a> clicado (ou o <a> em volta)
        let mut x = Some(n);
        while let Some(e) = x {
            if self.rt.dom.tag(e) == "a" {
                if let Some(h) = self.rt.dom.attr(e, "href").map(String::from) {
                    let t = h.trim();
                    if let Some(code) = t.strip_prefix("javascript:").or_else(|| t.strip_prefix("JavaScript:")) { let code = percent_decode(code); let _ = self.rt.run_script(&code); return None; }
                    if t.starts_with('#') || t.is_empty() { return None; }
                    return Some(resolve_url(&self.rt.host.url, t));
                }
            }
            x = self.rt.dom.nodes[e as usize].parent;
        }
        None
    }

    /// O usuário digitou num campo: o valor vai para o DOM (sem pedir redesenho) e dispara `input`.
    /// Devolve `true` se algum script mudou a página.
    fn phase(&mut self, steps: u64, ms: u64) { self.rt.phase(steps, ms); }
    /// Quantas vezes um script foi parado pelo prazo de tempo real.
    pub fn aborted_late(&self) -> u32 { self.rt.aborted_late }

    pub fn typed(&mut self, n: u32, value: &str) -> bool {
        if n as usize >= self.rt.dom.nodes.len() { return false; }
        self.phase(EVENT_STEPS, TYPE_MS);
        let was = self.rt.dom.dirty;
        if self.rt.dom.tag(n) == "textarea" { self.rt.dom.set_text(n, value); } else { self.rt.dom.set_attr(n, "value", value); }
        self.rt.dom.dirty = was;
        dom::dispatch(&mut self.rt, n, "input", None);
        self.rt.dom.dirty
    }
    /// Dispara `change` (o campo perdeu o foco ou foi enviado).
    pub fn changed(&mut self, n: u32) { if (n as usize) < self.rt.dom.nodes.len() { self.phase(EVENT_STEPS, EVENT_MS); dom::dispatch(&mut self.rt, n, "change", None); } }
    /// Envio do formulário `form`: dispara `submit`. `true` = algum script cancelou (o navegador não navega).
    pub fn submit(&mut self, form: u32) -> bool {
        if form as usize >= self.rt.dom.nodes.len() { return false; }
        self.phase(EVENT_STEPS, EVENT_MS);
        dom::dispatch(&mut self.rt, form, "submit", None)
    }
    /// Clique num botão/campo (sem seguir `href`). `true` = cancelado.
    pub fn press(&mut self, n: u32) -> bool {
        if n as usize >= self.rt.dom.nodes.len() { return false; }
        self.phase(EVENT_STEPS, EVENT_MS);
        dom::dispatch(&mut self.rt, n, "click", None)
    }
    /// Pedido de navegação feito por script (`location.href = …`, `history.back()`, `location.reload()`).
    pub fn take_nav(&mut self) -> Option<Nav> {
        let h = &mut self.rt.host;
        if let Some(u) = h.navigate.take() { return Some(Nav::Go(resolve_url(&h.url, &u))); }
        if core::mem::take(&mut h.back) { return Some(Nav::Back); }
        if core::mem::take(&mut h.reload) { return Some(Nav::Reload); }
        None
    }
    /// `alert()`/`confirm()`/`prompt()` desde a última chamada.
    pub fn take_alerts(&mut self) -> Vec<String> { core::mem::take(&mut self.rt.host.alerts) }
    /// Pedidos de rede (`fetch`/XHR) novos que o navegador deve fazer.
    pub fn take_requests(&mut self) -> Vec<dom::FetchReq> { core::mem::take(&mut self.rt.host.requests) }
    /// Chegou a resposta do pedido `id`: `status` 0 = falhou (a promessa é rejeitada com `TypeError`, como no navegador).
    /// Roda as reações (os `.then`) na hora. `true` se a página mudou.
    pub fn request_done(&mut self, id: u32, status: u16, content_type: &str, body: &[u8]) -> bool {
        let Some(i) = self.rt.host.pending.iter().position(|p| p.0 == id) else { return false };
        let (_, p, url) = self.rt.host.pending.remove(i);
        self.phase(EVENT_STEPS, REPLY_MS);
        if status == 0 {
            let e = self.rt.error_obj(self.rt.protos.type_error, "Failed to fetch");
            crate::builtins::settle(&mut self.rt, p, false, e);
        } else {
            let text = String::from_utf8_lossy(body).into_owned();
            let v = [Value::Num(status as f64), Value::str(content_type), Value::Str(alloc::rc::Rc::from(text.as_str())), Value::str(""), Value::Str(alloc::rc::Rc::from(url.as_str()))];
            match self.rt.new_array(v.to_vec()) { Ok(a) => { let _ = crate::builtins::resolve_promise(&mut self.rt, p, a); } Err(_) => return false }
        }
        self.rt.run_jobs();
        self.modules_settled();
        self.rt.dom.dirty
    }
    /// Pedidos de rede ainda sem resposta.
    pub fn requests_pending(&self) -> usize { self.rt.host.pending.len() }

    /// Ainda há script externo para baixar ou rodar?
    pub fn loading(&self) -> bool { !self.loaded }

    /// Roda os timers vencidos (`now` = ms desde a abertura da página). `true` se o DOM mudou.
    pub fn tick(&mut self, now: u64) -> bool {
        self.phase(TIMER_STEPS, TIMER_MS);
        self.rt.run_timers(now);
        self.rt.dom.dirty
    }
    pub fn next_timer(&self) -> Option<u64> { self.rt.next_timer_due() }

    /// C24 (N2½): a página pediu `requestAnimationFrame` (o navegador precisa de quadros do Compasso).
    pub fn wants_frame(&self) -> bool { !self.rt.raf.is_empty() }
    /// Um quadro: roda os `requestAnimationFrame` pedidos até agora com `t_ms` (ms desde a abertura da página, na hora
    /// em que o quadro aparece). Os pedidos feitos dentro deles ficam para o quadro seguinte, como manda a especificação.
    /// `true` se o DOM mudou.
    pub fn frame(&mut self, t_ms: f64) -> bool {
        if self.rt.raf.is_empty() { return self.rt.dom.dirty; }
        self.phase(TIMER_STEPS, TIMER_MS);
        let t_ms = if t_ms.is_finite() { t_ms.max(0.0) } else { 0.0 };
        // `performance.now()` dentro do quadro não fica atrás do carimbo dele
        self.rt.now_ms = self.rt.now_ms.max(t_ms as u64);
        let cbs = core::mem::take(&mut self.rt.raf);
        self.rt.in_frame = true;
        for (id, f) in cbs {
            // cancelado por um anterior do mesmo quadro
            if self.rt.raf_cancelled(id) { continue; }
            self.rt.call_task(&f, Value::Undef, &[Value::Num(t_ms)]);
        }
        self.rt.raf_cancel_clear();
        self.rt.dom.dirty
    }

    /// Mensagens novas do console.
    pub fn take_log(&mut self) -> Vec<String> { let v = self.rt.console[self.log_from..].to_vec(); self.log_from = self.rt.console.len(); v }
    pub fn title(&self) -> Option<String> { self.rt.host.title.clone() }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() + 0 && i + 2 <= b.len() - 1 { if let Ok(v) = u8::from_str_radix(core::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) { out.push(v); i += 3; continue; } }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Partes de um endereço: (protocolo com ":", host, host, porta, caminho, busca com "?", âncora com "#").
pub fn url_parts(u: &str) -> (String, String, String, String, String, String, String) {
    let (proto, rest) = match u.find("://") { Some(p) => (format!("{}:", &u[..p]), &u[p + 3..]), None => (String::new(), u) };
    let (rest, hash) = match rest.find('#') { Some(p) => (&rest[..p], rest[p..].to_string()), None => (rest, String::new()) };
    let (rest, search) = match rest.find('?') { Some(p) => (&rest[..p], rest[p..].to_string()), None => (rest, String::new()) };
    let (hostport, path) = match rest.find('/') { Some(p) => (&rest[..p], rest[p..].to_string()), None => (rest, String::from("/")) };
    let (host, port) = match hostport.rfind(':') { Some(p) if !hostport.contains(']') || p > hostport.find(']').unwrap_or(0) => (hostport[..p].to_string(), hostport[p + 1..].to_string()), _ => (hostport.to_string(), String::new()) };
    let search = if search == "?" { String::new() } else { search };
    let hash = if hash == "#" { String::new() } else { hash };
    (proto, host.clone(), host, port, path, search, hash)
}

/// Resolve `rel` contra a página `base` (absoluto, `//host`, `/caminho`, `?busca`, `#âncora`, relativo com `..`).
pub fn resolve_url(base: &str, rel: &str) -> String {
    let rel = rel.trim();
    if rel.contains("://") || rel.starts_with("data:") || rel.starts_with("javascript:") || rel.starts_with("mailto:") || rel.starts_with("fer://") { return rel.into(); }
    let (proto, host, _, port, path, search, _) = url_parts(base);
    let origin = format!("{}//{}{}", proto, host, if port.is_empty() { String::new() } else { format!(":{port}") });
    if let Some(r) = rel.strip_prefix("//") { return format!("{proto}//{r}"); }
    if rel.starts_with('#') { return format!("{origin}{path}{search}{rel}"); }
    if rel.starts_with('?') { return format!("{origin}{path}{rel}"); }
    if rel.is_empty() { return format!("{origin}{path}{search}"); }
    let joined = if rel.starts_with('/') { rel.to_string() } else { format!("{}{}", &path[..path.rfind('/').map_or(0, |p| p + 1)], rel) };
    // normaliza `.` e `..`
    let (p, tail) = match joined.find(['?', '#']) { Some(i) => (&joined[..i], &joined[i..]), None => (joined.as_str(), "") };
    let mut segs: Vec<&str> = Vec::new();
    for s in p.split('/').skip(1) { match s { "." => {} ".." => { segs.pop(); } s => segs.push(s) } }
    let ends_slash = p.ends_with('/') || p.ends_with("/.") || p.ends_with("/..");
    let mut out = format!("{origin}/{}", segs.join("/"));
    if ends_slash && !out.ends_with('/') { out.push('/'); }
    out.push_str(tail);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls() {
        assert_eq!(resolve_url("https://a.com/x/y.html?q=1", "z.js"), "https://a.com/x/z.js");
        assert_eq!(resolve_url("https://a.com/x/y.html", "../z.js"), "https://a.com/z.js");
        assert_eq!(resolve_url("https://a.com/x/", "/r?a=b"), "https://a.com/r?a=b");
        assert_eq!(resolve_url("https://a.com:8080/x", "//cdn.b.com/j.js"), "https://cdn.b.com/j.js");
        assert_eq!(resolve_url("http://a.com/p?x", "#top"), "http://a.com/p?x#top");
        let p = url_parts("https://h.com:81/a/b?c=1#d");
        assert_eq!((p.0.as_str(), p.1.as_str(), p.3.as_str(), p.4.as_str(), p.5.as_str(), p.6.as_str()), ("https:", "h.com", "81", "/a/b", "?c=1", "#d"));
    }
}
