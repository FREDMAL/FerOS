//! App **Navegador**, igual ao do Fer original: uma única barra compacta (voltar/avançar/recarregar/início · endereço ·
//! "+" e as abas como **bolinhas** · menu ⋮), tema escuro.
//!
//! **Motor de páginas** (ver `netcore::html`): HTML tolerante + CSS (cores, fundo, negrito, tamanho, alinhamento,
//! `display:none`, Box Model inicial (`margin`/`padding`/`border`/`width`/`height`), seletores com descendente/filho/atributo, `@media`), listas, links **clicáveis**, formulários GET,
//! imagens, `<pre>`, `<hr>`. **JavaScript** pelo `jscore` (ver `browser/js.rs`): os scripts da página mexem no DOM e o
//! desenho acompanha. Sem tabelas reais, float/grid; Flexbox inicial disponível (C3.117.1). A página é desenhada sobre um "papel" claro (como
//! os sites esperam); a barra do navegador continua escura. Arquivos que não são texto vão direto para `/downloads`;
//! se forem áudio (MP3, AAC/M4A, WAV, FLAC, Ogg Vorbis, Opus) a aba vira um **player** que já toca, e `<audio>`/`<video>` das páginas viram
//! links para ele.
//! Páginas internas: `fer://inicio`, `sobre` e `rede`.
//!
//! Este módulo é puro (sem E/S): o laço principal troca mensagens com o `net-svc` e usa `take_net_request`,
//! `net_state`, `net_wants_body` e `net_done` (ver `fer-gui`).
use super::files::fit;
use super::*;
use super::music::ExternalMediaOwner;
use core::cell::{Cell, RefCell};
use netcore::html::{self, Align as HAlign, Doc, Kind};
use netcore::proto as np;

mod js;
mod webview;

pub(super) const MAX_BTABS: usize = 6;
/// Nova aba (como o `fer:inicio` do Fer original): campo de pesquisa e atalhos.
pub const HOME: &str = "fer://inicio";
/// Página inicial do navegador (botão casinha e primeira aba).
pub const START_URL: &str = "https://www.google.com.br";

/// Estado de carregamento de uma aba.
pub(super) enum Load {
    /// Precisa (re)carregar; o `u8` é o modo (`np::MODE_PAGE` ou `np::MODE_DOWNLOAD`).
    Fresh(u8),
    /// Pedido `id` em andamento no `net-svc`.
    Wait(u32),
    /// Página interna (nada a carregar).
    Idle,
    Err { code: i16, status: u16 },
    Page { doc: Doc, status: u16, cut: bool },
    Saved { name: String, size: u32, trunc: bool },
}

/// Uma palavra posicionada (x relativo à coluna).
#[derive(Clone, Debug, PartialEq)]
struct Piece { text: String, x: f32, w: f32, px: f32, bold: bool, color: html::Rgba, underline: bool, link: u16, /// campo de formulario (indice+1) e sua altura
    field: u16, img: u16, fh: f32 }
/// Uma linha já quebrada. `top` = margem acima; `h` = altura da linha.
#[derive(Clone, Debug, PartialEq)]
struct VLine { top: f32, h: f32, flow_top: f32, flow_h: f32, flex_group: u16, flex_item: u16, flex: Option<html::FlexStyle>, dx: f32, dy: f32, bg: html::Rgba, border: [u16; 4], border_color: html::Rgba, box_x: f32, box_w: f32, border_mt: f32, border_mb: f32, indent_bar: Option<f32>, rule: bool, marker: Option<(String, f32)>, pieces: Vec<Piece> }
/// Linhas quebradas e onde cada uma começa (px a partir do topo do conteúdo).
/// Layout da página. C3.124: feito em FATIAS (`step`): cada quadro quebra alguns blocos e só então aceita entrada e
/// desenha de novo. `lines` só tem linhas FINAIS (Flexbox já aplicado ao contêiner inteiro); o que ainda pode mudar
/// (um contêiner flex que continua no próximo bloco) espera em `tail`.
struct Wrap { key: (u32, u32, u32), lines: Vec<VLine>, ys: Vec<f32>, total: f32, next_block: usize, tail: Vec<VLine>, complete: bool }
impl Wrap {
    /// Layout vazio, a ser feito em fatias.
    fn start(key: (u32, u32, u32)) -> Wrap { Wrap { key, lines: Vec::new(), ys: Vec::new(), total: 0.0, next_block: 0, tail: Vec::new(), complete: false } }
    fn push_final(&mut self, l: VLine) { self.ys.push(self.total); self.total += l.flow_top + l.flow_h; self.lines.push(l); }
    /// Quebra blocos até gastar `budget` (palavras medidas; ao menos um bloco por chamada). Devolve se terminou.
    /// O resultado final é idêntico a `wrap_doc` (teste `c3124_layout_in_slices_is_identical_to_the_one_shot_layout`).
    fn step(&mut self, fonts: &mut Fonts, u: f32, width: f32, doc: &Doc, imgs: &[ImgState], budget: usize) -> bool {
        if self.complete { return true; }
        let mut work = 0usize;
        while self.next_block < doc.blocks.len() && (work == 0 || work < budget) {
            work += wrap_block(fonts, u, width, doc, self.next_block, imgs, &mut self.tail);
            self.next_block += 1;
        }
        let done = self.next_block >= doc.blocks.len();
        // só passa adiante linhas finais: o grupo flex do fim pode continuar no próximo bloco
        let cut = if done { self.tail.len() } else {
            match self.tail.last().map(|l| l.flex_group) {
                Some(g) if g != 0 => { let mut k = self.tail.len(); while k > 0 && self.tail[k - 1].flex_group == g { k -= 1; } k }
                _ => self.tail.len(),
            }
        };
        if cut > 0 {
            let mut fin: Vec<VLine> = self.tail.drain(..cut).collect();
            apply_flex_layout(&mut fin, width, u);
            for l in fin { self.push_final(l); }
        }
        self.complete = done;
        done
    }
}

/// Estado de uma imagem da página (índice = `Doc::images`).
enum ImgState { Pending, Wait(u32), Ready(Canvas), Failed }
/// Largura/altura máximas guardadas por imagem (a decodificação reduz até caber) e orçamento total de pixels
/// decodificados em todas as abas (o heap do app é pequeno).
const IMG_BOX: (u32, u32) = (900, 900);
const IMG_BUDGET_PX: u64 = 1_500_000;
/// C3.123: intervalo mínimo entre dois layouts da página causados só pela chegada de imagens (s).
const RELAYOUT_MIN_S: f32 = 0.15;
/// C3.124: trabalho de layout por quadro (palavras medidas). Uma página grande é quebrada em vários quadros, com o toque
/// lido e a tela desenhada entre eles; páginas comuns cabem numa fatia só (o mesmo resultado de antes, no mesmo quadro).
const LAYOUT_SLICE_WORK: usize = 2500;
const MAX_IMG_SHOWN: usize = 16;

pub(super) struct BTab {
    pub url: String,
    hist: Vec<String>,
    hpos: usize,
    pub load: Load,
    /// Rolagem em px (o topo do conteúdo que aparece no alto da página) e velocidade do arremesso (px/s).
    scroll: f32,
    vel: f32,
    wrap: RefCell<Option<Wrap>>,
    /// Áreas clicáveis dos links desenhados da última vez (para o toque).
    hits: RefCell<Vec<(Rect, u16)>>,
    /// Áreas dos campos/botões de formulário (índice do campo).
    fhits: RefCell<Vec<(Rect, usize)>>,
    /// Valores digitados (um por `Doc::fields`), campo com o foco e aviso curto da página.
    vals: Vec<String>,
    imgs: Vec<ImgState>,
    /// Muda a cada mudança de estado de imagem (invalida o layout em cache).
    img_ver: u32,
    /// C3.123: quando o layout da página foi refeito pela última vez (relógio do shell) e quantas vezes (diagnóstico).
    wrap_at: Cell<f32>,
    relayouts: Cell<u32>,
    /// C3.124: layout novo sendo feito em fatias enquanto o anterior (completo) continua na tela.
    pending: RefCell<Option<Wrap>>,
    focus: Option<usize>,
    notice: Option<&'static str>,
    /// (altura do conteúdo, altura visível) em px da última vez que desenhou — para limitar a rolagem.
    metrics: Cell<(f32, f32)>,
    /// Página com scripts rodando (o desenho vem do DOM dela).
    js: Option<alloc::boxed::Box<js::JsTab>>,
    /// C23: `<meta http-equiv=refresh>` da página: quando (relógio do navegador) e para onde.
    refresh: Option<(f32, String)>,
    /// C3.193: HTML de onde a página saiu (o do servidor ou o DOM dos scripts) e a versão dele, as folhas de estilo
    /// externas e o desenho do motor de CSS.
    src: Option<alloc::rc::Rc<Vec<u8>>>,
    /// C24 (um DOM só): com scripts, a árvore do DOM deles; o motor de CSS a usa direto (o `src` fica só para o `Doc`).
    tree: Option<alloc::rc::Rc<netcore::html5::Tree>>,
    src_ver: u32,
    css: Vec<(String, webview::CssState)>,
    css_ver: u32,
    web: RefCell<Option<webview::WebView>>,
    /// C3.195: imagens que só o CSS pede (fundos, `content: url()`) ou que passaram do teto do `Doc`: (endereço como
    /// escrito, estado). O motor acrescenta ao desenhar; baixam pela mesma fila das outras.
    extra: RefCell<Vec<(String, ImgState)>>,
}
impl BTab {
    fn new(url: &str) -> BTab { BTab { url: url.into(), hist: alloc::vec![url.into()], hpos: 0, load: Load::Fresh(np::MODE_PAGE), scroll: 0.0, vel: 0.0, wrap: RefCell::new(None), hits: RefCell::new(Vec::new()), fhits: RefCell::new(Vec::new()), vals: Vec::new(), imgs: Vec::new(), img_ver: 0, wrap_at: Cell::new(f32::NEG_INFINITY), relayouts: Cell::new(0), pending: RefCell::new(None), focus: None, notice: None, metrics: Cell::new((0.0, 0.0)), js: None, refresh: None, src: None, tree: None, src_ver: 0, css: Vec::new(), css_ver: 0, web: RefCell::new(None), extra: RefCell::new(Vec::new()) } }
    fn max_scroll(&self) -> f32 { let (total, view) = self.metrics.get(); (total - view).max(0.0) }
    fn reset_load(&mut self, mode: u8) { self.refresh = None; self.load = Load::Fresh(mode); self.scroll = 0.0; self.vel = 0.0; *self.wrap.borrow_mut() = None; *self.pending.borrow_mut() = None; self.focus = None; self.notice = None; self.vals.clear(); self.imgs.clear(); self.img_ver = self.img_ver.wrapping_add(1); self.js = None; self.src = None; self.tree = None; self.src_ver = self.src_ver.wrapping_add(1); self.css.clear(); self.css_ver = self.css_ver.wrapping_add(1); *self.web.borrow_mut() = None; self.extra.borrow_mut().clear(); }
    #[cfg(test)]
    fn title(&self) -> String {
        match self.url.as_str() {
            HOME => "Nova aba".into(),
            "fer://sobre" => "Sobre".into(),
            "fer://rede" => "Rede".into(),
            u => match &self.load {
                Load::Page { doc, .. } if !doc.title.is_empty() => doc.title.clone(),
                _ => host(u).trim_start_matches("www.").into(),
            },
        }
    }
}

/// Pedido de rede para o laço principal enviar ao `net-svc`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRequest { pub id: u32, pub mode: u8, pub url: String, /// corpo de um `fetch`/XHR (a GUI grava em `np::body_path(id)` antes de pedir)
    pub body: Vec<u8> }

/// Estado da placa/rede informado pelo `net-svc`. `state`: 255 = ainda não perguntou/respondeu, 0 = sem placa
/// (ou sem serviço), 1 = placa achada, esperando DHCP, 2 = pronto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetInfo { pub state: u8, pub ip: [u8; 4], pub mac: [u8; 6], /// HTTPS disponível (RDRAND + relógio)?
    pub tls: bool }

pub(super) struct BrowserState {
    pub tabs: Vec<BTab>,
    pub net: NetInfo,
    outbox: Vec<NetRequest>,
    /// Pedidos em andamento no `net-svc` (vários ao mesmo tempo, até `np::MAX_PARALLEL`).
    inflight: Vec<(u32, u8)>,
    /// `fetch`/XHR das páginas esperando vaga: (série da página, pedido).
    fetch_q: Vec<(u32, jscore::dom::FetchReq)>,
    /// Pedido de rede de `fetch` → (série da página, id do pedido na página).
    fetch_map: Vec<(u32, u32, u32)>,
    /// Número de série da próxima página com scripts.
    next_serial: u32,
    next_id: u32,
    pub cur: usize,
    pub editing: bool,
    pub input: String,
    /// Primeira tecla digitada substitui todo o texto (como "selecionar tudo" ao focar).
    fresh: bool,
    pub menu: bool,
    /// Arquivo de áudio que o navegador mandou tocar (`/downloads/...`): para quando nenhuma aba mostra mais o player.
    pub media: Option<String>,
    /// Relógio do shell (s) e hora do sistema (ms desde 1970) para os scripts.
    now: f32,
    pub epoch_ms: u64,
    /// `localStorage` por origem (dura enquanto o sistema estiver ligado).
    storage: Vec<(String, Vec<(String, String)>)>,
    /// `alert()` das páginas ainda não mostrados.
    alerts: Vec<String>,
    /// Console mudou desde a última gravação.
    console_dirty: bool,
    /// Arraste em andamento na página (rolagem pelo dedo ou pela barra lateral).
    drag: Option<BDrag>,
    /// O navegador estava na frente no quadro anterior (para recarregar ao abrir) e a rede estava pronta.
    was_fg: bool,
    net_ready: bool,
    /// C3.184: o navegador roda num processo próprio (`webremote`): esta cópia fica parada.
    pub remote: super::webremote::WebRemote,
    /// C3.193: desenhar as páginas com o motor de CSS (`netcore::web`). Ligado no navegador em processo próprio
    /// (`web-app`); `css=0` em `/config/navegador.cfg` volta ao desenho antigo.
    pub css_engine: bool,
    /// C23: endereços finais (depois de redirecionamento) de pedidos que acabaram de voltar.
    final_urls: Vec<(u32, String)>,
}

/// Arraste dentro da página.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BDrag {
    /// Dedo na página: (y inicial, rolagem inicial, já virou arraste).
    Page { y0: f32, s0: f32, moved: bool },
    /// Dedo na barra de rolagem: distância entre o dedo e o topo do polegar.
    Bar { grab: f32 },
}

/// Barra de rolagem lateral minimalista: (trilho, polegar). `None` se a página cabe inteira.
fn scrollbar(page: Rect, u: f32, total: f32, view: f32, scroll: f32) -> Option<(Rect, Rect)> {
    if total <= view + 1.0 || view <= 0.0 { return None; }
    let track = Rect::new(page.x + page.w - 14.0 * u, page.y + 8.0 * u, 8.0 * u, page.h - 16.0 * u);
    let th = (track.h * view / total).clamp(36.0 * u, track.h);
    let max = total - view;
    let ty = track.y + (track.h - th) * (scroll / max).clamp(0.0, 1.0);
    Some((track, Rect::new(track.x, ty, track.w, th)))
}

/// Transforma o que foi digitado em um endereço.
/// C23: palavras viram BUSCA (antes viravam `fer://palavras`, uma página interna que não existe: nada acontecia).
/// Endereço = tem `://`, ou é uma palavra só com ponto (`site.com.br`, `site.com/caminho`), ou `localhost`/IP com
/// porta. As páginas internas continuam pelo nome (`sobre`, `rede`, `inicio`).
pub(super) fn normalize(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() { return HOME.into(); }
    if t.contains("://") { return t.into(); }
    if matches!(t.to_ascii_lowercase().as_str(), "inicio" | "início" | "sobre" | "rede") { return format!("fer://{}", t.to_ascii_lowercase().replace('í', "i")); }
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let looks_like_host = !t.contains(' ') && !host.is_empty()
        && (host.contains('.') || host.starts_with("localhost"))
        && !host.starts_with('.') && !host.ends_with('.')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == ':');
    if looks_like_host { format!("https://{}", t) } else { netcore::search_url(t) }
}
fn host(u: &str) -> &str {
    let r = u.split("://").nth(1).unwrap_or(u);
    r.split('/').next().unwrap_or(r)
}

impl BrowserState {
    pub fn new() -> BrowserState {
        BrowserState { tabs: alloc::vec![BTab::new(START_URL)], net: NetInfo { state: 255, ip: [0; 4], mac: [0; 6], tls: false }, outbox: Vec::new(), inflight: Vec::new(), fetch_q: Vec::new(), fetch_map: Vec::new(), next_serial: 1, next_id: 1,
            cur: 0, editing: false, input: String::new(), fresh: false, menu: false, media: None, now: 0.0, epoch_ms: 0, storage: Vec::new(), alerts: Vec::new(), console_dirty: false, drag: None, was_fg: false, net_ready: false, remote: Default::default(), css_engine: false, final_urls: Vec::new() }
    }
    pub fn tab(&self) -> &BTab { &self.tabs[self.cur] }
    pub fn can_back(&self) -> bool { self.tab().hpos > 0 }
    pub fn can_fwd(&self) -> bool { self.tab().hpos + 1 < self.tab().hist.len() }
    pub fn go(&mut self, url: &str) {
        let t = &mut self.tabs[self.cur];
        t.hist.truncate(t.hpos + 1);
        if t.hist.last().map(|s| s.as_str()) != Some(url) { t.hist.push(url.into()); }
        t.hpos = t.hist.len() - 1;
        t.url = url.into();
        t.reset_load(np::MODE_PAGE);
        self.editing = false;
    }
    pub fn back(&mut self) { let t = &mut self.tabs[self.cur]; if t.hpos > 0 { t.hpos -= 1; t.url = t.hist[t.hpos].clone(); t.reset_load(np::MODE_PAGE); } self.editing = false; }
    pub fn fwd(&mut self) { let t = &mut self.tabs[self.cur]; if t.hpos + 1 < t.hist.len() { t.hpos += 1; t.url = t.hist[t.hpos].clone(); t.reset_load(np::MODE_PAGE); } self.editing = false; }

    /// Dispara o carregamento das abas que precisam dele (uma requisição por vez: o `net-svc` atende uma de cada vez).
    pub fn ensure_loaded(&mut self) {
        if self.remote.on { return; }
        for i in 0..self.tabs.len() {
            let Load::Fresh(mode) = self.tabs[i].load else { continue };
            let url = self.tabs[i].url.clone();
            if url.starts_with("fer://") { self.tabs[i].load = Load::Idle; continue; }
            let err = |code: i16| Load::Err { code, status: 0 };
            let parsed = netcore::Url::parse(&url);
            self.tabs[i].load = match parsed {
                Err(e) => err(e.code()),
                Ok(_) => match self.net.state {
                    0 => err(np::E_NO_NIC),
                    255 | 1 => continue, // ainda sem rede: espera (o desenho mostra "Conectando")
                    _ if !self.has_slot() => continue, // todas as vagas ocupadas: espera
                    _ => {
                        let id = self.send(mode, url, Vec::new());
                        Load::Wait(id)
                    }
                },
            };
        }
        // scripts primeiro (o resto da página depende deles), depois as folhas de estilo, fetch/XHR, e as imagens
        while self.has_slot() && self.next_script() {}
        while self.has_slot() && self.next_css() {}
        self.next_fetch();
        while self.has_slot() && self.next_image() {}
    }
    fn has_slot(&self) -> bool { self.inflight.len() < np::MAX_PARALLEL }
    /// Manda um pedido ao `net-svc` e o marca como em andamento.
    fn send(&mut self, mode: u8, url: String, body: Vec<u8>) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.outbox.push(NetRequest { id, mode, url, body });
        self.inflight.push((id, mode));
        id
    }
    fn is_inflight(&self, id: u32, mode: u8) -> bool { self.inflight.iter().any(|x| *x == (id, mode)) }
    /// Pede a próxima imagem pendente da aba atual (só com a rede pronta). `true` se pediu uma.
    fn next_image(&mut self) -> bool {
        if !self.has_slot() || self.net.state != 2 { return false; }
        let cur = self.cur;
        let t = &mut self.tabs[cur];
        let Load::Page { doc, .. } = &t.load else { return false };
        if t.js.as_ref().is_some_and(|j| j.loading()) { return false; }
        let shown = t.imgs.iter().filter(|i| !matches!(i, ImgState::Pending)).count() + t.extra.borrow().iter().filter(|e| !matches!(e.1, ImgState::Pending)).count();
        let Some(i) = t.imgs.iter().position(|i| matches!(i, ImgState::Pending)) else { return self.next_extra_image(shown) };
        let fail = |t: &mut BTab, i: usize| { t.imgs[i] = ImgState::Failed; t.img_ver = t.img_ver.wrapping_add(1); };
        let dest = netcore::Url::parse(&t.url).ok().and_then(|b| netcore::resolve(&b, &doc.images[i].src).ok());
        match dest {
            Some(u) if shown < MAX_IMG_SHOWN && (!u.tls || self.net.tls) => {
                let id = self.send(np::MODE_IMAGE, u.to_string(), Vec::new());
                let t = &mut self.tabs[cur];
                t.imgs[i] = ImgState::Wait(id);
                t.img_ver = t.img_ver.wrapping_add(1);
                true
            }
            _ => { fail(t, i); self.next_image() }
        }
    }
    /// C3.195: a próxima imagem que só o CSS pede (aba atual). `data:` em base64 é decodificada aqui mesmo.
    fn next_extra_image(&mut self, shown: usize) -> bool {
        let cur = self.cur;
        let tls = self.net.tls;
        let t = &mut self.tabs[cur];
        let Some(i) = t.extra.borrow().iter().position(|e| matches!(e.1, ImgState::Pending)) else { return false };
        let src = t.extra.borrow()[i].0.clone();
        if src.len() > 5 && src[..5].eq_ignore_ascii_case("data:") {
            let used = self.img_px_used();
            let t = &mut self.tabs[cur];
            let st = webview::data_url_bytes(&src).map(|b| netcore::image::decode(&b, IMG_BOX.0, IMG_BOX.1));
            t.extra.borrow_mut()[i].1 = match st {
                Some(Ok(img)) if used + (img.w * img.h) as u64 <= IMG_BUDGET_PX && img.px.len() == (img.w * img.h) as usize => ImgState::Ready(Canvas::from_px(img.w as usize, img.h as usize, img.px)),
                _ => ImgState::Failed,
            };
            t.img_ver = t.img_ver.wrapping_add(1);
            return true;
        }
        let dest = netcore::Url::parse(&t.url).ok().and_then(|b| netcore::resolve(&b, &src).ok());
        match dest {
            Some(u) if shown < MAX_IMG_SHOWN && (!u.tls || tls) => {
                let id = self.send(np::MODE_IMAGE, u.to_string(), Vec::new());
                let t = &mut self.tabs[cur];
                t.extra.borrow_mut()[i].1 = ImgState::Wait(id);
                t.img_ver = t.img_ver.wrapping_add(1);
                true
            }
            _ => { t.extra.borrow_mut()[i].1 = ImgState::Failed; t.img_ver = t.img_ver.wrapping_add(1); true }
        }
    }
    /// Pixels de imagem já decodificados em todas as abas (o teto `IMG_BUDGET_PX` vale para o total).
    fn img_px_used(&self) -> u64 {
        let px = |i: &ImgState| if let ImgState::Ready(c) = i { (c.w * c.h) as u64 } else { 0 };
        self.tabs.iter().map(|t| t.imgs.iter().map(px).sum::<u64>() + t.extra.borrow().iter().map(|e| px(&e.1)).sum::<u64>()).sum()
    }
    /// Resultado do `net-svc`. `body` = conteúdo da página (já lido do arquivo) quando houve um.
    pub fn on_done(&mut self, d: &np::Done, body: Option<&[u8]>) {
        self.inflight.retain(|x| x.0 != d.id);
        if self.js_script_done(d, body) { return; }
        if self.js_fetch_done(d, body) { return; }
        if self.css_done(d, body) { return; }
        // imagem de uma pagina?
        let used: u64 = self.img_px_used();
        // imagem que só o CSS pediu?
        let decode = |b: Option<&[u8]>, ok: bool| match b.filter(|_| ok).map(|b| netcore::image::decode(b, IMG_BOX.0, IMG_BOX.1)) {
            Some(Ok(img)) if used + (img.w * img.h) as u64 <= IMG_BUDGET_PX && img.px.len() == (img.w * img.h) as usize => ImgState::Ready(Canvas::from_px(img.w as usize, img.h as usize, img.px)),
            _ => ImgState::Failed,
        };
        if let Some(t) = self.tabs.iter_mut().find(|t| t.extra.borrow().iter().any(|e| matches!(e.1, ImgState::Wait(id) if id == d.id))) {
            let ok = d.error == 0 && (200..300).contains(&d.status);
            let st = decode(body, ok);
            if let Some(e) = t.extra.borrow_mut().iter_mut().find(|e| matches!(e.1, ImgState::Wait(id) if id == d.id)) { e.1 = st; }
            t.img_ver = t.img_ver.wrapping_add(1);
            return;
        }
        if let Some((t, k)) = self.tabs.iter_mut().find_map(|t| t.imgs.iter().position(|i| matches!(i, ImgState::Wait(id) if *id == d.id)).map(|k| (t, k))) {
            let ok = d.error == 0 && (200..300).contains(&d.status);
            t.imgs[k] = match body.filter(|_| ok).map(|b| netcore::image::decode(b, IMG_BOX.0, IMG_BOX.1)) {
                // C3.122: os pixels decodificados viram a imagem da página direto (antes: alocava outro canvas do mesmo
                // tamanho, pintava de preto e copiava — dois buffers vivos ao mesmo tempo no meio do carregamento)
                Some(Ok(img)) if used + (img.w * img.h) as u64 <= IMG_BUDGET_PX && img.px.len() == (img.w * img.h) as usize => {
                    ImgState::Ready(Canvas::from_px(img.w as usize, img.h as usize, img.px))
                }
                _ => ImgState::Failed,
            };
            t.img_ver = t.img_ver.wrapping_add(1);
            return;
        }
        let Some(ti) = self.tabs.iter().position(|t| matches!(t.load, Load::Wait(id) if id == d.id)) else { return };
        let now = self.now;
        // C23: houve redirecionamento: a aba passa a mostrar (e resolver links a partir de) o endereço final
        if let Some(k) = self.final_urls.iter().position(|x| x.0 == d.id) {
            let (_, u) = self.final_urls.swap_remove(k);
            let t = &mut self.tabs[ti];
            if let Some(h) = t.hist.get_mut(t.hpos) { *h = u.clone(); }
            t.url = u;
        }
        self.final_urls.clear();
        let t = &mut self.tabs[ti];
        t.scroll = 0.0;
        t.vel = 0.0;
        t.focus = None;
        t.notice = None;
        *t.wrap.borrow_mut() = None;
        t.load = if d.error != 0 && d.error != np::E_TRUNCATED { Load::Err { code: d.error, status: d.status } }
            else if !d.name.is_empty() { Load::Saved { name: d.name.clone(), size: d.size, trunc: d.error == np::E_TRUNCATED } }
            else if let Some(b) = body {
                let doc = if html::looks_like_html(b) { html::parse(b) } else { html::plain(b) };
                t.vals = doc.fields.iter().map(|f| f.value.clone()).collect();
                t.imgs = (0..doc.images.len()).map(|_| ImgState::Pending).collect();
                t.img_ver = t.img_ver.wrapping_add(1);
                if html::looks_like_html(b) {
                    t.src = Some(alloc::rc::Rc::new(b.to_vec()));
                    t.tree = None;
                    t.src_ver = t.src_ver.wrapping_add(1);
                    t.css = if self.css_engine { webview::scan_sheets(b, &t.url) } else { Vec::new() };
                    t.css_ver = t.css_ver.wrapping_add(1);
                }
                *t.web.borrow_mut() = None;
                Load::Page { doc, status: d.status, cut: d.error == np::E_TRUNCATED }
            } else { Load::Err { code: 0, status: d.status } };
        // C23: `<meta http-equiv=refresh>` (até 10 s; recarga periódica de página de notícias fica de fora)
        if let (Load::Page { .. }, Some(b)) = (&t.load, body) {
            if let Some((secs, to)) = netcore::html::meta_refresh(b).filter(|r| r.0 <= 10) {
                let dest = if to.is_empty() { Ok(t.url.clone()) } else { netcore::Url::parse(&t.url).and_then(|base| netcore::resolve(&base, &to)).map(|u| u.to_string()) };
                if let Ok(dest) = dest { if dest != t.url || secs > 0 { t.refresh = Some((now + secs as f32, dest)); } }
            }
        }
        // página com scripts: o motor de JavaScript assume (a versão sem scripts já aparece enquanto isso)
        if let (Load::Page { .. }, Some(b)) = (&t.load, body) {
            if html::looks_like_html(b) && js::wants_js(b) { self.js_start(ti, b); }
        }
    }
    /// Recarrega a aba `i` se ela não está mostrando nada da página (erro ou nunca carregou).
    fn reload_if_missing(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        if t.url.starts_with("http") && matches!(t.load, Load::Err { .. }) { t.reset_load(np::MODE_PAGE); }
    }
    /// Recarrega a aba `i` se ela falhou por falta de rede (sem placa, sem link, DNS, conexão, tempo, TLS indisponível).
    fn reload_if_net_error(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        if let Load::Err { code, .. } = t.load {
            if t.url.starts_with("http") && matches!(code, np::E_NO_NIC | np::E_NO_LINK | np::E_DNS | np::E_CONNECT | np::E_TIMEOUT | np::E_TLS_UNAVAILABLE) { t.reset_load(np::MODE_PAGE); }
        }
    }
    /// Pedido de download do endereço atual (menu).
    pub fn download_current(&mut self) {
        let t = &mut self.tabs[self.cur];
        if !t.url.starts_with("http") { return; }
        t.reset_load(np::MODE_DOWNLOAD);
    }
    pub fn new_tab(&mut self) { if self.tabs.len() < MAX_BTABS { self.tabs.push(BTab::new(HOME)); self.cur = self.tabs.len() - 1; self.editing = false; } }
    pub fn close_tab(&mut self, i: usize) {
        if self.tabs.len() <= 1 { self.tabs[0] = BTab::new(START_URL); self.cur = 0; return; }
        self.tabs.remove(i);
        if self.cur > i || self.cur >= self.tabs.len() { self.cur = self.cur.saturating_sub(1).min(self.tabs.len() - 1); }
        self.editing = false;
    }
    fn start_edit(&mut self) { self.editing = true; self.input = self.tab().url.clone(); self.fresh = true; }
    pub fn commit(&mut self) { let u = normalize(&self.input); self.go(&u); }
    fn type_char(&mut self, c: char) {
        if !self.editing { self.start_edit(); }
        if self.fresh { self.input.clear(); self.fresh = false; }
        if self.input.chars().count() < 200 && !c.is_control() { self.input.push(c); }
    }
    fn backspace(&mut self) { if self.fresh { self.input.clear(); self.fresh = false; } else { self.input.pop(); } }
}

// ───────────── layout ─────────────
const BG: Color = rgb(0x0b, 0x0b, 0x0e);
const SURFACE: Color = rgb(0x1b, 0x1b, 0x20);
const SURFACE2: Color = rgb(0x26, 0x26, 0x2c);
const FIELD: Color = rgb(0x10, 0x10, 0x14);
const LINE: Color = argb(40, 255, 255, 255);

pub(super) const MENU_ITEMS: [&str; 5] = ["Nova aba", "Página inicial", "Fechar as outras abas", "Fechar esta aba", "Baixar esta página"];

struct Lay {
    bar: Rect,
    nav: [Rect; 4], // voltar, avançar, recarregar, início
    pill: Rect,
    plus: Rect,
    dots: Vec<Rect>,
    menu_btn: Rect,
    menu: Vec<Rect>,
    menu_panel: Rect,
    page: Rect,
    search: Rect,
    tiles: Vec<(Rect, &'static str, &'static str, Color)>,
}

impl Lay {
    /// O toque caiu na barra (não na página)?
    fn page_contains_chrome(&self, x: f32, y: f32) -> bool { !self.page.contains(x, y) }
}

/// C3.184: layout do navegador deste shell (testes do processo separado).
#[cfg(test)]
pub(super) fn pill_for_test(s: &Shell) -> Rect { layout(s.u, win::body_rect(s.w as f32, s.h as f32, s.u), &s.browser).pill }
fn layout(u: f32, body: Rect, st: &BrowserState) -> Lay {
    let (th, bw, dot_w, plus_w) = (40.0 * u, 34.0 * u, 26.0 * u, 30.0 * u);
    let bar = Rect::new(body.x, body.y, body.w, th);
    let nav = [0, 1, 2, 3].map(|i| Rect::new(body.x + 8.0 * u + i as f32 * bw, body.y + 2.0 * u, bw, th - 4.0 * u)); // o centro fica a mais de 22u da borda: antes disso o gesto de borda (voltar) toma o toque
    let menu_btn = Rect::new(body.x + body.w - bw - 4.0 * u, body.y + 2.0 * u, bw, th - 4.0 * u);
    let n = st.tabs.len();
    let dots_x = menu_btn.x - 2.0 * u - n as f32 * dot_w;
    let dots = (0..n).map(|i| Rect::new(dots_x + i as f32 * dot_w, body.y, dot_w, th)).collect();
    let plus = Rect::new(dots_x - plus_w, body.y, plus_w, th);
    let ux = body.x + 8.0 * u + 4.0 * bw + 4.0 * u;
    let pill = Rect::new(ux, body.y + 6.0 * u, (plus.x - 2.0 * u - ux).max(40.0 * u), th - 12.0 * u);
    let page = Rect::new(body.x, body.y + th, body.w, body.h - th);
    let (mw, ih) = (260.0 * u, 42.0 * u);
    let menu_panel = Rect::new(body.x + body.w - mw - 8.0 * u, body.y + th + 4.0 * u, mw, MENU_ITEMS.len() as f32 * ih + 12.0 * u);
    let menu = if st.menu { (0..MENU_ITEMS.len()).map(|i| Rect::new(menu_panel.x + 6.0 * u, menu_panel.y + 6.0 * u + i as f32 * ih, mw - 12.0 * u, ih)).collect() } else { Vec::new() };
    let pw = (page.w - 48.0 * u).min(560.0 * u);
    let search = Rect::new(page.cx() - pw * 0.5, page.y + 82.0 * u, pw, 46.0 * u);
    let mut tiles = Vec::new();
    if st.tab().url == HOME {
        let items: [(&str, &str, Color); 3] = [("Google", START_URL, rgb(0x2f, 0x8c, 0xff)), ("Sobre o navegador", "fer://sobre", rgb(0x4c, 0xaf, 0x50)), ("Estado da rede", "fer://rede", rgb(0xde, 0x58, 0x33))];
        let cols = if page.w > 620.0 * u { 3 } else { 2 };
        let tw = ((page.w - 48.0 * u) / cols as f32).min(220.0 * u);
        let gx = page.cx() - tw * cols as f32 * 0.5;
        for (i, (name, url, col)) in items.into_iter().enumerate() {
            let (cx, cy) = ((i % cols) as f32, (i / cols) as f32);
            tiles.push((Rect::new(gx + cx * tw + 6.0 * u, page.y + 160.0 * u + cy * 78.0 * u, tw - 12.0 * u, 66.0 * u), name, url, col));
        }
    }
    Lay { bar, nav, pill, plus, dots, menu_btn, menu, menu_panel, page, search, tiles }
}

// ───────────── desenho ─────────────
fn icon_btn(cv: &mut Canvas, r: Rect, kind: u8, on: bool, u: f32) {
    let col = if on { TEXT } else { rgb(0x4a, 0x4a, 0x54) };
    let (cx, cy) = (r.cx(), r.cy());
    match kind {
        0 => { cv.polyline(&[(cx + 3.0 * u, cy - 8.0 * u), (cx - 5.0 * u, cy), (cx + 3.0 * u, cy + 8.0 * u)], 2.4 * u, col); cv.line(cx - 5.0 * u, cy, cx + 8.0 * u, cy, 2.4 * u, col); }
        1 => { cv.polyline(&[(cx - 3.0 * u, cy - 8.0 * u), (cx + 5.0 * u, cy), (cx - 3.0 * u, cy + 8.0 * u)], 2.4 * u, col); cv.line(cx - 8.0 * u, cy, cx + 5.0 * u, cy, 2.4 * u, col); }
        3 => {
            cv.polyline(&[(cx - 10.0 * u, cy + 1.0 * u), (cx, cy - 9.0 * u), (cx + 10.0 * u, cy + 1.0 * u)], 2.2 * u, col);
            cv.polyline(&[(cx - 7.0 * u, cy), (cx - 7.0 * u, cy + 9.0 * u), (cx + 7.0 * u, cy + 9.0 * u), (cx + 7.0 * u, cy)], 2.2 * u, col);
            cv.line(cx - 2.5 * u, cy + 9.0 * u, cx - 2.5 * u, cy + 3.0 * u, 2.0 * u, col);
            cv.line(cx + 2.5 * u, cy + 9.0 * u, cx + 2.5 * u, cy + 3.0 * u, 2.0 * u, col);
        }
        4 => { for k in [-8.0f32, 0.0, 8.0] { cv.circle(cx, cy + k * u, 2.4 * u, Paint::Solid(col), 1.0); } }
        _ => { cv.arc(cx, cy, 8.0 * u, -0.6, 4.6, 2.2 * u, col); cv.tri((cx + 9.0 * u, cy - 7.0 * u), (cx + 9.0 * u, cy + 1.0 * u), (cx + 2.0 * u, cy - 3.0 * u), col); }
    }
}

/// Barra de endereço (para testes de outros módulos).
#[cfg(test)]
pub(super) fn pill_rect(u: f32, body: Rect, st: &BrowserState) -> Rect { layout(u, body, st).pill }

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &BrowserState, mu: &super::music::MusicState, vs: &super::video::VideoState) {
    // C3.184: navegador em processo próprio: o corpo é o quadro dele
    if st.remote.on { super::webremote::draw(cv, fonts, u, body, &st.remote); return; }
    let l = layout(u, body, st);
    cv.rrect(body, 0.0, Paint::Solid(BG), 1.0);
    cv.rrect(l.bar, 0.0, Paint::Solid(SURFACE2), 1.0);
    let t = st.tab();
    let (can_back, can_fwd) = (st.can_back(), st.can_fwd());
    for (i, on) in [(0u8, can_back), (1, can_fwd), (2, t.url != HOME), (3, true)] { icon_btn(cv, l.nav[i as usize], i, on, u); }
    icon_btn(cv, l.menu_btn, 4, true, u);
    for (i, d) in l.dots.iter().enumerate() {
        if i == st.cur { cv.circle(d.cx(), d.cy(), 7.5 * u, Paint::Solid(ACCENT), 1.0); }
        else { cv.circle(d.cx(), d.cy(), 6.0 * u, Paint::Solid(rgb(0x5c, 0x5c, 0x68)), 1.0); }
    }
    if st.tabs.len() < MAX_BTABS {
        cv.line(l.plus.cx() - 6.0 * u, l.plus.cy(), l.plus.cx() + 6.0 * u, l.plus.cy(), 1.8 * u, TEXT);
        cv.line(l.plus.cx(), l.plus.cy() - 6.0 * u, l.plus.cx(), l.plus.cy() + 6.0 * u, 1.8 * u, TEXT);
    }
    cv.rrect(l.pill, l.pill.h * 0.5, Paint::Solid(FIELD), 1.0);
    if st.editing { cv.rrect_stroke(l.pill, l.pill.h * 0.5, 1.6 * u, ACCENT); }
    let hint = !st.editing && t.url == HOME;
    let shown = if st.editing { st.input.as_str() } else if hint { "Pesquisar ou digitar endereço" } else { t.url.as_str() };
    let txt = fit(fonts, Weight::Regular, 13.0 * u, shown, l.pill.w - 28.0 * u);
    cv.text(fonts, Weight::Regular, 13.0 * u, &txt, l.pill.x + 14.0 * u, l.pill.y + (l.pill.h - 16.0 * u) * 0.5, Align::Left, if hint { DIM } else { TEXT });
    if st.editing {
        let w = fonts.width(Weight::Regular, 13.0 * u, &txt);
        cv.line(l.pill.x + 15.0 * u + w, l.pill.cy() - 8.0 * u, l.pill.x + 15.0 * u + w, l.pill.cy() + 8.0 * u, 1.4 * u, TEXT);
    }
    // página
    let saved = cv.get_clip();
    cv.clip_intersect(l.page);
    let (cx, y) = (l.page.cx(), l.page.y);
    match t.url.as_str() {
        HOME => {
            cv.text(fonts, Weight::Light, 34.0 * u, "Fer", cx, y + 26.0 * u, Align::Center, TEXT);
            let s = l.search;
            cv.rrect(s, 23.0 * u, Paint::Solid(SURFACE2), 1.0);
            cv.ring(s.x + 26.0 * u, s.cy() - 1.0 * u, 7.0 * u, 2.0 * u, DIM);
            cv.line(s.x + 31.0 * u, s.cy() + 4.0 * u, s.x + 36.0 * u, s.cy() + 9.0 * u, 2.0 * u, DIM);
            cv.text(fonts, Weight::Regular, 16.0 * u, "Pesquisar ou digitar endereço", s.x + 50.0 * u, s.y + 13.0 * u, Align::Left, DIM);
            for (r, name, _, col) in &l.tiles {
                cv.rrect(*r, 16.0 * u, Paint::Solid(SURFACE), 1.0);
                cv.circle(r.x + 32.0 * u, r.cy(), 18.0 * u, Paint::VGrad(lerp_color(*col, WHITE, 0.2), *col), 1.0);
                let mut ch = String::new(); ch.push(name.chars().next().unwrap_or('?'));
                cv.text(fonts, Weight::Semi, 17.0 * u, &ch, r.x + 32.0 * u, r.cy() - 11.0 * u, Align::Center, WHITE);
                let nm = fit(fonts, Weight::Regular, 15.0 * u, name, r.w - 80.0 * u);
                cv.text(fonts, Weight::Regular, 15.0 * u, &nm, r.x + 62.0 * u, r.cy() - 10.0 * u, Align::Left, TEXT);
            }
            cv.text(fonts, Weight::Regular, 13.0 * u, "Páginas viram texto (sem CSS, JavaScript ou imagens ainda).", cx, l.page.y + l.page.h - 34.0 * u, Align::Center, rgb(0xff, 0xb0, 0x60));
        }
        "fer://sobre" => lines(cv, fonts, u, cx, y, "Sobre o navegador", &[
            "Interface igual à do Fer original: barra única, abas em bolinhas, menu.",
            "Motor próprio: HTML, CSS (caixas, flex, grid), JavaScript (jscore), imagens, áudio e vídeo baixado.",
            "Rede: HTTP/1.1 com gzip, cookies e TLS pelo serviço de rede (Ring 3). Busca pela barra: DuckDuckGo.",
            "Plano até o YouTube: docs/ROADMAP-NAVEGADOR.md.",
            "Não contém código do Chromium.",
        ]),
        "fer://rede" => {
            let n = &st.net;
            let status = match n.state {
                255 => String::from("Verificando a rede…"),
                0 => String::from("Nenhuma placa de rede: o Fer só tem driver para a Intel e1000 (a do QEMU)."),
                1 => format!("Placa encontrada (MAC {}); aguardando o DHCP…", mac(&n.mac)),
                _ => format!("Conectado: IP {}.{}.{}.{} · MAC {}", n.ip[0], n.ip[1], n.ip[2], n.ip[3], mac(&n.mac)),
            };
            lines(cv, fonts, u, cx, y, "Estado da rede", &[&status, if n.tls { "HTTPS disponível (TLS 1.2/1.3, certificados validados)." } else { "HTTPS indisponível: falta RDRAND ou relógio (no QEMU: -cpu max)." }, "Downloads vão para a pasta downloads (até 24 MiB; com o NextFS em disco, 4 MiB).", "Wi-Fi e Bluetooth: sem driver validado em hardware."]);
        }
        url => draw_web(cv, fonts, u, &l, st, url, mu, vs),
    }
    cv.set_clip_raw(saved);
    if st.menu {
        cv.rrect(Rect::new(body.x, l.page.y, body.w, l.page.h), 0.0, Paint::Solid(argb(90, 0, 0, 0)), 1.0);
        let m = l.menu_panel;
        cv.shadow(m, 14.0 * u, 16.0 * u, 6.0 * u, argb(210, 0, 0, 0));
        cv.rrect(m, 14.0 * u, Paint::Solid(SURFACE2), 1.0);
        cv.rrect_stroke(m, 14.0 * u, 1.0, argb(50, 255, 255, 255));
        for (i, r) in l.menu.iter().enumerate() {
            let off = !menu_enabled(st, i);
            cv.text(fonts, Weight::Regular, 15.0 * u, MENU_ITEMS[i], r.x + 14.0 * u, r.y + 14.0 * u, Align::Left, if off { rgb(0x58, 0x58, 0x62) } else { TEXT });
            if i + 1 < MENU_ITEMS.len() { cv.line(r.x + 10.0 * u, r.y + r.h, r.x + r.w - 10.0 * u, r.y + r.h, 1.0, LINE); }
        }
    }
}

fn menu_enabled(st: &BrowserState, i: usize) -> bool {
    match i { 0 => st.tabs.len() < MAX_BTABS, 2 => st.tabs.len() > 1, 4 => st.tab().url.starts_with("http"), _ => true }
}

fn mac(m: &[u8; 6]) -> String { format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5]) }

const TEXT_PAPER: u32 = 0xff20_2124;
const TEXT_ON_DARK: u32 = 0xffe8_e8ec;

fn col(c: u32) -> Color { argb((c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8, c as u8) }
fn dark(c: u32) -> bool { let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255); (r * 30 + g * 59 + b * 11) / 100 < 110 }

/// Quebra o documento em linhas que cabem em `width` (por palavra; palavra maior que a linha é cortada). De uma vez:
/// referência dos testes; a página usa `Wrap::step`, que faz exatamente o mesmo em fatias (C3.124).
#[cfg(test)]
fn wrap_doc(fonts: &mut Fonts, u: f32, width: f32, doc: &Doc, imgs: &[ImgState]) -> Vec<VLine> {
    let mut out: Vec<VLine> = Vec::new();
    for bi in 0..doc.blocks.len() { wrap_block(fonts, u, width, doc, bi, imgs, &mut out); }
    apply_flex_layout(&mut out, width, u);
    out
}

/// Quebra o bloco `bi` em linhas (acrescenta a `out`). Devolve o trabalho feito (palavras medidas), para as fatias.
fn wrap_block(fonts: &mut Fonts, u: f32, width: f32, doc: &Doc, bi: usize, imgs: &[ImgState], out: &mut Vec<VLine>) -> usize {
    struct Tok<'a> { w: &'a str, run: usize, space: bool, field: u16, img: u16 }
    let b = &doc.blocks[bi];
    let out_start = out.len();
    let bx = doc.boxes.get(bi).copied().unwrap_or_default();
    if b.kind == Kind::Rule { out.push(VLine { top: 8.0 * u, h: 6.0 * u, flow_top: 8.0 * u, flow_h: 6.0 * u, flex_group: 0, flex_item: 0, flex: None, dx: 0.0, dy: 0.0, bg: 0, border: [0;4], border_color: 0, box_x: 0.0, box_w: 0.0, border_mt: 0.0, border_mb: 0.0, indent_bar: None, rule: true, marker: None, pieces: Vec::new() }); return 1; }
    let is_item = b.kind == Kind::Item;
    let base_indent = if is_item { b.indent.max(1) as f32 * 22.0 * u } else { b.indent as f32 * 22.0 * u };
    let ml = bx.margin[3] as f32 * u; let mr = bx.margin[1] as f32 * u;
    let pl = bx.padding[3] as f32 * u; let pr = bx.padding[1] as f32 * u;
    let x_text = base_indent + ml + pl;
    let mut avail = (width - base_indent - ml - mr - pl - pr).max(24.0 * u);
    if let Some(w) = bx.width { avail = (w as f32 * u).min(avail).max(24.0 * u); }
    let bar = (b.kind == Kind::Quote).then(|| (x_text - 12.0 * u).max(0.0));
    let marker = is_item.then(|| (b.marker.clone(), x_text - 18.0 * u));
    let top0 = bx.margin[0] as f32 * u + bx.padding[0] as f32 * u + match b.kind { Kind::Heading(_) => 12.0 * u, Kind::Item => 3.0 * u, Kind::Pre => 0.0, Kind::Quote => 6.0 * u, _ => 7.0 * u };
    // palavras
    let mut toks: Vec<Tok> = Vec::new();
    let mut carry = false;
    for (ri, r) in b.runs.iter().enumerate() {
        if r.field != 0 { toks.push(Tok { w: "", run: ri, space: true, field: r.field, img: 0 }); carry = false; continue; }
        if r.image != 0 && !matches!(imgs.get(r.image as usize - 1), Some(ImgState::Failed) | None) { toks.push(Tok { w: "", run: ri, space: true, field: 0, img: r.image }); carry = false; continue; }
        if b.kind == Kind::Pre { toks.push(Tok { w: &r.text, run: ri, space: false, field: 0, img: 0 }); continue; }
        for (k, w) in r.text.split(' ').enumerate() {
            if w.is_empty() { carry = true; continue; }
            toks.push(Tok { w, run: ri, space: carry || k > 0, field: 0, img: 0 });
            carry = false;
        }
        if r.text.ends_with(' ') { carry = true; }
    }
    let ntok = toks.len();
    let mut cur: Vec<Piece> = Vec::new();
    let mut x = 0.0f32;
    let mut first = true;
    let finish = |cur: &mut Vec<Piece>, first: &mut bool, out: &mut Vec<VLine>| {
        let mut pieces = core::mem::take(cur);
        let end = pieces.last().map_or(0.0, |p| p.x + p.w);
        let off = match b.align { HAlign::Left => 0.0, HAlign::Center => ((avail - end) * 0.5).max(0.0), HAlign::Right => (avail - end).max(0.0) };
        let hmax = pieces.iter().fold(15.0 * u * 1.42, |m, p| m.max(p.px * 1.42).max(p.fh));
        for p in pieces.iter_mut() { p.x += x_text + off; }
        out.push(VLine { top: if *first { top0 } else { 0.0 }, h: hmax, flow_top: if *first { top0 } else { 0.0 }, flow_h: hmax, flex_group: bx.flex_group, flex_item: (bi + 1) as u16, flex: bx.flex, dx: if bx.position == html::Position::Relative { bx.offset[0] as f32 * u } else { 0.0 }, dy: if bx.position == html::Position::Relative { bx.offset[1] as f32 * u } else { 0.0 }, bg: b.bg, border: bx.border, border_color: bx.border_color, box_x: base_indent + ml, box_w: avail + pl + pr, border_mt: bx.margin[0] as f32 * u, border_mb: bx.margin[2] as f32 * u, indent_bar: bar, rule: false, marker: if *first { marker.clone() } else { None }, pieces });
        *first = false;
    };
    for t in toks {
        let r = &b.runs[t.run];
        let px = 15.0 * u * r.size as f32 / 100.0;
        let wt = if r.bold { Weight::Semi } else { Weight::Regular };
        let sp = if t.space && !cur.is_empty() { px * 0.3 } else { 0.0 };
        if t.field != 0 {
            let f = &doc.fields[t.field as usize - 1];
            let fw = match f.kind { html::FieldKind::Text => (f.size as f32 * 8.0 * u).min(avail), html::FieldKind::Submit | html::FieldKind::Button => fonts.width(Weight::Regular, px, &f.value) + 28.0 * u }.min(avail);
            if !cur.is_empty() && x + sp + fw > avail { finish(&mut cur, &mut first, out); x = 0.0; }
            let sp = if cur.is_empty() { 0.0 } else { sp };
            cur.push(Piece { text: String::new(), x: x + sp, w: fw, px, bold: false, color: r.color, underline: false, link: 0, field: t.field, img: 0, fh: 30.0 * u });
            x += sp + fw;
            continue;
        }
        if t.img != 0 {
            let ir = &doc.images[t.img as usize - 1];
            let (dw, dh) = match imgs.get(t.img as usize - 1) {
                Some(ImgState::Ready(c)) => {
                    let nat = if ir.w > 0 { ir.w as f32 } else { c.w as f32 };
                    let mut dw = (nat * u).min(avail);
                    let mut dh = dw * c.h as f32 / c.w as f32;
                    if dh > 700.0 * u { dh = 700.0 * u; dw = dh * c.w as f32 / c.h as f32; }
                    (dw.max(1.0), dh.max(1.0))
                }
                _ => ((if ir.w > 0 { ir.w as f32 * u } else { 160.0 * u }).min(avail), (if ir.h > 0 { ir.h as f32 * u } else { 100.0 * u }).clamp(30.0 * u, 400.0 * u)),
            };
            if !cur.is_empty() && x + sp + dw > avail { finish(&mut cur, &mut first, out); x = 0.0; }
            let sp = if cur.is_empty() { 0.0 } else { sp };
            cur.push(Piece { text: String::new(), x: x + sp, w: dw, px, bold: false, color: r.color, underline: false, link: r.link, field: 0, img: t.img, fh: dh });
            x += sp + dw;
            continue;
        }
        let mut word: String = t.w.into();
        loop {
            let w = fonts.width(wt, px, &word);
            if x + sp * (!cur.is_empty()) as u8 as f32 + w <= avail || (cur.is_empty() && word.chars().count() <= 1) {
                let sp = if cur.is_empty() { 0.0 } else { sp };
                cur.push(Piece { text: word, x: x + sp, w, px, bold: r.bold, color: r.color, underline: r.underline, link: r.link, field: 0, img: 0, fh: 0.0 });
                x += sp + w;
                break;
            }
            if !cur.is_empty() { finish(&mut cur, &mut first, out); x = 0.0; continue; }
            // palavra sozinha maior que a linha: corta
            let mut cut = String::new();
            for c in word.chars() { let mut t2 = cut.clone(); t2.push(c); if fonts.width(wt, px, &t2) > avail && !cut.is_empty() { break; } cut = t2; }
            let rest: String = word.chars().skip(cut.chars().count()).collect();
            let cw = fonts.width(wt, px, &cut);
            cur.push(Piece { text: cut, x: 0.0, w: cw, px, bold: r.bold, color: r.color, underline: r.underline, link: r.link, field: 0, img: 0, fh: 0.0 });
            finish(&mut cur, &mut first, out); x = 0.0;
            word = rest;
            if word.is_empty() { break; }
        }
    }
    if !cur.is_empty() { finish(&mut cur, &mut first, out); }
    if out.len() > out_start {
        if let Some(last) = out.last_mut() {
            last.h += (bx.padding[2] as f32 + bx.margin[2] as f32) * u;
            if let Some(min_h) = bx.height { last.h = last.h.max(min_h as f32 * u); }
        }
    }
    ntok.max(1)
}

/// Reorganiza blocos filhos de um mesmo contêiner flex. O fluxo vertical é colapsado por linha flex,
/// preservando a altura visual de cada linha e as áreas de interação.
fn apply_flex_layout(lines: &mut [VLine], width: f32, u: f32) {
    let mut i = 0;
    while i < lines.len() {
        let group = lines[i].flex_group;
        if group == 0 { i += 1; continue; }
        let start = i;
        while i < lines.len() && lines[i].flex_group == group { i += 1; }
        let end = i;
        let style = lines[start].flex.unwrap_or_default();
        // Divide as linhas do contêiner em itens (um bloco emitido pelo parser = um item nesta versão).
        let mut items: Vec<(usize, usize, f32, f32)> = Vec::new();
        let mut j = start;
        while j < end {
            let item = lines[j].flex_item;
            let a = j;
            while j < end && lines[j].flex_item == item { j += 1; }
            let mut w = 32.0 * u;
            let mut h = 0.0;
            for l in &lines[a..j] {
                let right = l.pieces.iter().map(|p| p.x + p.w).fold(0.0f32, f32::max);
                w = w.max(right + 8.0 * u).min(width);
                h += l.flow_top + l.flow_h;
            }
            items.push((a, j, w, h.max(1.0 * u)));
        }
        if items.is_empty() { continue; }
        let column = matches!(style.direction, html::FlexDirection::Column | html::FlexDirection::ColumnReverse);
        if column {
            // Em coluna, cada item ocupa a próxima faixa vertical; justify-content vertical
            // depende da altura do contêiner e será refinado quando o Box Model fornecer essa altura.
            for (a,b,_w,h) in items {
                let mut local = 0.0;
                for k in a..b {
                    lines[k].dx += match style.align { html::FlexAlign::Center => (width - lines[k].box_w).max(0.0)*0.5, html::FlexAlign::End => (width-lines[k].box_w).max(0.0), _ => 0.0 };
                    lines[k].dy += local;
                    local += lines[k].top + lines[k].h;
                    lines[k].flow_top = 0.0; lines[k].flow_h = 0.0;
                }
                if b > a { lines[b-1].flow_h = h + if b < end { style.gap as f32 * u } else { 0.0 }; }
            }
        } else {
            if matches!(style.direction, html::FlexDirection::RowReverse) { items.reverse(); }
            let mut rows: Vec<Vec<(usize,usize,f32,f32)>> = Vec::new();
            let mut row: Vec<(usize,usize,f32,f32)> = Vec::new();
            let mut used = 0.0;
            for item in items {
                let needed = item.2 + if row.is_empty() { 0.0 } else { style.gap as f32 * u };
                if style.wrap && !row.is_empty() && used + needed > width { rows.push(core::mem::take(&mut row)); used = 0.0; }
                used += item.2 + if row.is_empty() { 0.0 } else { style.gap as f32 * u };
                row.push(item);
            }
            if !row.is_empty() { rows.push(row); }
            let mut row_y = 0.0;
            let row_count = rows.len();
            for (row_index, row) in rows.into_iter().enumerate() {
                let row_width: f32 = row.iter().map(|x| x.2).sum();
                let gaps = row.len().saturating_sub(1);
                let free = (width - row_width - style.gap as f32 * u * gaps as f32).max(0.0);
                let (mut x, extra_gap) = match style.justify {
                    html::FlexJustify::Center => (free*0.5, 0.0), html::FlexJustify::End => (free, 0.0),
                    html::FlexJustify::SpaceBetween if gaps>0 => (0.0, free/gaps as f32),
                    html::FlexJustify::SpaceAround if !row.is_empty() => (free/(row.len() as f32*2.0), free/row.len() as f32),
                    html::FlexJustify::SpaceEvenly => (free/(row.len() as f32+1.0), free/(row.len() as f32+1.0)),
                    _ => (0.0, 0.0),
                };
                let row_h = row.iter().map(|x| x.3).fold(0.0f32, f32::max);
                let item_count = row.len();
                for (item_index, (a,b,item_w,item_h)) in row.into_iter().enumerate() {
                    let valign = match style.align { html::FlexAlign::Center => (row_h-item_h)*0.5, html::FlexAlign::End => row_h-item_h, _ => 0.0 };
                    let mut local = 0.0;
                    for k in a..b {
                        lines[k].box_w = item_w;
                        lines[k].dx += x;
                        lines[k].dy += row_y + valign + local;
                        local += lines[k].top + lines[k].h;
                        lines[k].flow_top = 0.0; lines[k].flow_h = 0.0;
                    }
                    if b > a && item_index + 1 == item_count { lines[b-1].flow_h = row_h + if row_index + 1 < row_count { style.gap as f32 * u } else { 0.0 }; }
                    x += item_w + style.gap as f32 * u + extra_gap;
                }
                // Espaço antes da primeira linha da próxima linha flex.
                row_y += row_h + style.gap as f32 * u;
            }
        }
        // A margem superior do primeiro item continua reservada no fluxo do documento.
        if end > start { lines[start].flow_top = lines[start].top; }
    }
}

/// Texto que cabe em `w`; com `tail`, mostra o FINAL (onde está o cursor).
fn fit_tail(fonts: &mut Fonts, px: f32, s: &str, w: f32, tail: bool) -> String {
    if fonts.width(Weight::Regular, px, s) <= w { return s.into(); }
    if !tail { return fit(fonts, Weight::Regular, px, s, w); }
    let cs: Vec<char> = s.chars().collect();
    let mut start = 0;
    while start + 1 < cs.len() && fonts.width(Weight::Regular, px, &cs[start..].iter().collect::<String>()) > w { start += 1; }
    cs[start..].iter().collect()
}

#[allow(clippy::too_many_arguments)]
fn draw_web(cv: &mut Canvas, fonts: &mut Fonts, u: f32, l: &Lay, st: &BrowserState, url: &str, mu: &super::music::MusicState, vs: &super::video::VideoState) {
    let (cx, y) = (l.page.cx(), l.page.y);
    let t = st.tab();
    t.hits.borrow_mut().clear();
    t.fhits.borrow_mut().clear();
    let h = fit(fonts, Weight::Regular, 16.0 * u, host(url), l.page.w - 120.0 * u);
    match &t.load {
        Load::Fresh(_) | Load::Wait(_) => {
            let waiting_net = matches!(t.load, Load::Fresh(_)) && matches!(st.net.state, 255 | 1);
            let msg = if waiting_net { "Conectando à rede…" } else { "Carregando…" };
            lines(cv, fonts, u, cx, y, msg, &[&h]);
        }
        Load::Idle => lines(cv, fonts, u, cx, y, "Página interna", &[]),
        Load::Err { code, status } => {
            let why = if *code != 0 { String::from(np::error_text(*code)) } else { format!("O servidor respondeu com o código {}", status) };
            let msg = format!("{} não pôde ser carregado.", h);
            let hint = match *code {
                np::E_TLS_UNAVAILABLE | np::E_NO_NIC => "Veja fer://rede.",
                _ => "",
            };
            lines(cv, fonts, u, cx, y, "Não foi possível acessar este site", &[&msg, &why, hint]);
        }
        Load::Saved { name, trunc, .. } if super::video::is_video_name(name) => draw_video(cv, fonts, u, l.page, name, *trunc, vs),
        Load::Saved { name, size, trunc } if playable_audio(name) => draw_player(cv, fonts, u, l.page, name, *size, *trunc, &h, mu),
        Load::Saved { name, size, trunc } => {
            let kib = (*size as u64).div_ceil(1024);
            let l2 = format!("Salvo em downloads/{} ({} KiB)", name, kib);
            let l3 = if *trunc { "Atenção: o arquivo não coube inteiro e foi salvo CORTADO (limite de 24 MiB ou do disco)." } else { "Abra o app Arquivos para vê-lo." };
            let l4 = if is_media_name(name) { "Este vídeo (Ogg Theora) não toca no Fer: os formatos são MP4 (H.264, AV1) e WebM (VP8, VP9, AV1)." } else { "" };
            lines(cv, fonts, u, cx, y, "Download concluído", &[&h, &l2, l3, l4]);
        }
        Load::Page { doc, status, cut } if st.css_engine && webview::usable(t) && webview::draw(cv, fonts, u, l, st, t, doc, *status, *cut) => {}
        Load::Page { doc, status, cut } => {
            let paper = if doc.bg != 0 { doc.bg } else { 0xffff_ffff };
            let ink = if dark(paper) { TEXT_ON_DARK } else { TEXT_PAPER };
            cv.rrect(l.page, 0.0, Paint::Solid(col(paper)), 1.0);
            let width = (l.page.w - 64.0 * u).min(820.0 * u).max(120.0 * u);
            let key = (width as u32, u.to_bits(), t.img_ver);
            let mut cache = t.wrap.borrow_mut();
            // C3.123: refazer o layout (texto + Flexbox) da página inteira custa caro. Se SÓ chegaram imagens (mesma largura
            // e escala) e o último layout tem menos de RELAYOUT_MIN_S, segura o atual: as imagens que chegam juntas entram
            // num único layout, em vez de um layout por imagem travando o toque durante o carregamento.
            let stale = cache.as_ref().map(|c| c.key) != Some(key);
            let only_imgs = cache.as_ref().is_some_and(|c| (c.key.0, c.key.1) == (key.0, key.1));
            let mut pend = t.pending.borrow_mut();
            if stale && (!only_imgs || st.now - t.wrap_at.get() >= RELAYOUT_MIN_S) && pend.as_ref().map(|p| p.key) != Some(key) {
                *pend = Some(Wrap::start(key));
            }
            // C3.124: o layout anda em fatias. Sem nada na tela ainda, o layout novo É o da tela e aparece de cima para
            // baixo conforme cresce; com um layout completo na tela, o novo é feito por trás e troca quando termina.
            if cache.is_none() { *cache = pend.take(); }
            let finished = match pend.as_mut() {
                Some(p) => p.step(fonts, u, width, doc, &t.imgs, LAYOUT_SLICE_WORK).then(|| { *cache = pend.take(); }).is_some(),
                None => cache.as_mut().filter(|c| !c.complete).is_some_and(|c| c.step(fonts, u, width, doc, &t.imgs, LAYOUT_SLICE_WORK)),
            };
            if finished { t.wrap_at.set(st.now); t.relayouts.set(t.relayouts.get().wrapping_add(1)); }
            drop(pend);
            let wr = cache.as_ref().unwrap();
            let wl = &wr.lines;
            let x0 = cx - width * 0.5;
            let mut yy = l.page.y + 10.0 * u;
            if *status >= 400 || *cut || doc.cut {
                let note = if *status >= 400 { format!("HTTP {}", status) } else { String::from("Página cortada: não coube inteira no espaço livre do disco") };
                cv.text(fonts, Weight::Regular, 12.0 * u, &note, x0, yy, Align::Left, rgb(0xc0, 0x60, 0x10));
                yy += 20.0 * u;
            }
            if let Some(n) = t.notice { cv.text(fonts, Weight::Regular, 12.0 * u, n, x0, yy, Align::Left, rgb(0xc0, 0x60, 0x10)); yy += 20.0 * u; }
            let bottom = l.page.y + l.page.h - 8.0 * u;
            // rolagem em px: começa na primeira linha que ainda aparece; o que sobra em cima/embaixo é cortado pelo clip
            let view = (bottom - yy).max(1.0);
            let total = wr.total + 16.0 * u;
            t.metrics.set((total, view));
            let scroll = t.scroll.clamp(0.0, (total - view).max(0.0));
            let area = Rect::new(l.page.x, yy, l.page.w, bottom - yy + 8.0 * u);
            let clip0 = cv.get_clip();
            cv.clip_intersect(area);
            let first = wr.ys.partition_point(|&y0| y0 <= scroll).saturating_sub(1);
            let top0 = yy;
            yy = top0 + wr.ys.get(first).copied().unwrap_or(0.0) - scroll;
            let mut hits = t.hits.borrow_mut();
            let mut fhits = t.fhits.borrow_mut();
            // só guarda área de toque do que está visível
            let vis = |r: Rect| -> Option<Rect> { let y1 = r.y.max(area.y); let y2 = (r.y + r.h).min(area.y + area.h); if y2 > y1 { Some(Rect::new(r.x, y1, r.w, y2 - y1)) } else { None } };
            for line in wl.iter().skip(first) {
                if yy > bottom + 8.0 * u { break; }
                let paint_x = x0 + line.dx;
                if line.bg != 0 { cv.rrect(Rect::new(paint_x + line.box_x, yy + line.dy + line.border_mt, line.box_w, (line.top + line.h - line.border_mt - line.border_mb).max(1.0 * u)), 0.0, Paint::Solid(col(line.bg)), 1.0); }
                if line.border.iter().any(|v| *v > 0) {
                    let rc = Rect::new(paint_x + line.box_x, yy + line.dy + line.border_mt, line.box_w, (line.top + line.h - line.border_mt - line.border_mb).max(1.0 * u));
                    let bw = *line.border.iter().max().unwrap_or(&0) as f32 * u;
                    if bw > 0.0 { cv.rrect_stroke(rc, 0.0, bw, col(if line.border_color != 0 { line.border_color } else { 0xff808080 })); }
                }
                yy += line.flow_top;
                let paint_y = yy + line.dy;
                if line.rule { cv.line(paint_x, paint_y + line.h * 0.5, paint_x + width, paint_y + line.h * 0.5, 1.2 * u, argb(90, 128, 128, 128)); yy += line.flow_h; continue; }
                if let Some(bx) = line.indent_bar { cv.rrect(Rect::new(paint_x + bx, paint_y, 3.0 * u, line.h), 1.5 * u, Paint::Solid(argb(120, 128, 128, 128)), 1.0); }
                if let Some((m, mx)) = &line.marker { cv.text(fonts, Weight::Regular, 15.0 * u, m, paint_x + mx, paint_y, Align::Left, col(if dark(paper) { TEXT_ON_DARK } else { 0xff60_6068 })); }
                for p in &line.pieces {
                    if p.img != 0 {
                        let rc = Rect::new(paint_x + p.x, paint_y + (line.h - p.fh) * 0.5, p.w, p.fh);
                        match t.imgs.get(p.img as usize - 1) {
                            Some(ImgState::Ready(c)) => cv.blit_scaled(c, rc, 0.0, 1.0),
                            _ => cv.rrect(rc, 4.0 * u, Paint::Solid(rgb(0x80, 0x80, 0x88)), 0.16),
                        }
                        if p.link != 0 { if let Some(v) = vis(rc) { hits.push((v, p.link)); } }
                        continue;
                    }
                    if p.field != 0 {
                        let fi = p.field as usize - 1;
                        let f = &doc.fields[fi];
                        let rc = Rect::new(paint_x + p.x, paint_y + (line.h - p.fh) * 0.5, p.w, p.fh);
                        let edge = if dark(paper) { 0xff70_7078 } else { 0xff90_949c };
                        match f.kind {
                            html::FieldKind::Text => {
                                let focused = t.focus == Some(fi);
                                cv.rrect(rc, 6.0 * u, Paint::Solid(if dark(paper) { rgb(0x2a, 0x2a, 0x30) } else { rgb(0xff, 0xff, 0xff) }), 1.0);
                                cv.rrect_stroke(rc, 6.0 * u, if focused { 2.0 * u } else { 1.2 * u }, if focused { ACCENT } else { col(edge) });
                                let v = t.vals.get(fi).map(String::as_str).unwrap_or("");
                                let (txt, c) = if v.is_empty() { (f.placeholder.as_str(), col(0xff90_949c)) } else { (v, col(ink)) };
                                let shown_txt = fit_tail(fonts, 15.0 * u, txt, rc.w - 18.0 * u, focused && !v.is_empty());
                                cv.text(fonts, Weight::Regular, 15.0 * u, &shown_txt, rc.x + 9.0 * u, rc.y + (rc.h - 21.0 * u) * 0.5, Align::Left, c);
                                if focused {
                                    let cw = if v.is_empty() { 0.0 } else { fonts.width(Weight::Regular, 15.0 * u, &shown_txt) };
                                    cv.line(rc.x + 10.0 * u + cw, rc.y + 6.0 * u, rc.x + 10.0 * u + cw, rc.y + rc.h - 6.0 * u, 1.4 * u, col(ink));
                                }
                            }
                            html::FieldKind::Submit | html::FieldKind::Button => {
                                cv.rrect(rc, 6.0 * u, Paint::Solid(if dark(paper) { rgb(0x3a, 0x3a, 0x44) } else { rgb(0xf1, 0xf3, 0xf4) }), 1.0);
                                cv.rrect_stroke(rc, 6.0 * u, 1.0 * u, col(edge));
                                let lbl = fit(fonts, Weight::Regular, 15.0 * u, &f.value, rc.w - 12.0 * u);
                                cv.text(fonts, Weight::Regular, 15.0 * u, &lbl, rc.cx(), rc.y + (rc.h - 21.0 * u) * 0.5, Align::Center, col(ink));
                            }
                        }
                        if let Some(v) = vis(rc) { fhits.push((v, fi)); }
                        continue;
                    }
                    let c = if p.color != 0 { col(p.color) } else { col(ink) };
                    let py = paint_y + (line.h - p.px * 1.42) * 0.5 + (line.h / 1.42 - p.px).max(0.0) * 0.0;
                    cv.text(fonts, if p.bold { Weight::Semi } else { Weight::Regular }, p.px, &p.text, paint_x + p.x, py, Align::Left, c);
                    if p.underline { cv.line(paint_x + p.x, py + p.px * 1.22, paint_x + p.x + p.w, py + p.px * 1.22, 1.0 * u, c); }
                    if p.link != 0 { if let Some(v) = vis(Rect::new(paint_x + p.x, paint_y, p.w, line.h)) { hits.push((v, p.link)); } }
                }
                yy += line.flow_h;
            }
            cv.set_clip_raw(clip0);
            // barra de rolagem lateral: fininha e discreta; mais larga e forte enquanto é arrastada ou a página rola
            if let Some((track, thumb)) = scrollbar(l.page, u, total, view, scroll) {
                let active = matches!(st.drag, Some(BDrag::Bar { .. })) || t.vel.abs() > 1.0 || matches!(st.drag, Some(BDrag::Page { moved: true, .. }));
                let (wd, a) = if matches!(st.drag, Some(BDrag::Bar { .. })) { (8.0 * u, 200) } else if active { (5.0 * u, 150) } else { (4.0 * u, 90) };
                let base = if dark(paper) { (255, 255, 255) } else { (0, 0, 0) };
                cv.rrect(Rect::new(track.x + track.w - wd, track.y, wd, track.h), wd * 0.5, Paint::Solid(argb(if active { 30 } else { 14 }, base.0, base.1, base.2)), 1.0);
                cv.rrect(Rect::new(thumb.x + thumb.w - wd, thumb.y, wd, thumb.h), wd * 0.5, Paint::Solid(argb(a, base.0, base.1, base.2)), 1.0);
            }
        }
    }
}

// ───────────── player de áudio (arquivo de áudio aberto no navegador, ou `<audio>` tocado) ─────────────
/// Áudio que o Fer toca (o conteúdo decide o decodificador; a extensão só escolhe a tela de player).
pub(super) fn playable_audio(name: &str) -> bool { super::music::is_audio_name(name) }
/// Mídia que ainda não toca (só baixa): vídeo que não é H.264 em MP4 (WebM/VP8/VP9/AV1 vêm depois).
fn is_media_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".ogv")
}
fn format_name(name: &str) -> &'static str {
    let l = name.to_ascii_lowercase();
    if l.ends_with(".m4a") || l.ends_with(".aac") { "AAC" } else if l.ends_with(".opus") { "Opus" } else if l.ends_with(".ogg") || l.ends_with(".oga") { "Ogg" } else if l.ends_with(".flac") { "FLAC" } else if l.ends_with(".wav") { "WAV" } else { "MP3" }
}
/// Caminho do arquivo de uma aba "salva": nome em /downloads, ou caminho completo (arquivo aberto pelo Arquivos).
pub(super) fn downloads_path(name: &str) -> String { if name.starts_with('/') { name.into() } else { format!("/downloads/{name}") } }

pub(super) struct VideoLay { pub area: Rect, pub play: Rect, pub bar: Rect }
/// Player de vídeo: a imagem ocupa a página, com a barra de controles embaixo.
pub(super) fn video_lay(page: Rect, u: f32) -> VideoLay {
    let ch = 64.0 * u;
    let area = Rect::new(page.x + 8.0 * u, page.y + 8.0 * u, page.w - 16.0 * u, page.h - ch - 16.0 * u);
    let cy = page.y + page.h - ch * 0.5 - 4.0 * u;
    let play = Rect::new(page.x + 16.0 * u, cy - 22.0 * u, 44.0 * u, 44.0 * u);
    let bar = Rect::new(play.x + play.w + 18.0 * u, cy - 14.0 * u, page.w - play.w - 170.0 * u, 28.0 * u);
    VideoLay { area, play, bar }
}

fn draw_video(cv: &mut Canvas, fonts: &mut Fonts, u: f32, page: Rect, name: &str, trunc: bool, vs: &super::video::VideoState) {
    let vl = video_lay(page, u);
    cv.rrect(page, 0.0, Paint::Solid(rgb(0x05, 0x05, 0x07)), 1.0);
    let path = downloads_path(name);
    let mine = vs.path.as_deref() == Some(path.as_str());
    match mine && vs.draw_frame(cv, vl.area) {
        true => {}
        false => {
            let audio_only = mine && vs.info.is_some_and(|i| i.width == 0);
            let msg = if mine && !vs.status.is_empty() { vs.status.as_str() } else if audio_only { "Este arquivo só tem som: tocando o áudio." } else { "Abrindo o vídeo…" };
            let m = fit(fonts, Weight::Regular, 16.0 * u, msg, vl.area.w - 40.0 * u);
            cv.text(fonts, Weight::Regular, 16.0 * u, &m, vl.area.cx(), vl.area.cy() - 10.0 * u, Align::Center, DIM);
        }
    }
    let info = vs.info.filter(|_| mine);
    let playing = mine && vs.playing;
    // controles
    let (pc, pr) = ((vl.play.cx(), vl.play.cy()), vl.play.w * 0.5);
    cv.circle(pc.0, pc.1, pr, Paint::Solid(ACCENT), 1.0);
    if playing {
        for dx in [-6.0f32, 6.0] { cv.rrect(Rect::new(pc.0 + dx * u - 3.5 * u, pc.1 - 10.0 * u, 7.0 * u, 20.0 * u), 2.0 * u, Paint::Solid(WHITE), 1.0); }
    } else {
        cv.tri((pc.0 - 6.0 * u, pc.1 - 11.0 * u), (pc.0 - 6.0 * u, pc.1 + 11.0 * u), (pc.0 + 12.0 * u, pc.1), WHITE);
    }
    let secs = info.map_or(0.0, |i| i.secs);
    let pos = if mine { vs.shown.max(0.0).min(secs) } else { 0.0 };
    let frac = if secs > 0.0 { (pos / secs).clamp(0.0, 1.0) } else { 0.0 };
    let b = vl.bar;
    // C22.9: só a faixa da barra e do tempo muda com o segundo (redesenho parcial, fora do plano do vídeo)
    if mine { vs.pos_rect.set(Some(Rect::new(b.x - 10.0 * u, b.cy() - 13.0 * u, page.x + page.w - (b.x - 10.0 * u), 26.0 * u))); }
    cv.rrect(Rect::new(b.x, b.cy() - 2.5 * u, b.w, 5.0 * u), 2.5 * u, Paint::Solid(rgb(0x44, 0x48, 0x56)), 1.0);
    cv.rrect(Rect::new(b.x, b.cy() - 2.5 * u, b.w * frac, 5.0 * u), 2.5 * u, Paint::Solid(ACCENT), 1.0);
    cv.circle(b.x + b.w * frac, b.cy(), 8.0 * u, Paint::Solid(WHITE), 1.0);
    let t = format!("{} / {}", super::music::fmt_time(pos), if secs > 0.0 { super::music::fmt_time(secs) } else { String::from("--:--") });
    cv.text(fonts, Weight::Regular, 13.0 * u, &t, b.x + b.w + 14.0 * u, b.cy() - 9.0 * u, Align::Left, TEXT);
    let file = name.rsplit('/').next().unwrap_or(name);
    let mut top = String::from(file);
    if let Some(i) = info {
        top = if i.width == 0 { format!("{top} · só áudio · {}", i.codec) } else { format!("{top} · {}×{} · {}{}", i.width, i.height, i.codec, if i.has_audio { "" } else { " · sem som" }) };
    }
    if trunc { top.push_str(" · arquivo cortado (só o começo)"); }
    let top = fit(fonts, Weight::Regular, 12.0 * u, &top, b.w);
    cv.text(fonts, Weight::Regular, 12.0 * u, &top, b.x, b.y - 12.0 * u, Align::Left, DIM);
}

pub(super) struct PlayerLay { pub card: Rect, pub play: Rect, pub bar: Rect }
pub(super) fn player_lay(page: Rect, u: f32) -> PlayerLay {
    let w = (page.w - 48.0 * u).min(600.0 * u);
    let card = Rect::new(page.cx() - w * 0.5, page.y + 36.0 * u, w, 300.0 * u);
    let play = Rect::new(card.cx() - 38.0 * u, card.y + 108.0 * u, 76.0 * u, 76.0 * u);
    let bar = Rect::new(card.x + 36.0 * u, card.y + 214.0 * u, w - 72.0 * u, 44.0 * u);
    PlayerLay { card, play, bar }
}

#[allow(clippy::too_many_arguments)]
fn draw_player(cv: &mut Canvas, fonts: &mut Fonts, u: f32, page: Rect, name: &str, size: u32, trunc: bool, host: &str, mu: &super::music::MusicState) {
    let pl = player_lay(page, u);
    let path = downloads_path(name);
    let cur = mu.current().filter(|t| t.path == path);
    let external = mu.external.as_ref().filter(|m| m.owner == ExternalMediaOwner::Browser && m.path == path);
    let playing = external.map_or(cur.is_some() && mu.playing, |m| m.playing);
    cv.shadow(pl.card, 18.0 * u, 24.0 * u, 8.0 * u, argb(120, 0, 0, 0));
    cv.rrect(pl.card, 18.0 * u, Paint::Solid(SURFACE), 1.0);
    cv.rrect_stroke(pl.card, 18.0 * u, 1.0 * u, LINE);
    let tw = pl.card.w - 48.0 * u;
    let title = external.map(|m| m.title.clone()).or_else(|| cur.map(|t| t.title.clone())).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| name.into());
    let title = fit(fonts, Weight::Semi, 22.0 * u, &title, tw);
    cv.text(fonts, Weight::Semi, 22.0 * u, &title, pl.card.cx(), pl.card.y + 26.0 * u, Align::Center, TEXT);
    let mut sub = String::from(format_name(name));
    let artist = external.map(|m| m.artist.as_str()).or_else(|| cur.map(|t| t.artist.as_str()));
    if let Some(a) = artist { if !a.trim().is_empty() && a != "Desconhecido" { sub = format!("{} · {}", a.trim(), sub); } }
    sub = format!("{sub} · {host}");
    let sub = fit(fonts, Weight::Regular, 14.0 * u, &sub, tw);
    cv.text(fonts, Weight::Regular, 14.0 * u, &sub, pl.card.cx(), pl.card.y + 62.0 * u, Align::Center, DIM);
    // botão tocar/pausar
    let (pc, pr) = ((pl.play.cx(), pl.play.cy()), pl.play.w * 0.5);
    cv.circle(pc.0, pc.1, pr, Paint::Solid(ACCENT), 1.0);
    if playing {
        for dx in [-9.0f32, 9.0] { cv.rrect(Rect::new(pc.0 + dx * u - 5.0 * u, pc.1 - 15.0 * u, 10.0 * u, 30.0 * u), 2.5 * u, Paint::Solid(WHITE), 1.0); }
    } else {
        cv.tri((pc.0 - 10.0 * u, pc.1 - 17.0 * u), (pc.0 - 10.0 * u, pc.1 + 17.0 * u), (pc.0 + 18.0 * u, pc.1), WHITE);
    }
    // forma de onda real (quando a GUI já calculou) tingida até a posição; senão uma linha de progresso
    let secs = external.map_or_else(|| cur.map_or(0.0, |t| t.secs), |m| m.secs);
    let pos = external.map_or_else(|| if cur.is_some() { mu.pos } else { 0.0 }, |m| m.pos);
    let frac = if secs > 0.0 { (pos / secs).clamp(0.0, 1.0) } else { 0.0 };
    let b = pl.bar;
    match cur.map(|t| &t.peaks).filter(|p| !p.is_empty()) {
        Some(peaks) => {
            let n = peaks.len();
            let bw = b.w / n as f32;
            for (k, &p) in peaks.iter().enumerate() {
                let hh = (3.0 * u + p as f32 / 255.0 * (b.h - 3.0 * u)).max(2.0);
                let on = (k as f32 + 0.5) / n as f32 <= frac;
                cv.rrect(Rect::new(b.x + k as f32 * bw, b.cy() - hh * 0.5, (bw * 0.7).max(1.0), hh), 1.0, Paint::Solid(if on { ACCENT } else { rgb(0x44, 0x48, 0x56) }), 1.0);
            }
        }
        None => {
            cv.rrect(Rect::new(b.x, b.cy() - 2.5 * u, b.w, 5.0 * u), 2.5 * u, Paint::Solid(rgb(0x44, 0x48, 0x56)), 1.0);
            cv.rrect(Rect::new(b.x, b.cy() - 2.5 * u, b.w * frac, 5.0 * u), 2.5 * u, Paint::Solid(ACCENT), 1.0);
            cv.circle(b.x + b.w * frac, b.cy(), 8.0 * u, Paint::Solid(WHITE), 1.0);
        }
    }
    let tsz = 13.0 * u;
    cv.text(fonts, Weight::Regular, tsz, &super::music::fmt_time(pos), b.x, b.y + b.h + 6.0 * u, Align::Left, DIM);
    let total = if secs > 0.0 { super::music::fmt_time(secs) } else { String::from("--:--") };
    cv.text(fonts, Weight::Regular, tsz, &total, b.x + b.w, b.y + b.h + 6.0 * u, Align::Right, DIM);
    // status (driver de som, abrindo…) e onde o arquivo ficou
    let status = if cur.is_none() { String::from("Toque para tocar") } else if !mu.note().is_empty() { String::from(mu.note()) } else { String::new() };
    if !status.is_empty() { let st = fit(fonts, Weight::Regular, 13.0 * u, &status, tw); cv.text(fonts, Weight::Regular, 13.0 * u, &st, pl.card.cx(), pl.card.y + 84.0 * u, Align::Center, rgb(0xa0, 0xa8, 0xc0)); }
    let saved = format!("Salvo em downloads/{} ({} KiB)", name, (size as u64).div_ceil(1024));
    let saved = fit(fonts, Weight::Regular, 13.0 * u, &saved, page.w - 48.0 * u);
    cv.text(fonts, Weight::Regular, 13.0 * u, &saved, page.cx(), pl.card.y + pl.card.h + 18.0 * u, Align::Center, DIM);
    if trunc {
        cv.text(fonts, Weight::Regular, 13.0 * u, "O arquivo não coube inteiro: só o começo foi baixado.", page.cx(), pl.card.y + pl.card.h + 40.0 * u, Align::Center, rgb(0xe0, 0x90, 0x30));
    }
}

fn lines(cv: &mut Canvas, fonts: &mut Fonts, u: f32, cx: f32, y: f32, title: &str, body: &[&str]) {
    cv.text(fonts, Weight::Semi, 26.0 * u, title, cx, y + 60.0 * u, Align::Center, TEXT);
    for (i, s) in body.iter().enumerate() {
        cv.text(fonts, Weight::Regular, 16.0 * u, s, cx, y + 118.0 * u + i as f32 * 28.0 * u, Align::Center, DIM);
    }
}

// ───────────── rede (ponte com o laço principal) ─────────────
impl Shell {
    /// Próximo pedido a enviar ao `net-svc` (um por vez).
    pub fn take_net_request(&mut self) -> Option<NetRequest> { if self.browser.outbox.is_empty() { None } else { Some(self.browser.outbox.remove(0)) } }
    /// Há um pedido esperando resposta? (o laço principal não faz outras perguntas ao `net-svc` enquanto isso).
    pub fn net_busy(&self) -> bool { !self.browser.inflight.is_empty() || !self.browser.outbox.is_empty() }
    /// Informa o estado da rede (resposta ao `K_HELLO`) ou `state = 0` se o serviço não existe.
    pub fn net_state(&mut self, state: u8, ip: [u8; 4], mac: [u8; 6], tls: bool) {
        let n = NetInfo { state, ip, mac, tls };
        if n != self.browser.net { self.browser.net = n; self.dirty = true; }
        // a rede acabou de ficar pronta: abas que falharam por falta de rede recarregam sozinhas
        let ready = state == 2;
        if ready && !self.browser.net_ready { for i in 0..self.browser.tabs.len() { self.browser.reload_if_net_error(i); } }
        self.browser.net_ready = ready;
        self.browser.ensure_loaded();
    }
    pub fn net_info(&self) -> NetInfo { self.browser.net }
    /// C3.193: desenhar as páginas com o motor de CSS (o navegador em processo próprio liga).
    pub fn set_css_engine(&mut self, on: bool) { self.browser.css_engine = on; }
    /// O resultado `d` precisa do corpo da página (arquivo /cache/pagina.html)?
    /// O resultado é o corpo de uma imagem que o navegador espera (o laço principal deve ler `/cache/img.bin`)?
    pub fn net_wants_image(&self, d: &np::Done) -> bool {
        self.browser.is_inflight(d.id, np::MODE_IMAGE) && d.error == 0 && (200..300).contains(&d.status)
    }
    /// O resultado é um script externo que uma página espera (o laço principal deve ler `/cache/script.js`)?
    pub fn net_wants_script(&self, d: &np::Done) -> bool {
        self.browser.is_inflight(d.id, np::MODE_SCRIPT) && d.error == 0 && (200..300).contains(&d.status)
    }
    /// Resposta de um `fetch`/XHR (o corpo vem de `np::cache_path(id)`, mesmo com erro HTTP)?
    pub fn net_wants_fetch(&self, d: &np::Done) -> bool { self.browser.is_inflight(d.id, np::MODE_FETCH) && (d.error == 0 || d.error == np::E_TRUNCATED) && d.status != 0 }
    /// Quantos bytes ler da resposta `d` (em `np::cache_path(d.id)`), ou `None` se ninguém espera o corpo.
    pub fn net_body_cap(&self, d: &np::Done) -> Option<usize> {
        // C17: blocos e manifesto do Instalador (ids proprios)
        if self.installer_owns(d.id) { return Some(netcore::MAX_FETCH_BODY); }
        if self.net_wants_body(d) { Some(netcore::MAX_HTML) }
        else if self.net_wants_image(d) { Some(netcore::MAX_IMG_BODY) }
        else if self.net_wants_script(d) { Some(netcore::MAX_SCRIPT_BODY) }
        else if self.net_wants_fetch(d) { Some(netcore::MAX_FETCH_BODY) }
        else { None }
    }
    pub fn net_wants_body(&self, d: &np::Done) -> bool {
        self.browser.is_inflight(d.id, np::MODE_PAGE) && d.name.is_empty() && (d.error == 0 || d.error == np::E_TRUNCATED) && d.status != 0
    }
    /// C23: o `net-svc` avisou que o pedido `id` terminou em outro endereço (redirecionamento). Chamado antes de
    /// `net_done` por quem leu `np::url_path(id)`.
    pub fn net_final_url(&mut self, id: u32, url: &str) {
        if url.len() <= netcore::MAX_URL && netcore::Url::parse(url).is_ok() { self.browser.final_urls.push((id, url.into())); if self.browser.final_urls.len() > 16 { self.browser.final_urls.remove(0); } }
    }
    pub fn net_done(&mut self, d: &np::Done, body: Option<&[u8]>) {
        if self.installer_owns(d.id) { self.installer_net_done(d, body); return; }
        let waiting = self.browser.tabs.iter().position(|t| matches!(t.load, Load::Wait(id) if id == d.id));
        self.browser.on_done(d, body);
        self.browser_js_flush();
        // arquivo de áudio aberto na aba atual: começa a tocar (como um navegador abrindo um .ogg)
        if let Some(i) = waiting {
            if let Load::Saved { name, trunc, .. } = &self.browser.tabs[i].load {
                let (n, t) = (name.clone(), *trunc);
                self.push_notice(if t { "Download concluído (cortado)" } else { "Download concluído" }, &n);
            }
            if let Load::Saved { name, .. } = &self.browser.tabs[i].load {
                if playable_audio(name) && i == self.browser.cur {
                    let p = downloads_path(name);
                    self.browser.media = Some(p.clone());
                    self.music_external_start(&p, ExternalMediaOwner::Browser);
                }
            }
        }
        self.browser.ensure_loaded();
        self.dirty = true;
    }
    /// Depois de código de página rodar: mostra o último `alert()` e dispara o que a navegação pediu.
    pub(super) fn browser_js_flush(&mut self) {
        if let Some(m) = self.browser.alerts.pop() {
            let m: String = m.chars().take(160).collect();
            self.toast = Some((if m.trim().is_empty() { String::from("A página mostrou um aviso") } else { format!("A página diz: {m}") }, 4.0));
            self.browser.alerts.clear();
        }
        self.browser.ensure_loaded();
        self.dirty = true;
    }
    /// A cada quadro: relógio dos scripts e timers da aba visível.
    pub(super) fn browser_js_update(&mut self) {
        if self.web_remote() { return; }
        self.browser.now = self.time;
        // C3.123: imagens chegaram e o layout ficou segurado: redesenha quando o intervalo passar
        { let t = self.browser.tab(); if t.wrap.borrow().as_ref().is_some_and(|c| c.key.2 != t.img_ver || !c.complete) || t.pending.borrow().is_some() || webview::stale(t) { self.dirty = true; } }
        // abriu (ou voltou para) o navegador: aba que não mostra a página (erro de rede, nada carregado) recarrega sozinha
        let fg = self.browser_active();
        if fg && !self.browser.was_fg { self.browser.reload_if_missing(self.browser.cur); self.browser.ensure_loaded(); self.dirty = true; }
        // C23: o `meta refresh` da aba atual venceu
        let now = self.browser.now;
        if let Some(to) = self.browser.tab().refresh.as_ref().filter(|r| r.0 <= now).map(|r| r.1.clone()) {
            self.browser.tabs[self.browser.cur].refresh = None;
            self.browser.go(&to);
            self.browser.ensure_loaded();
            self.dirty = true;
        }
        self.browser.was_fg = fg;
        // C3.195: o desenho pelo motor achou imagens que só o CSS pede: entram na fila de pedidos
        if fg && self.browser.tab().extra.borrow().iter().any(|e| matches!(e.1, ImgState::Pending)) && self.browser.has_slot() { self.browser.ensure_loaded(); }
        // C3.183: carga que cedeu a vez continua (uma fatia por quadro, em qualquer aba)
        if self.browser.js_resume() { self.browser_js_flush(); }
        if !fg { return; }
        // C3.183: digitação que pausou vai para o script
        let cur = self.browser.cur;
        if self.browser.js_typed_flush(cur, false) { self.browser_js_flush(); }
        let fx = self.browser.js_tick(self.frame_planned);
        if fx.redrawn || fx.navigated || !self.browser.alerts.is_empty() || !self.browser.fetch_q.is_empty() { self.browser_js_flush(); }
    }
    /// Texto novo do console JavaScript (o laço principal grava em `/downloads/js-console.txt`).
    pub fn take_js_console(&mut self) -> Option<String> { self.browser.take_console() }
    /// O serviço de rede sumiu: falha o que estava pendente.
    pub fn net_lost(&mut self) {
        self.browser.net = NetInfo { state: 0, ip: [0; 4], mac: [0; 6], tls: false };
        self.browser.outbox.clear();
        for (id, _) in core::mem::take(&mut self.browser.inflight) {
            self.browser.on_done(&np::Done { id, status: 0, error: np::E_TIMEOUT, size: 0, name: String::new() }, None);
        }
        self.browser.fetch_q.clear();
        self.browser.ensure_loaded();
        self.dirty = true;
    }
}

// ───────────── entrada ─────────────
impl Shell {
    pub(super) fn browser_active(&self) -> bool { self.foreground() == Some(AppId::Web) }
    /// C24 (N2½): a página da frente pediu `requestAnimationFrame`: a interface pede quadros ao Compasso.
    pub(super) fn browser_wants_frames(&self) -> bool { !self.web_remote() && self.browser_active() && self.browser.wants_frame() }

    pub(super) fn browser_tap(&mut self, x: f32, y: f32) {
        // C3.183: toque em qualquer lugar: o script recebe antes a digitação que ainda não tinha visto
        let cur = self.browser.cur;
        if self.browser.js_typed_flush(cur, true) { self.browser_js_flush(); }
        if self.browser_player_tap(x, y) { self.dirty = true; return; }
        let before = (self.browser.editing, self.browser.tab().focus);
        self.browser_tap_inner(x, y);
        // barra de endereço / pesquisa ou campo de texto da página acabou de ganhar o foco: teclado na tela sozinho
        let after = (self.browser.editing, self.browser.tab().focus);
        if (after.0 && !before.0) || (after.1.is_some() && after.1 != before.1) { self.osk_auto(); }
        self.browser.ensure_loaded();
        self.browser_media_sync();
        self.dirty = true;
    }

    /// Abre um arquivo local (do Arquivos) no navegador: vídeo no player de vídeo, áudio no player de áudio.
    pub(super) fn browser_open_local(&mut self, path: &str, size: u64, from: Rect) {
        // C3.184: com o navegador separado, vídeos do Arquivos abrem no app Vídeos
        if self.web_remote() { self.vids_open_file(path); let _ = (size, from); return; }
        let b = &mut self.browser;
        if b.tabs.len() < MAX_BTABS && !(b.tabs.len() == 1 && b.tabs[0].url == HOME) { b.new_tab(); }
        let cur = b.cur;
        let t = &mut b.tabs[cur];
        let url = format!("file://{path}");
        t.hist.truncate(t.hpos + 1);
        t.hist.push(url.clone());
        t.hpos = t.hist.len() - 1;
        t.url = url;
        t.reset_load(np::MODE_PAGE);
        t.load = Load::Saved { name: path.into(), size: size.min(u32::MAX as u64) as u32, trunc: false };
        b.editing = false;
        self.win_open(AppId::Web, from);
        self.browser_media_sync();
        self.dirty = true;
    }

    /// Toque no player de áudio da aba (tocar/pausar, ou na forma de onda para pular). `true` = era do player.
    fn browser_player_tap(&mut self, x: f32, y: f32) -> bool {
        let Load::Saved { name, .. } = &self.browser.tab().load else { return false };
        if super::video::is_video_name(name) && !self.browser.menu {
            let body = win::body_rect(self.w as f32, self.h as f32, self.u);
            let l = layout(self.u, body, &self.browser);
            if !l.page.contains(x, y) { return false; }
            let (u, vl) = (self.u, video_lay(l.page, self.u));
            if vl.play.inset(-12.0 * u).contains(x, y) || vl.area.contains(x, y) { self.video_toggle(); return true; }
            if Rect::new(vl.bar.x - 8.0 * u, vl.bar.y - 14.0 * u, vl.bar.w + 16.0 * u, vl.bar.h + 28.0 * u).contains(x, y) { self.video_seek_frac((x - vl.bar.x) / vl.bar.w); return true; }
            return true;
        }
        if !playable_audio(name) || self.browser.menu { return false; }
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let l = layout(self.u, body, &self.browser);
        if !l.page.contains(x, y) { return false; }
        let (u, pl, path) = (self.u, player_lay(l.page, self.u), downloads_path(name));
        if pl.play.inset(-12.0 * u).contains(x, y) {
            self.browser.media = Some(path.clone());
            self.music_external_toggle(&path, ExternalMediaOwner::Browser);
            return true;
        }
        if Rect::new(pl.bar.x - 8.0 * u, pl.bar.y - 14.0 * u, pl.bar.w + 16.0 * u, pl.bar.h + 28.0 * u).contains(x, y) {
            if self.music_path() != Some(path.as_str()) { self.browser.media = Some(path.clone()); self.music_external_start(&path, ExternalMediaOwner::Browser); }
            self.music_external_seek((x - pl.bar.x) / pl.bar.w, ExternalMediaOwner::Browser);
            return true;
        }
        pl.card.contains(x, y)
    }
    /// O áudio que o navegador abriu para quando nenhuma aba mostra mais o player dele (voltou, mudou de página, fechou a
    /// aba ou a janela) — como um `<audio>` que some com a página. Minimizar mantém tocando.
    pub(super) fn browser_media_sync(&mut self) {
        if self.web_remote() { return; }
        // vídeo: fica aberto enquanto a aba ATUAL do navegador (janela aberta, mesmo minimizada) mostra um .mp4
        let open = self.win.wins.iter().any(|w| w.app == AppId::Web && !w.closing);
        let want = match &self.browser.tab().load { Load::Saved { name, .. } if open && super::video::is_video_name(name) => Some(downloads_path(name)), _ => None };
        if want.is_some() {
            let body = win::body_rect(self.w as f32, self.h as f32, self.u);
            let l = layout(self.u, body, &self.browser);
            self.video.area = Some(video_lay(l.page, self.u).area);
        }
        match want {
            Some(p) if self.video.path.as_deref() != Some(p.as_str()) => { self.video_open(&p); self.video.from_browser = true; }
            None if self.video.path.is_some() && self.video.from_browser => self.video_close(),
            _ => {}
        }
        let Some(p) = self.browser.media.clone() else { return };
        let open = self.win.wins.iter().any(|w| w.app == AppId::Web && !w.closing);
        let shown = open && self.browser.tabs.iter().any(|t| matches!(&t.load, Load::Saved { name, .. } if downloads_path(name) == p));
        if !shown {
            self.music_external_end(ExternalMediaOwner::Browser);
            self.browser.media = None;
        }
    }

    /// Toque num campo ou botão de formulário? Texto: foco; botão: envia.
    fn browser_tap_field(&mut self, x: f32, y: f32) -> bool {
        let b = &mut self.browser;
        let cur = b.cur;
        let Load::Page { doc, .. } = &b.tabs[cur].load else { return false };
        let Some(&(_, fi)) = b.tabs[cur].fhits.borrow().iter().find(|(r, _)| r.contains(x, y)) else { return false };
        let (kind, node) = (doc.fields[fi].kind, doc.fields[fi].node);
        // o campo que tinha o foco perdeu: `change`
        let old = b.tabs[cur].focus;
        let lost = old.filter(|o| *o != fi).and_then(|o| doc.fields.get(o)).map_or(0, |f| f.node);
        b.editing = false;
        if let (true, Some(js)) = (lost != 0, b.tabs[cur].js.as_mut()) { jscore::stack::on_big_stack(|| js.page.changed(lost)); }
        match kind {
            html::FieldKind::Text => { b.tabs[cur].focus = Some(fi); }
            html::FieldKind::Button => { b.tabs[cur].focus = None; if node != 0 { b.js_press(cur, node); } self.browser_js_flush(); }
            html::FieldKind::Submit => {
                b.tabs[cur].focus = None;
                // botão de envio com ouvinte de clique: o script decide primeiro
                if node != 0 && b.tabs[cur].js.is_some() {
                    let (prevented, fx) = b.js_press(cur, node);
                    self.browser_js_flush();
                    if prevented || fx.navigated { return true; }
                }
                self.browser_submit(fi, Some(fi));
            }
        }
        true
    }

    /// Envia o formulário do campo `fi` (GET): ação resolvida contra a página + `?campos`. POST é recusado com aviso.
    fn browser_submit(&mut self, fi: usize, clicked: Option<usize>) {
        // página com scripts: o evento `submit` vem antes (e pode cancelar o envio ou navegar ele mesmo)
        let cur = self.browser.cur;
        let form_node = match &self.browser.tabs[cur].load {
            Load::Page { doc, .. } => doc.fields.get(fi).and_then(|f| f.form.checked_sub(1)).and_then(|k| doc.forms.get(k as usize)).map_or(0, |f| f.node),
            _ => 0,
        };
        if form_node != 0 && self.browser.tabs[cur].js.is_some() {
            if let Load::Page { doc, .. } = &self.browser.tabs[cur].load { if let (Some(n), Some(js)) = (doc.fields.get(fi).map(|f| f.node).filter(|n| *n != 0), self.browser.tabs[cur].js.as_mut()) { jscore::stack::on_big_stack(|| js.page.changed(n)); } }
            let (prevented, fx) = self.browser.js_submit(cur, form_node);
            self.browser_js_flush();
            if prevented || fx.navigated { return; }
            // o redesenho pode ter mudado a lista de campos
            if !matches!(&self.browser.tabs[cur].load, Load::Page { doc, .. } if fi < doc.fields.len()) { return; }
        }
        let b = &mut self.browser;
        let cur = b.cur;
        let t = &b.tabs[cur];
        let res: Result<String, &'static str> = (|| {
            let Load::Page { doc, .. } = &t.load else { return Err("") };
            let f = &doc.fields[fi];
            if f.form == 0 { return Err("Este campo não pertence a um formulário"); }
            let form = &doc.forms[f.form as usize - 1];
            if !form.get { return Err("Formulários com POST ainda não são suportados"); }
            let base = netcore::Url::parse(&t.url).map_err(|_| "Endereço da página inválido")?;
            let action = if form.action.trim().is_empty() { base.to_string() } else { netcore::resolve(&base, &form.action).map_err(|_| "Envio recusado (https para http)")?.to_string() };
            let action = action.split(['?', '#']).next().unwrap_or("").into();
            let mut pairs: Vec<(String, String)> = form.hidden.clone();
            for (i, fl) in doc.fields.iter().enumerate() {
                if fl.form == f.form && fl.kind == html::FieldKind::Text && !fl.name.is_empty() { pairs.push((fl.name.clone(), t.vals.get(i).cloned().unwrap_or_default())); }
            }
            if let Some(c) = clicked { let cf = &doc.fields[c]; if cf.kind == html::FieldKind::Submit && !cf.name.is_empty() { pairs.push((cf.name.clone(), cf.value.clone())); } }
            let q: Vec<String> = pairs.iter().map(|(k, v)| format!("{}={}", netcore::form_encode(k), netcore::form_encode(v))).collect();
            Ok(if q.is_empty() { action } else { format!("{}?{}", action, q.join("&")) })
        })();
        match res {
            Ok(url) => b.go(&url),
            Err("") => {}
            Err(m) => b.tabs[cur].notice = Some(m),
        }
    }

    /// Toque num link da página? Resolve o endereço contra a URL atual e navega (nunca rebaixa https→http).
    fn browser_follow_link(&mut self, x: f32, y: f32) -> bool {
        let b = &mut self.browser;
        let t = b.tab();
        let Load::Page { doc, .. } = &t.load else { return false };
        let Some(&(_, id)) = t.hits.borrow().iter().find(|(r, _)| r.contains(x, y)) else { return false };
        let Some(href) = doc.links.get(id as usize - 1) else { return false };
        // elemento com ouvinte de clique (página com scripts)
        if let Some(n) = href.strip_prefix("fer-js:").and_then(|v| v.parse::<u32>().ok()) {
            let cur = b.cur;
            b.js_click(cur, n);
            self.browser_js_flush();
            return true;
        }
        let Ok(base) = netcore::Url::parse(&t.url) else { return true };
        let Ok(dest) = netcore::resolve(&base, href) else { return true };
        let dest = dest.to_string();
        b.go(&dest);
        true
    }

    /// Rola o texto da aba atual: `dir` em linhas (negativo = para cima).
    /// Rola a aba atual `d` px (negativo = para cima), sem passar das pontas; para o arremesso.
    fn browser_scroll(&mut self, d: f32) {
        let t = &mut self.browser.tabs[self.browser.cur];
        let max = t.max_scroll();
        t.scroll = (t.scroll + d).clamp(0.0, max);
        t.vel = 0.0;
    }

    /// Dedo desceu na página: começa um arraste (rolagem) ou pega a barra lateral.
    pub(super) fn browser_press(&mut self, x: f32, y: f32) {
        if self.web_remote() { self.web_pointer(x, y, true, false); return; }
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let l = layout(self.u, body, &self.browser);
        let u = self.u;
        let b = &mut self.browser;
        b.drag = None;
        if b.menu || !l.page.contains(x, y) || !matches!(b.tab().load, Load::Page { .. }) { return; }
        let t = &mut b.tabs[b.cur];
        t.vel = 0.0; // dedo na página segura o arremesso
        let (total, view) = t.metrics.get();
        if let Some((track, thumb)) = scrollbar(l.page, u, total, view, t.scroll) {
            // a área de toque da barra é bem mais larga que o desenho
            if x >= track.x - 18.0 * u && y >= track.y - 8.0 * u && y <= track.y + track.h + 8.0 * u {
                // tocou fora do polegar: o polegar pula para lá (centrado no dedo)
                let grab = if y >= thumb.y && y <= thumb.y + thumb.h { y - thumb.y } else { thumb.h * 0.5 };
                b.drag = Some(BDrag::Bar { grab });
                self.browser_bar_to(y, grab);
                return;
            }
        }
        b.drag = Some(BDrag::Page { y0: y, s0: t.scroll, moved: false });
    }

    fn browser_bar_to(&mut self, y: f32, grab: f32) {
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let l = layout(self.u, body, &self.browser);
        let t = &mut self.browser.tabs[self.browser.cur];
        let (total, view) = t.metrics.get();
        let Some((track, thumb)) = scrollbar(l.page, self.u, total, view, t.scroll) else { return };
        let room = (track.h - thumb.h).max(1.0);
        let p = ((y - grab - track.y) / room).clamp(0.0, 1.0);
        t.scroll = p * (total - view).max(0.0);
        t.vel = 0.0;
        self.dirty = true;
    }

    /// Dedo andando: a página segue o dedo (ou o polegar da barra).
    pub(super) fn browser_drag(&mut self, _x: f32, y: f32) {
        if self.web_remote() { self.web_pointer(_x, y, true, false); return; }
        match self.browser.drag {
            Some(BDrag::Bar { grab }) => self.browser_bar_to(y, grab),
            Some(BDrag::Page { y0, s0, moved }) => {
                let moved = moved || (y - y0).abs() > TAP_SLOP * self.u;
                self.browser.drag = Some(BDrag::Page { y0, s0, moved });
                if moved {
                    let t = &mut self.browser.tabs[self.browser.cur];
                    t.scroll = (s0 - (y - y0)).clamp(0.0, t.max_scroll());
                    self.dirty = true;
                }
            }
            None => {}
        }
    }

    /// Dedo subiu. `true` = era um arraste (não tratar como toque). Um deslize rápido continua rolando (arremesso).
    pub(super) fn browser_release(&mut self, vy: f32) -> bool {
        let d = self.browser.drag.take();
        match d {
            Some(BDrag::Bar { .. }) => { self.dirty = true; true }
            Some(BDrag::Page { moved: true, .. }) => {
                let t = &mut self.browser.tabs[self.browser.cur];
                t.vel = if vy.abs() > 120.0 * self.u { -vy } else { 0.0 };
                self.dirty = true;
                true
            }
            _ => false,
        }
    }

    /// Arremesso: a rolagem continua e desacelera (atrito exponencial), parando nas pontas.
    pub(super) fn browser_fling(&mut self, dt: f32) {
        let t = &mut self.browser.tabs[self.browser.cur];
        if t.vel.abs() < 1.0 { t.vel = 0.0; return; }
        let max = t.max_scroll();
        t.scroll += t.vel * dt;
        t.vel *= libm::expf(-3.2 * dt);
        if t.scroll <= 0.0 || t.scroll >= max { t.scroll = t.scroll.clamp(0.0, max); t.vel = 0.0; }
        if t.vel.abs() < 20.0 { t.vel = 0.0; }
        self.dirty = true;
    }
    /// A página está rolando sozinha (pede quadros)?
    pub(super) fn browser_scrolling(&self) -> bool { self.browser_active() && self.browser.tab().vel != 0.0 }

    fn browser_tap_inner(&mut self, x: f32, y: f32) {
        let body = win::body_rect(self.w as f32, self.h as f32, self.u);
        let l = layout(self.u, body, &self.browser);
        let b = &mut self.browser;
        if b.menu {
            b.menu = false;
            if let Some(i) = l.menu.iter().position(|r| r.contains(x, y)) {
                if !menu_enabled(b, i) { return; }
                match i {
                    0 => b.new_tab(),
                    1 => b.go(START_URL),
                    2 => { let keep = b.tabs.remove(b.cur); b.tabs.clear(); b.tabs.push(keep); b.cur = 0; }
                    3 => { let c = b.cur; b.close_tab(c); }
                    _ => b.download_current(),
                }
                b.ensure_loaded();
                self.dirty = true;
            }
            return;
        }
        if l.menu_btn.contains(x, y) { b.editing = false; b.menu = true; return; }
        if !l.page_contains_chrome(x, y) {
            if self.browser_tap_field(x, y) { return; }
            if self.browser_follow_link(x, y) { return; }
            self.browser.tabs[self.browser.cur].focus = None;
        }
        let b = &mut self.browser;
        if let Some(i) = l.dots.iter().position(|r| r.contains(x, y)) { b.cur = i; b.editing = false; return; }
        if l.plus.contains(x, y) { b.new_tab(); return; }
        if l.nav[0].contains(x, y) { b.back(); return; }
        if l.nav[1].contains(x, y) { b.fwd(); return; }
        if l.nav[2].contains(x, y) { if b.tab().url != HOME { let u = b.tab().url.clone(); b.go(&u); } return; }
        if l.nav[3].contains(x, y) { b.go(START_URL); return; }
        if l.pill.contains(x, y) || (b.tab().url == HOME && l.search.contains(x, y)) { b.start_edit(); return; }
        for (r, _, url, _) in &l.tiles { if r.contains(x, y) { b.go(url); return; } }
        b.editing = false;
    }

    /// Teclado com o navegador em primeiro plano. Devolve `true` se tratou a tecla.
    pub(super) fn browser_key(&mut self, k: Key) -> bool {
        if self.web_remote() { self.web_key(k); return true; }
        let r = self.browser_key_inner(k);
        self.browser.ensure_loaded();
        self.browser_media_sync();
        r
    }

    fn browser_key_inner(&mut self, k: Key) -> bool {
        if !self.browser.editing && !self.browser.menu {
            let cur = self.browser.cur;
            if let Some(fi) = self.browser.tabs[cur].focus {
                match k {
                    // C3.183: a letra aparece na hora; o script da página fica sabendo quando a digitação pausa
                    Key::Char(c) if !c.is_control() => { let t = &mut self.browser.tabs[cur]; if let Some(v) = t.vals.get_mut(fi) { if v.chars().count() < 300 { v.push(c); } } self.browser.js_type_later(cur, fi); self.dirty = true; return true; }
                    Key::Backspace => { if let Some(v) = self.browser.tabs[cur].vals.get_mut(fi) { v.pop(); } self.browser.js_type_later(cur, fi); self.dirty = true; return true; }
                    Key::Enter => { if self.browser.js_typed_flush(cur, true) { self.browser_js_flush(); } self.browser_submit(fi, None); self.dirty = true; return true; }
                    Key::Escape => { if self.browser.js_typed_flush(cur, true) { self.browser_js_flush(); } self.browser.tabs[cur].focus = None; self.dirty = true; return true; }
                    _ => {}
                }
            }
        }
        if !self.browser.editing && !self.browser.menu {
            let page = (self.browser.tab().metrics.get().1 - 40.0 * self.u).max(40.0 * self.u);
            let line = 3.0 * 26.0 * self.u;
            let d = match k { Key::Down => Some(line), Key::Up => Some(-line), Key::Char(' ') => Some(page), _ => None };
            if let (Some(d), Load::Page { .. }) = (d, &self.browser.tab().load) { self.browser_scroll(d); self.dirty = true; return true; }
        }
        let b = &mut self.browser;
        match k {
            Key::Char(c) => { b.menu = false; b.type_char(c); true }
            Key::Backspace => { if b.editing { b.backspace(); } else { b.back(); } true }
            Key::Enter => { if b.editing { b.commit(); } true }
            Key::Escape => { if b.menu { b.menu = false; true } else if b.editing { b.editing = false; true } else { false } }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Shell { open_sized(640, 480) }
    fn open_sized(w: usize, h: usize) -> Shell {
        let mut s = Shell::new(w, h);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.render();
        for c in "naveg".chars() { s.key(Key::Char(c)); }
        s.update(0.3);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        assert_eq!(s.foreground(), Some(AppId::Web));
        s
    }
    fn lay(s: &Shell) -> Lay { layout(s.u, win::body_rect(s.w as f32, s.h as f32, s.u), &s.browser) }
    fn tap(s: &mut Shell, r: Rect) { s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy()); s.render(); }
    fn typed(s: &mut Shell, t: &str) { for c in t.chars() { s.key(Key::Char(c)); } }

    #[test]
    fn normalize_decides_between_internal_pages_and_web_addresses() {
        assert_eq!(normalize(""), HOME);
        assert_eq!(normalize("example.com"), "https://example.com");
        assert_eq!(normalize("http://a.b/c"), "http://a.b/c");
        assert_eq!(normalize("sobre"), "fer://sobre");
        // C23: palavras viram busca (antes, "fer://duas palavras": nada acontecia)
        assert_eq!(normalize("duas palavras"), "https://html.duckduckgo.com/html/?q=duas+palavras");
        assert_eq!(normalize("gatos"), "https://html.duckduckgo.com/html/?q=gatos");
        assert_eq!(normalize("youtube.com/watch?v=x"), "https://youtube.com/watch?v=x");
        assert_eq!(normalize("localhost:8080/a"), "https://localhost:8080/a");
        assert_eq!(normalize("o que é rust?"), "https://html.duckduckgo.com/html/?q=o+que+%C3%A9+rust%3F");
        assert_eq!(normalize("fim."), "https://html.duckduckgo.com/html/?q=fim.");
    }

    #[test]
    fn the_browser_opens_on_google_com_br_and_the_chrome_icon_is_gone() {
        let s = open();
        assert_eq!(s.browser.tab().url, "https://www.google.com.br");
        assert_eq!(s.browser.tab().title(), "google.com.br");
        assert!(!crate::icons::APPS.iter().any(|a| a.name == "Chrome"));
        assert_eq!(crate::icons::APPS.iter().filter(|a| a.id == AppId::Web).count(), 1);
    }

    #[test]
    fn the_bar_is_a_single_compact_row_with_tabs_as_dots_on_the_right() {
        let mut s = open();
        let l = lay(&s);
        assert!((l.bar.h - 40.0 * s.u).abs() < 0.01);
        assert_eq!(l.dots.len(), 1);
        assert!(l.nav.iter().all(|r| r.y >= l.bar.y && r.y + r.h <= l.bar.y + l.bar.h));
        assert!(l.nav[3].x + l.nav[3].w <= l.pill.x, "casinha antes do endereco");
        assert!(l.pill.x + l.pill.w <= l.plus.x, "endereco antes do +");
        assert!(l.plus.x + l.plus.w <= l.dots[0].x + 0.1 && l.dots[0].x + l.dots[0].w <= l.menu_btn.x, "+ bolinhas menu, nessa ordem");
        let p = l.plus; tap(&mut s, p);
        let l2 = lay(&s);
        assert_eq!(l2.dots.len(), 2);
        assert!(l2.dots[0].x + l2.dots[0].w <= l2.dots[1].x + 0.1);
        assert_eq!(s.browser.cur, 1);
        tap(&mut s, l2.dots[0]);
        assert_eq!(s.browser.cur, 0, "tocar numa bolinha troca de aba");
    }

    #[test]
    fn typing_then_enter_navigates_and_back_forward_home_walk_the_history() {
        let mut s = open();
        let p = lay(&s).pill; tap(&mut s, p);
        assert!(s.browser.editing);
        typed(&mut s, "example.com");
        assert_eq!(s.browser.input, "example.com", "a primeira tecla substitui o texto antigo");
        s.key(Key::Enter);
        assert_eq!(s.browser.tab().url, "https://example.com");
        assert!(s.browser.can_back() && !s.browser.can_fwd());
        let r = lay(&s).nav[0]; tap(&mut s, r);
        assert_eq!(s.browser.tab().url, START_URL);
        let r = lay(&s).nav[1]; tap(&mut s, r);
        assert_eq!(s.browser.tab().url, "https://example.com");
        let r = lay(&s).nav[3]; tap(&mut s, r);
        assert_eq!(s.browser.tab().url, START_URL, "a casinha vai para www.google.com.br");
    }

    #[test]
    fn escape_cancels_editing_then_leaves_the_app() {
        let mut s = open();
        typed(&mut s, "abc");
        assert!(s.browser.editing);
        s.key(Key::Escape);
        assert!(!s.browser.editing);
        assert_eq!(s.foreground(), Some(AppId::Web));
        s.key(Key::Escape);
        for _ in 0..200 { s.update(1.0 / 60.0); }
        assert_eq!(s.foreground(), None);
    }

    #[test]
    fn a_new_tab_shows_the_start_page_whose_tiles_open_google_and_internal_pages() {
        let mut s = open();
        let r = lay(&s).plus; tap(&mut s, r);
        assert_eq!(s.browser.tab().url, HOME);
        let tiles = lay(&s).tiles;
        assert_eq!(tiles.len(), 3);
        tap(&mut s, tiles[1].0);
        assert_eq!(s.browser.tab().url, "fer://sobre");
        let r = lay(&s).plus; tap(&mut s, r);
        let t = lay(&s).tiles[0].0; tap(&mut s, t);
        assert_eq!(s.browser.tab().url, START_URL);
        // o campo grande da pagina inicial tambem abre a edicao
        let r = lay(&s).plus; tap(&mut s, r);
        let sr = lay(&s).search; tap(&mut s, sr);
        assert!(s.browser.editing);
    }

    #[test]
    fn the_menu_opens_new_tab_goes_home_and_closes_tabs() {
        let mut s = open();
        let m = lay(&s).menu_btn; tap(&mut s, m);
        assert!(s.browser.menu);
        let it = lay(&s).menu[0]; tap(&mut s, it);
        assert!(!s.browser.menu);
        assert_eq!(s.browser.tabs.len(), 2);
        let m = lay(&s).menu_btn; tap(&mut s, m);
        let it = lay(&s).menu[1]; tap(&mut s, it);
        assert_eq!(s.browser.tab().url, START_URL, "Pagina inicial");
        let m = lay(&s).menu_btn; tap(&mut s, m);
        let it = lay(&s).menu[2]; tap(&mut s, it);
        assert_eq!(s.browser.tabs.len(), 1, "Fechar as outras abas");
        let m = lay(&s).menu_btn; tap(&mut s, m);
        let it = lay(&s).menu[3]; tap(&mut s, it);
        assert_eq!(s.browser.tabs.len(), 1);
        assert_eq!(s.browser.tab().url, START_URL, "a ultima aba nunca some: volta a pagina inicial");
        // tocar fora fecha o menu sem fazer nada; Esc tambem
        let m = lay(&s).menu_btn; tap(&mut s, m);
        s.pointer_down(300.0, 400.0); s.pointer_up(300.0, 400.0);
        assert!(!s.browser.menu);
        let m = lay(&s).menu_btn; tap(&mut s, m);
        s.key(Key::Escape);
        assert!(!s.browser.menu && s.foreground() == Some(AppId::Web));
    }

    #[test]
    fn disabled_menu_items_do_nothing() {
        let mut s = open();
        let m = lay(&s).menu_btn; tap(&mut s, m);
        let it = lay(&s).menu[2]; tap(&mut s, it);
        assert_eq!(s.browser.tabs.len(), 1, "com uma aba so, 'fechar as outras' esta desligado");
        for _ in 0..10 { let m = lay(&s).menu_btn; tap(&mut s, m); let it = lay(&s).menu[0]; tap(&mut s, it); }
        assert_eq!(s.browser.tabs.len(), MAX_BTABS, "limite de abas");
    }

    #[test]
    fn closing_a_tab_before_the_current_one_keeps_the_same_tab_selected() {
        let mut b = BrowserState::new();
        b.new_tab(); b.go("https://um.x"); b.new_tab(); b.go("https://dois.x");
        assert_eq!(b.cur, 2);
        b.close_tab(0);
        assert_eq!(b.cur, 1);
        assert_eq!(b.tab().url, "https://dois.x");
    }

    #[test]
    fn everything_fits_at_two_sizes_with_six_tabs() {
        for (w, h) in [(640usize, 480usize), (1024, 768)] {
            let mut s = Shell::new(w, h);
            for _ in 0..5 { s.browser.new_tab(); }
            let body = win::body_rect(w as f32, h as f32, s.u);
            let l = layout(s.u, body, &s.browser);
            assert_eq!(l.dots.len(), 6);
            assert!(l.pill.w > 100.0, "o endereco nao some com 6 bolinhas");
            assert!(l.dots.iter().all(|d| d.x >= l.pill.x + l.pill.w));
            s.render();
        }
    }

    // ───────────── rede ─────────────
    fn done(id: u32, status: u16, error: i16, size: u32, name: &str) -> np::Done { np::Done { id, status, error, size, name: name.into() } }
    /// Rede pronta; a pagina inicial (https) pede carregamento e e respondida com falha para nao ocupar o servico.
    fn ready(s: &mut Shell) {
        s.net_state(2, [10, 0, 2, 15], [1; 6], true);
        if let Some(g) = s.take_net_request() { s.net_done(&done(g.id, 0, np::E_TLS, 0, ""), None); }
    }
    fn go_to(s: &mut Shell, url: &str) { s.key(Key::Char('x')); s.browser.input = url.into(); s.browser.fresh = false; s.key(Key::Enter); }

    #[test]
    fn https_is_sent_to_the_service_and_bad_addresses_fail_without_touching_the_network() {
        let mut s = open();
        s.net_state(2, [10, 0, 2, 15], [0x52, 0x54, 0, 0x12, 0x34, 0x56], true);
        let g = s.take_net_request().expect("a pagina inicial (https) vai para o net-svc");
        assert_eq!(g.url, "https://www.google.com.br");
        s.net_done(&done(g.id, 0, np::E_TLS_CERT, 0, ""), None);
        assert!(matches!(s.browser.tab().load, Load::Err { code: np::E_TLS_CERT, .. }));
        s.render();
        go_to(&mut s, "ftp://x.y/z");
        assert!(matches!(s.browser.tab().load, Load::Err { code: 4, .. }));
        assert!(s.take_net_request().is_none());
        s.render();
    }

    #[test]
    fn without_a_nic_http_fails_and_while_connecting_it_waits() {
        let mut s = open();
        go_to(&mut s, "http://10.0.2.2:8000/");
        assert!(matches!(s.browser.tab().load, Load::Fresh(_)), "rede ainda desconhecida: espera");
        s.render();
        s.net_state(1, [0; 4], [1; 6], true);
        assert!(matches!(s.browser.tab().load, Load::Fresh(_)), "esperando DHCP");
        s.net_state(0, [0; 4], [0; 6], true);
        assert!(matches!(s.browser.tab().load, Load::Err { code: np::E_NO_NIC, .. }));
        s.render();
    }

    #[test]
    fn a_page_request_goes_out_once_and_the_html_comes_back_as_text() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://10.0.2.2:8000/a.html");
        let r = s.take_net_request().expect("pedido");
        assert_eq!((r.mode, r.url.as_str()), (np::MODE_PAGE, "http://10.0.2.2:8000/a.html"));
        assert!(s.take_net_request().is_none(), "um so");
        assert!(s.net_busy());
        // segunda aba: o net-svc atende vários pedidos ao mesmo tempo (C3.107), então ela não espera a primeira
        s.browser.new_tab();
        go_to(&mut s, "http://10.0.2.2:8000/b.html");
        let r2 = s.take_net_request().expect("vai junto");
        assert_eq!(r2.url, "http://10.0.2.2:8000/b.html");
        assert_ne!(r2.id, r.id);
        let d = done(r.id, 200, 0, 90, "");
        assert!(s.net_wants_body(&d));
        assert_eq!(s.net_body_cap(&d), Some(netcore::MAX_HTML));
        s.net_done(&d, Some(b"<html><head><title>Ola</title></head><body><h1>Titulo</h1><p>Texto da pagina.</p></body></html>"));
        s.browser.cur = 0;
        match &s.browser.tab().load { Load::Page { doc, status, .. } => { assert_eq!(*status, 200); assert_eq!(doc.title, "Ola"); assert_eq!(doc.blocks.len(), 2); } _ => panic!("pagina") }
        assert_eq!(s.browser.tab().title(), "Ola");
        s.render();
        // resposta de pedido que ninguem espera mais: ignorada, sem estado preso
        s.net_done(&done(999, 200, 0, 0, ""), Some(b"x"));
        assert_eq!(s.browser.inflight, [(r2.id, np::MODE_PAGE)]);
    }

    #[test]
    fn no_more_than_the_parallel_limit_is_in_flight_and_the_queue_moves_as_answers_arrive() {
        let mut s = open();
        ready(&mut s);
        let mut html = String::from("<body>");
        for i in 0..10 { html.push_str(&format!("<img src='/i{i}.png' alt='i{i}'>")); }
        page_with(&mut s, "http://h.x/fotos", &html);
        let mut reqs = Vec::new();
        while let Some(r) = s.take_net_request() { reqs.push(r); }
        assert_eq!(reqs.len(), np::MAX_PARALLEL, "imagens em paralelo, no máximo {}", np::MAX_PARALLEL);
        assert!(reqs.iter().all(|r| r.mode == np::MODE_IMAGE));
        s.net_done(&done(reqs[0].id, 404, 0, 0, ""), None);
        let more: Vec<_> = core::iter::from_fn(|| s.take_net_request()).collect();
        assert_eq!(more.len(), 1, "uma vaga abriu, um pedido saiu");
    }

    fn page_text(s: &Shell) -> String { match &s.browser.tab().load { Load::Page { doc, .. } => doc.blocks.iter().map(|b| b.text()).collect::<Vec<_>>().join("\n"), _ => String::new() } }
    fn kind_rect(s: &Shell, kind: html::FieldKind, nth: usize) -> Rect {
        let Load::Page { doc, .. } = &s.browser.tab().load else { panic!("pagina") };
        let fis: Vec<usize> = doc.fields.iter().enumerate().filter(|(_, f)| f.kind == kind).map(|(i, _)| i).collect();
        let fi = fis[nth];
        s.browser.tab().fhits.borrow().iter().find(|(_, i)| *i == fi).map(|(r, _)| *r).expect("campo desenhado")
    }

    #[test]
    fn scripts_run_external_ones_are_fetched_first_and_the_page_reacts_to_taps_typing_and_timers() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://site.test/app.html");
        let r = s.take_net_request().unwrap();
        let html = br#"<html><head><title>Antes</title><script src="/lib.js"></script></head><body>
            <h1 id="t">sem js</h1><p id="n">0</p><button type="button" id="mais">Mais um</button>
            <input id="q" placeholder="filtro"><p id="eco">-</p><p id="tempo">esperando</p>
            <div id="link">abrir</div><img src="/foto.png" alt="foto">
            <button type="button" id="ir">Ir</button>
            <script>
              document.getElementById('t').textContent = 'com js ' + LIB.versao;
              document.title = 'Depois';
              let n = 0;
              document.getElementById('mais').addEventListener('click', () => { n++; document.getElementById('n').textContent = String(n); if (n === 2) alert('dois cliques'); });
              document.getElementById('q').addEventListener('input', (e) => { document.getElementById('eco').textContent = e.target.value.toUpperCase(); });
              setTimeout(() => { document.getElementById('tempo').textContent = 'passou 1 s'; }, 1000);
              document.getElementById('link').onclick = () => { document.getElementById('link').textContent = 'aberto'; };
              document.getElementById('ir').onclick = () => { location.href = '/outra.html'; };
            </script></body></html>"#;
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html));
        // enquanto o script externo não chega, aparece a versão sem scripts
        assert!(page_text(&s).contains("sem js"), "{}", page_text(&s));
        let rs = s.take_net_request().expect("pede o script antes da imagem");
        assert_eq!((rs.mode, rs.url.as_str()), (np::MODE_SCRIPT, "http://site.test/lib.js"));
        let d = done(rs.id, 200, 0, 30, "");
        assert!(s.net_wants_script(&d) && !s.net_wants_body(&d) && !s.net_wants_image(&d));
        s.net_done(&d, Some(b"var LIB = { versao: '1.2' };"));
        assert!(page_text(&s).contains("com js 1.2"), "{}", page_text(&s));
        assert_eq!(s.browser.tab().title(), "Depois");
        let ri = s.take_net_request().expect("agora a imagem");
        assert_eq!(ri.mode, np::MODE_IMAGE);
        s.net_done(&done(ri.id, 404, 0, 0, ""), None);
        s.render();

        // botão com ouvinte
        let b = kind_rect(&s, html::FieldKind::Button, 0);
        tap(&mut s, b);
        assert!(page_text(&s).contains("\n1\n") || page_text(&s).lines().any(|l| l.trim() == "1"), "{}", page_text(&s));
        let b = kind_rect(&s, html::FieldKind::Button, 0);
        tap(&mut s, b);
        assert!(s.toast_text().is_some_and(|t| t.contains("dois cliques")), "{:?}", s.toast_text());

        // digitar dispara `input`; o redesenho vem no próximo quadro
        let q = kind_rect(&s, html::FieldKind::Text, 0);
        tap(&mut s, q);
        typed(&mut s, "abc");
        for _ in 0..3 { s.update(0.1); }
        assert!(page_text(&s).contains("ABC"), "{}", page_text(&s));
        assert_eq!(s.browser.tab().vals[1], "abc", "o texto digitado continua no campo depois do redesenho");
        assert_eq!(s.browser.tab().focus, Some(1));

        // timer de 1 s
        assert!(page_text(&s).contains("esperando"));
        for _ in 0..12 { s.update(0.1); }
        assert!(page_text(&s).contains("passou 1 s"), "{}", page_text(&s));

        // elemento com onclick vira link fer-js:N
        s.render();
        let id = { let Load::Page { doc, .. } = &s.browser.tab().load else { panic!() }; doc.links.iter().position(|l| l.starts_with("fer-js:")).unwrap() as u16 + 1 };
        let r = s.browser.tab().hits.borrow().iter().find(|(_, i)| *i == id).map(|(r, _)| *r).expect("link desenhado");
        tap(&mut s, r);
        assert!(page_text(&s).contains("aberto"), "{}", page_text(&s));

        // script que navega
        s.render();
        let b = kind_rect(&s, html::FieldKind::Button, 1);
        tap(&mut s, b);
        let rn = s.take_net_request().expect("navegou");
        assert_eq!((rn.mode, rn.url.as_str()), (np::MODE_PAGE, "http://site.test/outra.html"));
        assert!(s.browser.tab().js.is_none());
    }

    #[test]
    fn c3183_typing_shows_each_letter_at_once_and_tells_the_page_once_per_pause() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://site.test/busca.html");
        let r = s.take_net_request().unwrap();
        let html = br#"<html><body><input id="q"><p id="c">0</p><script>
              let n = 0;
              document.getElementById('q').addEventListener('input', (e) => { n++; document.getElementById('c').textContent = n + ':' + e.target.value; });
            </script></body></html>"#;
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html));
        s.render();
        let q = kind_rect(&s, html::FieldKind::Text, 0);
        tap(&mut s, q);
        // dez letras seguidas (o teclado de toque manda uma por toque): o campo mostra todas, o script ainda nada
        typed(&mut s, "fer os rap");
        assert_eq!(s.browser.tab().vals[0], "fer os rap");
        assert!(page_text(&s).lines().any(|l| l.trim() == "0"), "{}", page_text(&s));
        // a digitação pausou: um único `input`, com o texto inteiro
        for _ in 0..4 { s.update(0.1); }
        assert!(page_text(&s).contains("1:fer os rap"), "{}", page_text(&s));
        // digitando sem parar, o script recebe no máximo a cada 0,5 s
        for c in "ido demais".chars() { s.key(Key::Char(c)); s.update(0.06); }
        assert!(page_text(&s).contains("2:fer os rapido d") || page_text(&s).contains("2:fer os rapido de"), "{}", page_text(&s));
        // Enter manda o que faltava antes de enviar
        s.key(Key::Backspace);
        s.key(Key::Enter);
        for _ in 0..2 { s.update(0.05); }
        assert!(page_text(&s).contains(":fer os rapido demai"), "{}", page_text(&s));
    }

    #[test]
    fn forms_with_submit_handlers_and_failed_scripts() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "https://busca.test/");
        let r = s.take_net_request().unwrap();
        let html = br#"<body><form id="f" action="/s"><input name="q" id="q"><input type="submit" value="Buscar"></form><p id="msg">ok</p>
            <script src="https://cdn.test/quebrado.js"></script>
            <script>
              localStorage.setItem('visitas', String(Number(localStorage.getItem('visitas') || 0) + 1));
              document.getElementById('msg').textContent = 'visitas: ' + localStorage.getItem('visitas');
              document.getElementById('f').addEventListener('submit', (e) => { if (document.getElementById('q').value.length < 3) { e.preventDefault(); document.getElementById('msg').textContent = 'curto demais'; } });
            </script></body>"#;
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html));
        let rs = s.take_net_request().unwrap();
        assert_eq!(rs.mode, np::MODE_SCRIPT);
        // script externo falhou: a página segue sem ele
        s.net_done(&done(rs.id, 404, 0, 0, ""), None);
        assert!(page_text(&s).contains("visitas: 1"), "{}", page_text(&s));
        s.render();
        let q = kind_rect(&s, html::FieldKind::Text, 0);
        tap(&mut s, q);
        typed(&mut s, "ab");
        s.key(Key::Enter);
        assert!(s.take_net_request().is_none(), "o script cancelou o envio");
        assert!(page_text(&s).contains("curto demais"), "{}", page_text(&s));
        typed(&mut s, "c");
        s.render();
        let b = kind_rect(&s, html::FieldKind::Submit, 0);
        tap(&mut s, b);
        let rn = s.take_net_request().expect("enviou");
        assert_eq!(rn.url, "https://busca.test/s?q=abc");
        // de volta: o localStorage da origem continua
        s.net_done(&done(rn.id, 200, 0, 5, ""), Some(b"<p>r</p>"));
        s.key(Key::Escape);
        s.browser.back();
        s.browser.ensure_loaded();
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html));
        let rs = s.take_net_request().unwrap();
        s.net_done(&done(rs.id, 0, np::E_DNS, 0, ""), None);
        assert!(page_text(&s).contains("visitas: 2"), "{}", page_text(&s));
    }

    #[test]
    fn a_script_that_hides_the_whole_page_falls_back_to_the_static_version() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://x.test/");
        let r = s.take_net_request().unwrap();
        let mut html = String::from("<html><head><style>.js .conteudo{display:none}</style><script>document.documentElement.className = 'js';</script></head><body><div class=conteudo>");
        for i in 0..80 { html.push_str(&format!("<p>Parágrafo {i} de um artigo longo com bastante texto para ler.</p>")); }
        html.push_str("</div></body></html>");
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html.as_bytes()));
        assert!(page_text(&s).contains("Parágrafo 79"), "{}", page_text(&s));
        assert!(s.browser.tab().js.is_none());
    }

    /// C31: `<script type="module">` baixa o que importa pela rede da página e muda o DOM.
    #[test]
    fn c31_modulos_es_baixam_pela_rede_e_rodam() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://m.test/p.html");
        let r = s.take_net_request().unwrap();
        // a mesma página do `tools/qemu/test-net.py --modulos`
        let html = br##"<html><head><title>Modulos</title></head><body><h1 id=t>esperando</h1><script>const _ce = console.error; console.error = function (m) { fetch('/console?' + encodeURIComponent(String(m))); };</script><script nomodule>fetch('/nomodule-nao-devia')</script><script type=module src=app.js></script><script type=module>import { fat } from './lib.js'; import { marca } from './app.js'; const dv = new DataView(new ArrayBuffer(4)); dv.setUint16(0, 513); const r = [String(fat(25n)), new Intl.NumberFormat('pt-BR').format(1234.5), dv.getUint8(1), marca].join('_'); document.getElementById('t').textContent = 'MODULOS ' + r; fetch('/fim?' + encodeURIComponent(r));</script></body></html>"##;
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html));
        let files: [(&str, &str); 3] = [("http://m.test/app.js", "import { dobro } from './dep.js'; export const marca = dobro(21);"), ("http://m.test/dep.js", "export const dobro = (x) => x * 2;"), ("http://m.test/lib.js", "export function fat(n) { return n <= 1n ? 1n : n * fat(n - 1n); }")];
        for _ in 0..10 {
            let reqs: Vec<_> = core::iter::from_fn(|| s.take_net_request()).collect();
            if reqs.is_empty() { for _ in 0..5 { s.update(0.05); } if s.take_net_request().is_none() { break; } }
            for q in reqs {
                let url = netcore::FetchSpec::decode(&q.url).map(|f| f.url).unwrap_or_default();
                let body = files.iter().find(|(u, _)| *u == url).map(|x| x.1).unwrap_or("");
                s.net_done(&done(q.id, if body.is_empty() { 404 } else { 200 }, 0, body.len() as u32, "text/javascript"), Some(body.as_bytes()));
                for _ in 0..3 { s.update(0.05); }
            }
        }
        for _ in 0..10 { s.update(0.05); }
        let log = s.browser.tab().js.as_ref().map(|j| j.log.join(" | ")).unwrap_or_default();
        assert!(page_text(&s).contains("MODULOS 15511210043330985984000000_1.234,5_1_42"), "{} / console: {log}", page_text(&s));
    }

    #[test]
    fn fetch_and_xhr_from_a_page_go_to_the_network_service_and_update_the_page() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "https://app.test/");
        let r = s.take_net_request().unwrap();
        let html = br#"<body><p id="s">carregando</p><ul id="l"></ul><script>
            fetch('/api/lista').then(r => r.json()).then(d => { document.getElementById('s').textContent = d.length + ' itens';
              for (const x of d) { const li = document.createElement('li'); li.textContent = x; document.getElementById('l').appendChild(li); } });
            const x = new XMLHttpRequest(); x.open('POST', '/api/log'); x.setRequestHeader('Content-Type', 'application/json');
            x.onload = () => { document.title = 'log ' + x.status; }; x.send('{"evento":"abriu"}');
            fetch('https://fora.test/x').catch(e => { document.getElementById('s').dataset.erro = e.message; });
        </script></body>"#;
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html));
        let reqs: Vec<_> = core::iter::from_fn(|| s.take_net_request()).collect();
        assert_eq!(reqs.len(), 3, "os três saem juntos");
        assert!(reqs.iter().all(|q| q.mode == np::MODE_FETCH));
        let spec = |q: &NetRequest| netcore::FetchSpec::decode(&q.url).unwrap();
        assert_eq!((spec(&reqs[0]).method.as_str(), spec(&reqs[0]).url.as_str()), ("GET", "https://app.test/api/lista"));
        assert_eq!((spec(&reqs[1]).method.as_str(), spec(&reqs[1]).content_type.as_str()), ("POST", "application/json"));
        assert_eq!(reqs[1].body, br#"{"evento":"abriu"}"#);
        let d = done(reqs[0].id, 200, 0, 20, "application/json");
        assert!(s.net_wants_fetch(&d));
        assert_eq!(s.net_body_cap(&d), Some(netcore::MAX_FETCH_BODY));
        s.net_done(&d, Some("[\"maçã\",\"uva\"]".as_bytes()));
        for _ in 0..20 { s.update(0.05); }
        assert!(page_text(&s).contains("2 itens") && page_text(&s).contains("uva"), "{}", page_text(&s));
        s.net_done(&done(reqs[1].id, 204, 0, 0, ""), Some(b""));
        for _ in 0..10 { s.update(0.05); }
        assert_eq!(s.browser.tab().title(), "log 204");
        // falha de rede: a promessa é rejeitada
        s.net_done(&done(reqs[2].id, 0, np::E_DNS, 0, ""), None);
        assert!(s.browser.fetch_map.is_empty() && s.browser.inflight.is_empty());
        let Some(js) = s.browser.tab().js.as_ref() else { panic!() };
        assert_eq!(js.page.requests_pending(), 0);
    }

    #[test]
    fn errors_downloads_and_plain_text_have_their_own_pages() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://h.x/falha");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 0, np::E_DNS, 0, ""), None);
        assert!(matches!(s.browser.tab().load, Load::Err { code: np::E_DNS, .. }));
        s.render();
        go_to(&mut s, "http://h.x/404");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 404, 0, 0, ""), None);
        assert!(matches!(s.browser.tab().load, Load::Err { code: 0, status: 404 }));
        s.render();
        go_to(&mut s, "http://h.x/arq.zip");
        let r = s.take_net_request().unwrap();
        let d = done(r.id, 200, 0, 3000, "arq.zip");
        assert!(!s.net_wants_body(&d), "download nao le o arquivo para a memoria");
        s.net_done(&d, None);
        assert!(matches!(&s.browser.tab().load, Load::Saved { name, size: 3000, trunc: false } if name == "arq.zip"));
        s.render();
        go_to(&mut s, "http://h.x/t.txt");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, np::E_TRUNCATED, 5, ""), Some(b"abc\ndef"));
        match &s.browser.tab().load { Load::Page { doc, cut, .. } => { assert_eq!(doc.blocks.len(), 2); assert!(*cut); } _ => panic!() }
        s.render();
    }

    /// C3.104: página grande (≈1,5 MB, como um artigo longo) abre inteira, sem o aviso de "cortado", e o fim aparece
    /// quando se rola até lá; quebrar e desenhar não pode travar a tela.
    #[test]
    fn a_huge_page_opens_whole_and_its_end_is_reachable() {
        let mut s = open();
        ready(&mut s);
        let mut page = String::from("<html><body>");
        for i in 0..5000 { page.push_str(&format!("<h2>Seção {i}</h2><p>Texto da seção {i} com <a href='/p{i}'>link</a> e {}</p>", "palavra ".repeat(25))); }
        page.push_str("<p>FIM DO ARTIGO</p></body></html>");
        assert!(page.len() > 1_000_000);
        let t0 = std::time::Instant::now();
        page_with(&mut s, "http://h.x/longo", &page);
        let first = t0.elapsed().as_millis();
        match &s.browser.tab().load { Load::Page { doc, cut, .. } => { assert!(!*cut && !doc.cut); assert_eq!(doc.links.len(), 5000); } _ => panic!() }
        // C3.124: o layout de uma página deste tamanho anda em fatias; cada quadro faz um pedaço (e o toque é lido entre eles)
        let (mut frames, mut worst) = (1u32, 0u128);
        while !s.browser.tab().wrap.borrow().as_ref().unwrap().complete {
            s.update(1.0 / 60.0);
            let tf = std::time::Instant::now();
            s.render();
            worst = worst.max(tf.elapsed().as_millis());
            frames += 1;
            assert!(frames < 5000);
        }
        std::println!("layout em {frames} quadros, o mais lento {worst} ms");
        let n = s.browser.tab().wrap.borrow().as_ref().unwrap().lines.len();
        assert!(n > 20_000, "{n} linhas");
        s.browser.tabs[s.browser.cur].scroll = f32::MAX;
        let t1 = std::time::Instant::now();
        s.render();
        let again = t1.elapsed().as_millis();
        let c = s.browser.tab().wrap.borrow();
        let last: Vec<&str> = c.as_ref().unwrap().lines.iter().rev().take(2).flat_map(|l| l.pieces.iter()).map(|p| p.text.as_str()).collect();
        assert!(last.contains(&"ARTIGO"), "{last:?}");
        std::println!("página de {} KB: {n} linhas; abrir+quebrar+desenhar {first} ms, redesenhar no fim {again} ms", page.len() / 1024);
        assert!(again < 200, "redesenho lento: {again} ms");
    }

    /// Abre `url`, entrega `html` e desenha, para que as áreas dos links existam.
    fn page_with(s: &mut Shell, url: &str, html: &str) {
        go_to(s, url);
        let r = s.take_net_request().expect("pedido");
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html.as_bytes()));
        s.render();
    }
    fn link_rect(s: &Shell, n: usize) -> Rect { s.browser.tab().hits.borrow()[n].0 }

    /// C23: palavras na barra vão para a busca, e a página de resultados chega e aparece.
    #[test]
    fn c23_palavras_na_barra_viram_busca_e_o_resultado_aparece() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "receita de bolo");
        let r = s.take_net_request().expect("a busca sai para a rede");
        assert_eq!(r.url, "https://html.duckduckgo.com/html/?q=receita+de+bolo");
        let html = "<html><body><div class=result><a class=result__a href='https://bolo.example/receita'>Bolo de cenoura</a><p>Receita fácil</p></div></body></html>";
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html.as_bytes()));
        s.render();
        match &s.browser.tab().load { Load::Page { doc, .. } => assert!(doc.blocks.iter().flat_map(|b| b.runs.iter()).any(|r| r.text.contains("Bolo de cenoura")), "resultado na página"), _ => panic!("não carregou") }
    }

    /// C23: depois de um redirecionamento a aba fica no endereço final, e os links relativos partem dele.
    #[test]
    fn c23_redirecionamento_troca_o_endereco_da_aba_e_a_base_dos_links() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "https://exemplo.com/");
        let r = s.take_net_request().unwrap();
        s.net_final_url(r.id, "https://www.exemplo.com.br/inicio/");
        let html = "<a href='pagina2.html'>seguinte</a>";
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html.as_bytes()));
        s.render();
        assert_eq!(s.browser.tab().url, "https://www.exemplo.com.br/inicio/");
        let lr = link_rect(&s, 0);
        s.pointer_down(lr.cx(), lr.cy()); s.pointer_up(lr.cx(), lr.cy());
        assert_eq!(s.take_net_request().unwrap().url, "https://www.exemplo.com.br/inicio/pagina2.html");
    }

    /// C23: `meta refresh` leva à página nova (o do `<noscript>` não: o Fer roda JavaScript).
    #[test]
    fn c23_meta_refresh_navega_e_o_do_noscript_nao() {
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "https://a.com/", "<html><head><meta http-equiv=refresh content='1;url=/novo'></head><body>espere</body></html>");
        for _ in 0..30 { s.update(1.0 / 60.0); }
        assert!(s.take_net_request().is_none(), "ainda não deu 1 s");
        for _ in 0..40 { s.update(1.0 / 60.0); }
        assert_eq!(s.take_net_request().map(|r| r.url).as_deref(), Some("https://a.com/novo"));
        page_with(&mut s, "https://b.com/", "<html><head><noscript><meta content='0;url=/sem-js' http-equiv=refresh></noscript></head><body>x</body></html>");
        for _ in 0..120 { s.update(1.0 / 60.0); }
        assert!(s.take_net_request().is_none());
    }

    /// C3.193: com o motor de CSS, a página aparece com as caixas e as cores dela, os links e campos continuam
    /// funcionando, e a folha externa é baixada e aplicada.
    #[test]
    fn c3193_css_engine_draws_boxes_follows_links_types_in_fields_and_loads_external_css() {
        let mut s = open_sized(1024, 768);
        s.set_css_engine(true);
        ready(&mut s);
        let html = "<html><head><link rel=stylesheet href=/s.css><style>body{margin:0} header{background:#1a73e8;height:80px;display:flex;align-items:center;padding:0 20px}\
            header a{color:#fff;font-size:20px;text-decoration:none} .card{margin:20px;padding:20px;border:2px solid #ff0000;border-radius:10px}</style></head>\
            <body><header><a href='/inicio'>Inicio</a></header><div class=card><form action=/busca><input name=q placeholder=Buscar></form></div><p class=x>rodape</p></body></html>";
        page_with(&mut s, "http://site.x/", html);
        // a folha externa foi pedida como texto
        let r = s.take_net_request().expect("folha externa");
        assert_eq!((r.mode, r.url.as_str()), (np::MODE_SCRIPT, "http://site.x/s.css"));
        s.render();
        let l = lay(&s);
        let px = |s: &Shell, x: f32, y: f32| s.cv.px[y as usize * s.cv.w + x as usize] & 0xffffff;
        assert_eq!(px(&s, l.page.x + 5.0, l.page.y + 5.0), 0x1a73e8, "o cabeçalho azul do CSS da página");
        // link no cabeçalho: área de toque aponta para o link do Doc
        let hit = s.browser.tab().hits.borrow().iter().find(|h| h.0.y < l.page.y + 80.0 * s.u * 2.0).map(|h| h.0).expect("link do cabeçalho");
        // campo: toque, digita, e o valor vai para o Doc
        let f = s.browser.tab().fhits.borrow().first().map(|h| h.0).expect("campo da busca");
        tap(&mut s, f);
        typed(&mut s, "fer");
        assert_eq!(s.browser.tab().vals[0], "fer");
        s.key(Key::Enter);
        let q = s.take_net_request().expect("envio do formulario");
        assert_eq!(q.url, "http://site.x/busca?q=fer");
        // volta e testa o link
        s.net_done(&done(q.id, 200, 0, html.len() as u32, ""), Some(html.as_bytes()));
        let _ = s.take_net_request();
        s.render();
        let hit2 = s.browser.tab().hits.borrow().first().map(|h| h.0).unwrap_or(hit);
        tap(&mut s, hit2);
        assert_eq!(s.take_net_request().map(|r| r.url), Some(String::from("http://site.x/inicio")));
    }

    #[test]
    fn c3195_css_background_images_are_fetched_tiled_and_data_urls_decode_locally() {
        let mut s = open_sized(1024, 768);
        s.set_css_engine(true);
        ready(&mut s);
        let b64 = |b: &[u8]| -> String {
            const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut o = String::new();
            for c in b.chunks(3) {
                let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
                for k in 0..4 { o.push(if k <= c.len() { T[(n >> (18 - 6 * k) & 63) as usize] as char } else { '=' }); }
            }
            o
        };
        let green = png_bytes(4, 4, [0, 200, 0]);
        let html = alloc::format!("<body style='margin:0'><div class=t style='height:60px;background:url(/azul.png) repeat-x'></div>\
            <div style='height:40px;background-image:url(data:image/png;base64,{})'></div></body>", b64(&green));
        page_with(&mut s, "http://site.x/", &html);
        s.render();
        // a imagem de fundo entrou na fila e foi pedida como imagem
        s.update(0.05);
        let q = s.take_net_request().expect("pedido da imagem de fundo");
        assert_eq!((q.mode, q.url.as_str()), (np::MODE_IMAGE, "http://site.x/azul.png"));
        let blue = png_bytes(10, 20, [0, 0, 220]);
        s.net_done(&done(q.id, 200, 0, blue.len() as u32, ""), Some(&blue));
        assert!(s.browser.tab().extra.borrow().iter().all(|e| matches!(e.1, ImgState::Ready(_))), "a de rede e a data: prontas");
        s.update(0.2); s.update(0.2);
        s.render();
        let l = lay(&s);
        let sc = l.page.w / (l.page.w / s.u).clamp(360.0, 1440.0);
        let px = |s: &Shell, x: f32, y: f32| s.cv.px[y as usize * s.cv.w + x as usize] & 0xffffff;
        // repeat-x: azul na faixa de 20 px de cima em toda a largura, branco embaixo dela
        assert_eq!(px(&s, l.page.x + 3.0, l.page.y + 5.0 * sc), 0x0000dc);
        assert_eq!(px(&s, l.page.x + l.page.w - 4.0, l.page.y + 5.0 * sc), 0x0000dc, "repetida até a direita");
        assert_eq!(px(&s, l.page.x + 3.0, l.page.y + 40.0 * sc), 0xffffff, "sem repetir para baixo");
        // a data: (4x4 repetida nos dois sentidos) cobre a segunda caixa
        assert_eq!(px(&s, l.page.x + 30.0 * sc, l.page.y + 80.0 * sc), 0x00c800);
    }

    #[test]
    fn c3193_external_stylesheet_arriving_restyles_the_page() {
        let mut s = open_sized(1024, 768);
        s.set_css_engine(true);
        ready(&mut s);
        page_with(&mut s, "http://site.x/", "<link rel=stylesheet href=a.css><body style='margin:0'><div class=box>oi</div></body>");
        let r = s.take_net_request().expect("folha");
        let l = lay(&s);
        let px = |s: &Shell| s.cv.px[(l.page.y + 4.0) as usize * s.cv.w + (l.page.x + 4.0) as usize] & 0xffffff;
        s.render();
        assert_eq!(px(&s), 0xffffff, "sem a folha: fundo branco");
        let css = ".box{background:#00aa00;height:50px}";
        s.net_done(&done(r.id, 200, 0, css.len() as u32, ""), Some(css.as_bytes()));
        s.render();
        assert_eq!(px(&s), 0x00aa00, "a folha chegou: a caixa ficou verde");
        // folha que falhou não trava nada
        page_with(&mut s, "http://site.x/b", "<link rel=stylesheet href=b.css><p>b</p>");
        let r = s.take_net_request().expect("folha b");
        s.net_done(&done(r.id, 404, 0, 0, ""), None);
        s.render();
        assert!(s.browser.tab().css.iter().all(|c| matches!(c.1, webview::CssState::Failed)));
    }

    /// `BROWSER_DUMP=/pasta BROWSER_HTML=pagina.html [BROWSER_CSS=folha.css] cargo test ... c3193_dump`: desenha a página
    /// com o motor de CSS (1800x1200) e grava PPMs (topo e rolada) para olhar.
    #[test]
    fn c3193_dump() {
        let (Ok(dir), Ok(hp)) = (std::env::var("BROWSER_DUMP"), std::env::var("BROWSER_HTML")) else { return };
        let html = std::fs::read(&hp).unwrap();
        let mut s = open_sized(1800, 1200);
        s.set_css_engine(true);
        ready(&mut s);
        go_to(&mut s, "http://site.x/");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(&html));
        s.render();
        let css: Vec<u8> = std::env::var("BROWSER_CSS").ok().map(|p| std::fs::read(p).unwrap()).unwrap_or_default();
        // C3.195: BROWSER_IMGS = pasta com as imagens (pelo nome do arquivo no endereço)
        let imgs = std::env::var("BROWSER_IMGS").ok();
        for _ in 0..6 {
            while let Some(r) = s.take_net_request() {
                let img = imgs.as_ref().filter(|_| r.mode == np::MODE_IMAGE).and_then(|d| std::fs::read(std::format!("{d}/{}", r.url.rsplit('/').next().unwrap_or(""))).ok());
                if r.mode == np::MODE_SCRIPT { s.net_done(&done(r.id, 200, 0, css.len() as u32, ""), Some(&css)); }
                else if let Some(b) = img { s.net_done(&done(r.id, 200, 0, b.len() as u32, ""), Some(&b)); }
                else { s.net_done(&done(r.id, 404, 0, 0, ""), None); }
            }
            s.update(0.2);
            s.render();
        }
        let t0 = std::time::Instant::now();
        s.render();
        std::println!("render: {:?}, itens: {}", t0.elapsed(), s.browser.tab().web.borrow().as_ref().map_or(0, |w| w.items_len()));
        for k in 0..3 {
            let mut out = std::format!("P6\n{} {}\n255\n", s.cv.w, s.cv.h).into_bytes();
            for p in &s.cv.px { out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
            std::fs::write(std::format!("{dir}/pagina{k}.ppm"), out).unwrap();
            s.browser.tabs[s.browser.cur].scroll += 900.0;
            s.render();
        }
    }

    /// C3.193: página com scripts desenhada pelo motor: o botão do script responde ao toque e o DOM novo aparece.
    #[test]
    fn c3193_engine_draws_the_script_dom_and_script_buttons_work() {
        let mut s = open_sized(1024, 768);
        s.set_css_engine(true);
        ready(&mut s);
        go_to(&mut s, "http://app.test/");
        let r = s.take_net_request().unwrap();
        let html = br#"<style>body{margin:0} #msg{background:#ffeeaa;padding:10px} button{background:#3366ff;color:#fff;border:0;padding:8px 16px;border-radius:6px}</style>
            <body><p id="msg">antes</p><button type="button" id="b">Mudar</button>
            <script>document.getElementById('b').addEventListener('click', () => { document.getElementById('msg').textContent = 'depois do toque'; });</script></body>"#;
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html));
        s.render();
        let has = |s: &Shell, t: &str| s.browser.tab().web.borrow().as_ref().is_some_and(|w| w.page_has_text(t));
        assert!(has(&s, "antes"));
        let b = kind_rect(&s, html::FieldKind::Button, 0);
        tap(&mut s, b);
        for _ in 0..30 { s.update(0.05); s.render(); }
        assert!(page_text(&s).contains("depois do toque"), "o script rodou: {}", page_text(&s));
        assert!(has(&s, "depois do toque"), "o motor desenhou o DOM novo");
    }

    #[test]
    fn c3193_engine_off_keeps_the_old_drawing() {
        let mut s = open_sized(1024, 768);
        ready(&mut s);
        page_with(&mut s, "http://site.x/", "<link rel=stylesheet href=a.css><p>texto</p>");
        assert!(s.take_net_request().is_none(), "desligado: nem pede a folha");
        assert!(s.browser.tab().web.borrow().is_none());
    }

    #[test]
    fn tapping_a_link_resolves_it_against_the_page_and_navigates() {
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "http://h.x/dir/a.html", "<p>ir <a href='b.html'>relativo</a> <a href='/raiz?x=1'>raiz</a> <a href='http://o.y/z'>fora</a> <a href='#topo'>ancora</a> <a href='javascript:x()'>js</a></p>");
        assert_eq!(s.browser.tab().hits.borrow().len(), 3, "so os 3 links reais tem area clicavel");
        let r = link_rect(&s, 0);
        s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy()); s.render();
        let q = s.take_net_request().expect("o toque pediu a pagina");
        assert_eq!(q.url, "http://h.x/dir/b.html");
        assert_eq!(s.browser.tab().url, "http://h.x/dir/b.html");
        assert!(s.browser.can_back(), "entrou no historico");
        s.net_done(&done(q.id, 200, 0, 5, ""), Some(b"<p>b</p>"));
        s.key(Key::Backspace); // voltar
        let q = s.take_net_request().expect("voltou e recarregou");
        assert_eq!(q.url, "http://h.x/dir/a.html");
        s.net_done(&done(q.id, 200, 0, 5, ""), Some(b"<p>ir <a href='/raiz?x=1'>raiz</a></p>"));
        s.render();
        let r = link_rect(&s, 0);
        s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy());
        assert_eq!(s.take_net_request().unwrap().url, "http://h.x/raiz?x=1");
    }

    #[test]
    fn a_link_never_downgrades_https_and_taps_elsewhere_do_nothing() {
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "https://seguro.x/", "<p><a href='http://inseguro.x/'>baixa</a></p><p>texto sem link</p>");
        let r = link_rect(&s, 0);
        s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy()); s.render();
        assert!(s.take_net_request().is_none(), "https -> http recusado");
        assert_eq!(s.browser.tab().url, "https://seguro.x/");
        let body = s.browser.tab().hits.borrow()[0].0;
        s.pointer_down(body.cx(), body.y + 80.0 * s.u); s.pointer_up(body.cx(), body.y + 80.0 * s.u);
        assert!(s.take_net_request().is_none());
        assert!(matches!(s.browser.tab().load, Load::Page { .. }));
    }

    #[test]
    fn links_scroll_with_the_page_and_the_layout_follows_the_window_width() {
        let mut s = open();
        ready(&mut s);
        let mut html = String::new();
        for i in 0..80 { html.push_str(&format!("<p>linha {i} <a href='/p{i}'>l{i}</a></p>")); }
        page_with(&mut s, "http://h.x/", &html);
        let first = link_rect(&s, 0);
        for _ in 0..4 { s.key(Key::Down); }
        s.render();
        let after = s.browser.tab().hits.borrow();
        assert!(after[0].0.y < first.y || after[0].1 != 1, "rolou: o primeiro link saiu do lugar");
        let (total, shown) = s.browser.tab().metrics.get();
        assert!(total > shown && shown > 100.0);
    }

    const FORM: &str = "<form action='/search' method=get><input type=hidden name=hl value=pt-BR><input name=q size=24 placeholder='Buscar'><input type=submit name=go value='Pesquisar'></form><p>fora</p>";
    fn tap_rect(s: &mut Shell, r: Rect) { s.pointer_down(r.cx(), r.cy()); s.pointer_up(r.cx(), r.cy()); s.render(); }
    fn field_rect(s: &Shell, i: usize) -> Rect { s.browser.tab().fhits.borrow().iter().find(|(_, f)| *f == i).unwrap_or_else(|| panic!("campo {i} sem area; hits={:?} url={}", s.browser.tab().fhits.borrow().len(), s.browser.tab().url)).0 }

    #[test]
    fn typing_in_a_search_field_and_pressing_enter_submits_a_get_request() {
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "http://h.x/dir/a.html", FORM);
        assert_eq!(s.browser.tab().fhits.borrow().len(), 2);
        // sem foco, as teclas nao digitam no campo (e sim na barra de endereco)
        let r = field_rect(&s, 0);
        tap_rect(&mut s, r);
        assert_eq!(s.browser.tab().focus, Some(0));
        typed(&mut s, "ola mundo & cia");
        s.key(Key::Backspace);
        assert_eq!(s.browser.tab().vals[0], "ola mundo & ci");
        assert!(!s.browser.editing, "digitou no campo, nao na barra de endereco");
        s.render();
        s.key(Key::Enter);
        let q = s.take_net_request().expect("o envio pediu a pagina");
        assert_eq!(q.url, "http://h.x/search?hl=pt-BR&q=ola+mundo+%26+ci", "campo hidden + texto codificado; sem o botao (Enter nao o clicou)");
        assert_eq!(s.browser.tab().url, q.url);
    }

    #[test]
    fn clicking_the_button_adds_its_name_and_value_and_post_is_refused_with_a_notice() {
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "https://h.x/a", FORM);
        let r = field_rect(&s, 0);
        tap_rect(&mut s, r);
        typed(&mut s, "x");
        let r = field_rect(&s, 1);
        tap_rect(&mut s, r);
        assert_eq!(s.take_net_request().unwrap().url, "https://h.x/search?hl=pt-BR&q=x&go=Pesquisar");
        // POST: nao envia
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "http://h.x/", "<form method=post action=/p><input name=q><input type=submit></form>");
        let r = field_rect(&s, 1);
        tap_rect(&mut s, r);
        assert!(s.take_net_request().is_none());
        assert!(s.browser.tab().notice.is_some_and(|n| n.contains("POST")));
        assert_eq!(s.browser.tab().url, "http://h.x/");
    }

    #[test]
    fn tapping_elsewhere_or_escape_drops_the_focus_and_empty_action_reuses_the_page_path() {
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "http://h.x/p/q.html?velho=1#x", "<form><input name=a></form><p>fora</p>");
        let r = field_rect(&s, 0);
        tap_rect(&mut s, r);
        typed(&mut s, "ç");
        s.key(Key::Escape);
        assert_eq!(s.browser.tab().focus, None);
        tap_rect(&mut s, r);
        s.pointer_down(r.cx(), r.y + 200.0 * s.u); s.pointer_up(r.cx(), r.y + 200.0 * s.u);
        assert_eq!(s.browser.tab().focus, None);
        tap_rect(&mut s, r);
        s.key(Key::Enter);
        assert_eq!(s.take_net_request().unwrap().url, "http://h.x/p/q.html?a=%C3%A7", "a query antiga some; acento em UTF-8");
    }

    fn png_bytes(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        { let mut e = png::Encoder::new(&mut out, w, h); e.set_color(png::ColorType::Rgb); e.set_depth(png::BitDepth::Eight);
          e.write_header().unwrap().write_image_data(&rgb.iter().cycle().take((w * h * 3) as usize).cloned().collect::<Vec<u8>>()).unwrap(); }
        out
    }
    fn img_state(s: &Shell, i: usize) -> &'static str { match &s.browser.tab().imgs[i] { ImgState::Pending => "pendente", ImgState::Wait(_) => "esperando", ImgState::Ready(_) => "pronta", ImgState::Failed => "falhou" } }

    fn big_flex_page(n: usize) -> String {
        let mut h = String::from("<h1>Titulo</h1>");
        for i in 0..n {
            h.push_str(&format!("<p>paragrafo {i} com bastante texto para quebrar em varias linhas numa coluna estreita do navegador do Fer</p>"));
            if i % 7 == 3 {
                h.push_str("<div style='display:flex; justify-content:space-between; gap:8px'><div style='width:120px'>um dois tres quatro</div><div>cinco seis sete oito nove dez</div><div style='width:90px'>onze</div></div>");
            }
        }
        h
    }

    #[test]
    fn c3124_layout_in_slices_is_identical_to_the_one_shot_layout() {
        let doc = netcore::html::parse(big_flex_page(60).as_bytes());
        assert!(doc.boxes.iter().any(|b| b.flex_group != 0), "a página tem contêineres flex");
        let mut fonts = Fonts::new();
        let (u, width) = (1.0f32, 520.0f32);
        let whole = wrap_doc(&mut fonts, u, width, &doc, &[]);
        for budget in [1usize, 7, 60, 100_000] {
            let mut w = Wrap::start((0, 0, 0));
            let mut slices = 0;
            while !w.step(&mut fonts, u, width, &doc, &[], budget) {
                slices += 1;
                assert!(w.lines.len() <= whole.len());
                assert!(w.lines[..] == whole[..w.lines.len()], "linhas já mostradas são finais (orçamento {budget}, fatia {slices})");
            }
            assert!(w.lines == whole, "resultado final idêntico com orçamento {budget}");
            assert!((w.total - whole.iter().map(|l| l.flow_top + l.flow_h).sum::<f32>()).abs() < 0.01);
            if budget == 60 { assert!(slices > 5, "página grande vira várias fatias: {slices}"); }
            if budget == 100_000 { assert_eq!(slices, 0, "página que cabe na fatia: um quadro só"); }
        }
    }

    #[test]
    fn c3124_a_big_page_appears_top_down_and_a_new_layout_is_built_behind_the_old_one() {
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "http://h.x/grande.html", &big_flex_page(400));
        // o primeiro quadro mostra só o topo, e a tela continua pedindo quadros até terminar
        let (first_lines, complete) = { let c = s.browser.tab().wrap.borrow(); let w = c.as_ref().unwrap(); (w.lines.len(), w.complete) };
        assert!(!complete && first_lines > 0, "aparece de cima para baixo: {first_lines} linhas no 1o quadro");
        let mut frames = 1;
        while !s.browser.tab().wrap.borrow().as_ref().unwrap().complete {
            s.update(1.0 / 60.0);
            assert!(s.needs_redraw(), "o layout em andamento pede quadro");
            s.render();
            frames += 1;
            assert!(frames < 200);
        }
        assert!(frames >= 3, "página grande em vários quadros: {frames}");
        assert_eq!(s.browser.tab().relayouts.get(), 1);
        // largura muda (ex.: janela/rotação): o layout antigo, completo, fica na tela enquanto o novo é feito por trás
        let old_key = s.browser.tab().wrap.borrow().as_ref().unwrap().key;
        s.browser.tab().wrap.borrow_mut().as_mut().unwrap().key.0 += 1; // simula a troca de largura
        s.render();
        { let c = s.browser.tab().wrap.borrow(); let w = c.as_ref().unwrap(); assert!(w.complete, "a tela nunca fica com layout pela metade"); }
        assert!(s.browser.tab().pending.borrow().is_some(), "o novo está sendo feito por trás");
        while s.browser.tab().pending.borrow().is_some() { s.update(1.0 / 60.0); s.render(); }
        let c = s.browser.tab().wrap.borrow();
        assert_eq!(c.as_ref().unwrap().key, old_key, "trocou pelo novo quando ficou pronto");
        assert!(c.as_ref().unwrap().complete);
    }

    #[test]
    fn c3123_images_arriving_together_cost_one_page_layout_not_one_each() {
        let mut s = open();
        ready(&mut s);
        let html: String = (0..12).map(|i| format!("<p>texto {i} <img src='i{i}.png' alt='x'></p>")).collect();
        page_with(&mut s, "http://h.x/d/a.html", &html);
        s.render();
        let base = s.browser.tab().relayouts.get();
        // as 12 imagens chegam em rajada (o net-svc entrega várias em paralelo), um quadro desenhado depois de cada uma
        let png = png_bytes(40, 20, [0, 128, 255]);
        let mut n = 0;
        while let Some(q) = s.take_net_request() { s.net_done(&done(q.id, 200, 0, png.len() as u32, ""), Some(&png)); s.render(); n += 1; }
        assert_eq!(n, 12);
        assert_eq!(s.browser.tab().relayouts.get(), base, "nenhum layout a cada imagem: o atual é segurado");
        s.update(0.01);
        assert!(s.needs_redraw(), "fica pedindo quadro até aplicar");
        s.update(0.1); s.update(0.1);
        s.render();
        assert_eq!(s.browser.tab().relayouts.get(), base + 1, "um único layout para as 12");
        let c = s.browser.tab().wrap.borrow();
        assert_eq!(c.as_ref().unwrap().key.2, s.browser.tab().img_ver, "o layout final tem todas as imagens");
    }

    #[test]
    fn page_images_are_fetched_in_parallel_decoded_and_failures_fall_back_to_alt_text() {
        let mut s = open();
        ready(&mut s);
        page_with(&mut s, "http://h.x/d/a.html", "<p>a <img src='i.png' width=100 alt='vermelha'> b <img src='/b.png' alt='quebrada'> c <img src='https://o.y/t.png'></p>");
        assert_eq!(s.browser.tab().imgs.len(), 3);
        let q = s.take_net_request().expect("pedido da 1a imagem");
        assert_eq!((q.mode, q.url.as_str()), (np::MODE_IMAGE, "http://h.x/d/i.png"));
        // as outras saem junto (vários pedidos ao mesmo tempo)
        let q2 = s.take_net_request().expect("2a imagem");
        let q3 = s.take_net_request().expect("3a imagem");
        assert!(s.take_net_request().is_none());
        assert_eq!([img_state(&s, 0), img_state(&s, 1), img_state(&s, 2)], ["esperando", "esperando", "esperando"]);
        let png = png_bytes(40, 20, [255, 0, 0]);
        let d = done(q.id, 200, 0, png.len() as u32, "");
        assert!(s.net_wants_image(&d) && !s.net_wants_body(&d));
        s.net_done(&d, Some(&png));
        assert_eq!(img_state(&s, 0), "pronta");
        s.update(0.1); s.update(0.1); // C3.123: o layout por chegada de imagem espera até 150 ms (junta as que chegam juntas)
        s.render();
        // o espaco da imagem no layout: largura do atributo (100) e proporcao 2:1
        { let c = s.browser.tab().wrap.borrow(); let p = c.as_ref().unwrap().lines.iter().flat_map(|l| l.pieces.iter()).find(|p| p.img == 1).unwrap(); assert!((p.w - 100.0 * s.u).abs() < 0.5 && (p.fh - 50.0 * s.u).abs() < 0.5, "{} x {}", p.w, p.fh); }
        let q = q2;
        assert_eq!(q.url, "http://h.x/b.png");
        let d = done(q.id, 200, 0, 5, "");
        s.net_done(&d, Some(b"isto nao e uma imagem"));
        assert_eq!(img_state(&s, 1), "falhou");
        s.update(0.1); s.update(0.1);
        s.render();
        { let c = s.browser.tab().wrap.borrow(); let txt: Vec<&str> = c.as_ref().unwrap().lines.iter().flat_map(|l| l.pieces.iter()).map(|p| p.text.as_str()).collect(); assert!(txt.contains(&"[quebrada]"), "{txt:?}"); }
        // 3a imagem: https (TLS disponivel); resposta 404 -> falha
        let q = q3;
        assert_eq!(q.url, "https://o.y/t.png");
        s.net_done(&done(q.id, 404, 0, 0, ""), Some(b"x"));
        assert_eq!(img_state(&s, 2), "falhou");
        assert!(!s.net_busy());
        // sem TLS: imagens https sao puladas sem pedir
        let mut s = open();
        ready(&mut s);
        s.net_state(2, [10, 0, 2, 15], [1; 6], false);
        page_with(&mut s, "http://h.x/", "<p><img src='https://o.y/t.png'></p>");
        assert!(s.take_net_request().is_none());
        assert_eq!(img_state(&s, 0), "falhou");
    }

    #[test]
    fn images_wait_for_the_network_never_block_a_page_and_stale_answers_are_ignored() {
        let mut s = open();
        page_with_unready(&mut s);
        assert!(s.take_net_request().is_none(), "rede nao pronta: sem pedido de imagem");
        s.net_state(2, [10, 0, 2, 15], [1; 6], true);
        s.key(Key::Char('x')); s.key(Key::Escape);
        let q = s.take_net_request().expect("rede pronta: a imagem sai");
        // o usuario abre outra pagina enquanto a imagem esta em andamento: a pagina sai na hora (há vaga)
        go_to(&mut s, "http://h.x/outra");
        let r = s.take_net_request().expect("a pagina nova não espera a imagem");
        assert_eq!((r.mode, r.url.as_str()), (np::MODE_PAGE, "http://h.x/outra"));
        let png = png_bytes(8, 8, [0, 0, 255]);
        s.net_done(&done(q.id, 200, 0, png.len() as u32, ""), Some(&png));
        // resposta atrasada de um id desconhecido nao quebra nada
        s.net_done(&done(9999, 200, 0, 3, ""), Some(b"abc"));
        s.net_done(&done(r.id, 200, 0, 3, ""), Some(b"<p>oi</p>"));
        assert!(s.browser.tab().imgs.is_empty());
    }

    fn page_with_unready(s: &mut Shell) {
        // pagina carregada (via estado "pronto" breve) e depois a rede some do estado: simula imagens pendentes sem rede
        ready(s);
        go_to(s, "http://h.x/");
        let r = s.take_net_request().unwrap();
        s.browser.net.state = 1;
        s.net_done(&done(r.id, 200, 0, 5, ""), Some(b"<p><img src='/a.png'></p>"));
    }

    #[test]
    fn losing_the_service_fails_the_pending_request_and_blocks_new_ones() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://h.x/");
        let _ = s.take_net_request().unwrap();
        s.net_lost();
        assert!(matches!(s.browser.tab().load, Load::Err { code: np::E_TIMEOUT, .. }));
        assert!(!s.net_busy());
        go_to(&mut s, "http://h.x/outra");
        assert!(matches!(s.browser.tab().load, Load::Err { code: np::E_NO_NIC, .. }));
    }

    #[test]
    fn long_pages_scroll_by_dragging_flinging_the_side_bar_and_keys_and_never_past_the_end() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://h.x/longa");
        let r = s.take_net_request().unwrap();
        let mut html = String::from("<html><body>");
        for i in 0..200 { html.push_str(&format!("<p>Paragrafo numero {i} com algum texto.</p>")); }
        s.net_done(&done(r.id, 200, 0, html.len() as u32, ""), Some(html.as_bytes()));
        s.render();
        let (total, view) = s.browser.tab().metrics.get();
        let max = total - view;
        assert!(max > 1000.0, "{total} {view}");
        let u = s.u;
        // teclas
        s.key(Key::Down);
        assert!((s.browser.tab().scroll - 78.0 * u).abs() < 0.01);
        s.key(Key::Up); s.key(Key::Up);
        assert_eq!(s.browser.tab().scroll, 0.0, "nao passa do topo");
        // arrastar devagar: a página segue o dedo, sem arremesso
        let p = lay(&s).page;
        let (x, y) = (p.cx(), p.cy() + 100.0);
        s.pointer_down(x, y);
        for k in 1..=10 { s.pointer_move(x, y - 20.0 * k as f32); }
        s.pointer_up(x, y - 200.0);
        assert!((s.browser.tab().scroll - 200.0).abs() < 0.5, "{}", s.browser.tab().scroll);
        assert_eq!(s.browser.tab().vel, 0.0);
        assert!(s.browser.tab().focus.is_none(), "arrastar não é toque");
        // deslize rápido: continua rolando depois de soltar e desacelera até parar
        s.pointer_down(x, y);
        for k in 1..=6 { s.update(0.016); s.pointer_move(x, y - 40.0 * k as f32); }
        s.pointer_up(x, y - 240.0);
        let after = s.browser.tab().scroll;
        assert!(s.browser.tab().vel > 500.0, "arremesso {}", s.browser.tab().vel);
        assert!(s.is_animating());
        for _ in 0..240 { s.update(1.0 / 60.0); }
        assert!(s.browser.tab().scroll > after + 100.0, "{} {}", s.browser.tab().scroll, after);
        assert_eq!(s.browser.tab().vel, 0.0, "parou");
        // barra lateral: arrastar o polegar até o fim do trilho = fim da página; tocar no alto do trilho = topo
        s.render();
        let (track, thumb) = scrollbar(p, u, total, view, s.browser.tab().scroll).expect("barra");
        s.pointer_down(thumb.cx(), thumb.cy());
        s.pointer_move(thumb.cx(), track.y + track.h + 50.0);
        s.pointer_up(thumb.cx(), track.y + track.h + 50.0);
        assert!((s.browser.tab().scroll - max).abs() < 0.5, "{} {max}", s.browser.tab().scroll);
        s.render();
        s.pointer_down(track.cx(), track.y + 2.0);
        s.pointer_up(track.cx(), track.y + 2.0);
        assert_eq!(s.browser.tab().scroll, 0.0);
        for _ in 0..1000 { s.key(Key::Char(' ')); }
        assert!((s.browser.tab().scroll - max).abs() < 0.5, "nao passa do fim");
        // outra pagina volta ao topo
        go_to(&mut s, "http://h.x/outra");
        assert_eq!(s.browser.tab().scroll, 0.0);
    }

    #[test]
    fn the_tab_reloads_by_itself_when_the_network_comes_up_or_the_browser_is_opened_again() {
        let mut s = open();
        // sem rede: a página inicial falha
        s.net_state(0, [0; 4], [0; 6], false);
        assert!(matches!(s.browser.tab().load, Load::Err { code: np::E_NO_NIC, .. }));
        // o Wi-Fi conectou: recarrega sozinha
        s.net_state(1, [0; 4], [1; 6], true);
        s.net_state(2, [10, 0, 2, 15], [1; 6], true);
        let r = s.take_net_request().expect("recarregou sozinha");
        assert_eq!(r.url, START_URL);
        s.net_done(&done(r.id, 0, np::E_DNS, 0, ""), None);
        assert!(matches!(s.browser.tab().load, Load::Err { code: np::E_DNS, .. }));
        // sai do navegador e volta: a aba com erro recarrega ao abrir
        s.update(0.016);
        assert!(s.minimize_window(AppId::Web));
        s.update(0.016);
        assert!(s.take_net_request().is_none());
        assert!(s.activate_window(AppId::Web));
        s.update(0.016);
        let r = s.take_net_request().expect("recarregou ao abrir");
        assert_eq!(r.url, START_URL);
        // página carregada não é recarregada à toa (a rolagem fica)
        s.net_done(&done(r.id, 200, 0, 20, ""), Some(b"<p>ok</p>"));
        assert!(s.minimize_window(AppId::Web));
        s.update(0.016);
        assert!(s.activate_window(AppId::Web));
        s.update(0.016);
        assert!(s.take_net_request().is_none());
    }

    #[test]
    fn the_download_menu_item_only_works_on_http_pages() {
        let mut s = open();
        ready(&mut s);
        let m = lay(&s).menu_btn; tap(&mut s, m);
        let it = lay(&s).menu[4]; tap(&mut s, it);
        let r = s.take_net_request().expect("https tambem pode ser baixado");
        assert_eq!((r.mode, r.url.as_str()), (np::MODE_DOWNLOAD, "https://www.google.com.br"));
        s.net_done(&done(r.id, 200, 0, 5, "g.html"), None);
        go_to(&mut s, "fer://sobre");
        let m = lay(&s).menu_btn; tap(&mut s, m);
        let it = lay(&s).menu[4]; tap(&mut s, it);
        assert!(s.take_net_request().is_none(), "pagina interna: baixar desligado");
        go_to(&mut s, "http://h.x/dados.bin");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, 0, 10, "dados.bin"), None);
        let m = lay(&s).menu_btn; tap(&mut s, m);
        let it = lay(&s).menu[4]; tap(&mut s, it);
        let r = s.take_net_request().expect("download pedido");
        assert_eq!((r.mode, r.url.as_str()), (np::MODE_DOWNLOAD, "http://h.x/dados.bin"));
    }

    #[test]
    fn the_network_page_reports_the_real_state() {
        let mut s = open();
        go_to(&mut s, "fer://rede");
        s.render();
        s.net_state(2, [10, 0, 2, 15], [0x52, 0x54, 0, 0x12, 0x34, 0x56], true);
        assert!(s.needs_redraw());
        s.render();
        assert_eq!(s.net_info().ip, [10, 0, 2, 15]);
        assert_eq!(mac(&[0x52, 0x54, 0, 0x12, 0x34, 0x56]), "52:54:00:12:34:56");
    }
    fn track(path: &str, title: &str, secs: f32) -> super::super::music::MusicTrack {
        super::super::music::MusicTrack { artist: "Fer".into(), album: "downloads".into(), title: title.into(), secs, peaks: Vec::new(), path: path.into() }
    }

    #[test]
    fn opening_an_ogg_link_shows_a_player_that_plays_pauses_seeks_and_stops_when_leaving() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://h.x/musica/faixa.ogg");
        let r = s.take_net_request().unwrap();
        assert_eq!(r.mode, np::MODE_PAGE);
        s.net_done(&done(r.id, 200, 0, 40_000, "faixa.ogg"), None);
        // chegou: toca sozinho, sem abrir o app Música
        assert_eq!(s.take_music_open_request().as_deref(), Some("/downloads/faixa.ogg"));
        s.music_opened("/downloads/faixa.ogg", Ok(track("/downloads/faixa.ogg", "Faixa Vorbis", 180.0)));
        assert!(s.music_playing() && s.music_path() == Some("/downloads/faixa.ogg"));
        assert!(!s.music_window_open(), "o player fica no navegador");
        assert_eq!(s.foreground(), Some(AppId::Web));
        s.render();
        let pl = player_lay(lay(&s).page, s.u);
        // pausar e voltar a tocar
        tap(&mut s, pl.play);
        assert!(!s.music_playing());
        tap(&mut s, pl.play);
        assert!(s.music_playing());
        // tocar na forma de onda pula
        let x = pl.bar.x + pl.bar.w * 0.5;
        s.pointer_down(x, pl.bar.cy()); s.pointer_up(x, pl.bar.cy());
        assert!((s.music_pos() - 90.0).abs() < 2.0, "{}", s.music_pos());
        // minimizar mantém tocando; voltar de página para
        for _ in 0..30 { s.update(1.0 / 60.0); }
        assert!(s.music_playing());
        let b = lay(&s).nav[0];
        go_to(&mut s, "http://h.x/outra");
        assert!(!s.music_playing(), "saiu da página do áudio: o som para");
        let _ = b;
        // formato que não toca (Ogg Theora): só o download, sem pedir para tocar
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 0, np::E_DNS, 0, ""), None);
        go_to(&mut s, "http://h.x/a.ogv");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, 0, 9000, "a.ogv"), None);
        assert!(s.take_video_cmd().is_none());
        assert!(s.take_music_open_request().is_none());
        s.render();
    }

    #[test]
    fn audio_tag_in_a_page_becomes_a_link_to_the_player() {
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://h.x/podcast/");
        let r = s.take_net_request().unwrap();
        let page = r#"<html><body><h1>Episódio 1</h1><audio controls><source src="ep1.ogv" type="video/ogg"><source src="ep1.m4a" type="audio/mp4">Sem suporte</audio></body></html>"#;
        let d = done(r.id, 200, 0, page.len() as u32, "");
        assert!(s.net_wants_body(&d));
        s.net_done(&d, Some(page.as_bytes()));
        let Load::Page { doc, .. } = &s.browser.tab().load else { panic!("página") };
        assert_eq!(doc.links, ["ep1.m4a"]);
        s.render();
        // toca no link desenhado: abre o arquivo resolvido contra a página
        let hit = s.browser.tab().hits.borrow().first().map(|h| h.0).expect("link do áudio desenhado");
        tap(&mut s, hit);
        let r = s.take_net_request().unwrap();
        assert_eq!(r.url, "http://h.x/podcast/ep1.m4a");
        s.net_done(&done(r.id, 200, 0, 50_000, "ep1.m4a"), None);
        assert_eq!(s.take_music_open_request().as_deref(), Some("/downloads/ep1.m4a"));
    }
    #[test]
    fn an_mp4_link_opens_the_video_player_with_sound_and_closes_when_leaving() {
        use super::super::video::{VideoCmd, VideoInfo};
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://h.x/v/clipe.mp4");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, 0, 900_000, "clipe.mp4"), None);
        s.update(1.0 / 60.0);
        assert_eq!(s.take_video_cmd(), Some(VideoCmd::Open("/downloads/clipe.mp4".into())));
        assert!(s.take_music_open_request().is_none(), "o som só é pedido depois que a GUI abre o vídeo");
        s.video_opened("/downloads/clipe.mp4", Ok(VideoInfo { width: 640, height: 360, secs: 20.0, has_audio: true, codec: "H.264" }));
        let (_, w, h) = s.video_view().unwrap();
        assert!(w > 300 && (w as f32 / h as f32 - 16.0 / 9.0).abs() < 0.02, "{w}x{h}");
        assert_eq!(s.take_music_open_request().as_deref(), Some("/downloads/clipe.mp4"));
        s.music_opened("/downloads/clipe.mp4", Ok(track("/downloads/clipe.mp4", "clipe", 20.0)));
        s.video_frame("/downloads/clipe.mp4", 0.0, w, h, alloc::vec![0xFF203040; w * h]);
        s.render();
        let vl = video_lay(lay(&s).page, s.u);
        tap(&mut s, vl.play);
        assert!(!s.music_playing() && !s.video.playing, "pausa som e imagem");
        tap(&mut s, vl.play);
        assert!(s.music_playing() && s.video.playing);
        let x = vl.bar.x + vl.bar.w * 0.25;
        s.pointer_down(x, vl.bar.cy()); s.pointer_up(x, vl.bar.cy());
        assert!(matches!(s.take_video_cmd(), Some(VideoCmd::Seek(t)) if (t - 5.0).abs() < 1e-3));
        assert!((s.music_pos() - 5.0).abs() < 0.1);
        // outra página: fecha o vídeo e para o som
        go_to(&mut s, "http://h.x/outra");
        s.update(1.0 / 60.0);
        assert_eq!(s.take_video_cmd(), Some(VideoCmd::Close));
        assert!(!s.music_playing());
    }

    #[test]
    fn c3121_video_plane_goes_straight_to_the_framebuffer_and_falls_back_to_rgb_when_covered() {
        use super::super::video::{VideoInfo, PLANE_KEY};
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://h.x/v/clipe.mp4");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, 0, 900_000, "clipe.mp4"), None);
        s.update(1.0 / 60.0);
        let _ = s.take_video_cmd();
        s.video_opened("/downloads/clipe.mp4", Ok(VideoInfo { width: 640, height: 360, secs: 20.0, has_audio: false, codec: "H.264" }));
        let (_, w, h) = s.video_view().unwrap();
        s.set_video_overlay(true);
        s.render();
        // nada por cima: o buraco com a cor-chave tem exatamente o tamanho que a GUI pede, e o plano está ativo
        let pr = s.video_plane().expect("plano ativo");
        assert_eq!((pr.2, pr.3), (w, h));
        assert!(s.cv.all_eq(pr, PLANE_KEY));
        assert!(!s.take_video_wants_rgb());
        // quadros no plano não redesenham a interface; só a troca do segundo mostrado (relógio/barra) pede redesenho
        s.dirty = false;
        s.video_update(1.0 / 60.0);
        s.video_plane_frame("/downloads/clipe.mp4", 0.04);
        assert!(!s.dirty, "quadro de vídeo no plano não redesenha a tela inteira");
        s.video_plane_frame("/downloads/clipe.mp4", 1.0);
        // C22.9: o segundo mudou: só a faixa da barra/relógio é redesenhada (parcial, fora do plano), e o plano fica
        assert!(!s.dirty && s.needs_redraw(), "o segundo mudou: redesenho parcial da barra, não da tela inteira");
        s.render();
        let (_, y0, _, y1) = s.last_damage().expect("redesenho parcial");
        assert!(y1 - y0 < 80 && y0 as usize >= pr.1 + pr.3, "só a faixa da barra, abaixo do vídeo: {y0}..{y1}");
        assert_eq!(s.video_plane(), Some(pr), "o plano continua ativo depois do parcial");
        assert!(s.cv.all_eq(pr, PLANE_KEY));
        // algo cobre o vídeo (a cortina das configurações rápidas escurece a tela): plano recusado, pede o RGB
        s.qs.p.x = 1.0;
        s.render();
        assert!(s.video_plane().is_none());
        assert!(s.take_video_wants_rgb() && s.dirty);
        s.video_frame("/downloads/clipe.mp4", 1.0, w, h, alloc::vec![0xFF203040; w * h]);
        s.render();
        assert!(s.video_plane().is_none() && !s.take_video_wants_rgb(), "RGB atual: nada mais a pedir");
        assert!(!s.cv.all_eq(pr, PLANE_KEY), "o quadro real (escurecido) está no canvas, não o buraco");
        // descoberto e passado o recuo: volta ao plano
        s.qs.p.x = 0.0;
        s.time += 1.0;
        s.render();
        assert_eq!(s.video_plane(), Some(pr));
        // sem a capacidade (ex.: tela girada): exatamente o caminho antigo
        s.set_video_overlay(false);
        s.render();
        assert!(s.video_plane().is_none());
        let c = (pr.1 + pr.3 / 2) * s.cv.w + pr.0 + pr.2 / 2;
        assert_eq!(s.cv.px[c], 0xFF203040);
    }

    #[test]
    fn c3121_plane_framebuffer_is_pixel_identical_to_the_old_rgb_canvas_path() {
        use super::super::video::VideoInfo;
        use crate::present::{Fmt, RowPresenter};
        use mp3core::video::{to_rgb, YuvFrame};
        use mp3core::yuvplane::{blit_to_fb, FbFormat, PlaneWork, YuvView};
        let mut s = open();
        ready(&mut s);
        go_to(&mut s, "http://h.x/v/clipe.mp4");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, 0, 900_000, "clipe.mp4"), None);
        s.update(1.0 / 60.0);
        let _ = s.take_video_cmd();
        s.video_opened("/downloads/clipe.mp4", Ok(VideoInfo { width: 640, height: 360, secs: 20.0, has_audio: false, codec: "H.264" }));
        let (_, w, h) = s.video_view().unwrap();
        let mut x = 0x2545_F491u32;
        let mut rnd = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; (x >> 5) as u8 };
        let f = YuvFrame { width: 640, height: 360, y: (0..640 * 360).map(|_| rnd()).collect(), u: (0..320 * 180).map(|_| rnd()).collect(), v: (0..320 * 180).map(|_| rnd()).collect() };
        let (cw, ch) = (s.cv.w, s.cv.h);
        for (fmt, bright) in [(Fmt { red: 16, green: 8, blue: 0 }, 1.0f32), (Fmt { red: 0, green: 8, blue: 16 }, 0.6)] {
            // caminho antigo: RGB no tamanho do player -> canvas -> apresentador
            s.set_video_overlay(false);
            let mut px = alloc::vec::Vec::new();
            to_rgb(&f, w, h, &mut px);
            s.video_frame("/downloads/clipe.mp4", 2.0, w, h, px);
            s.render();
            let mut old = alloc::vec![0u32; cw * ch];
            RowPresenter::new().present(&s.cv, &mut old, cw, fmt, 0, bright, || 0);
            // caminho novo: buraco no canvas, interface sem o retangulo, YUV direto no framebuffer
            s.set_video_overlay(true);
            s.render();
            let pr = s.video_plane().expect("plano");
            let mut new = alloc::vec![0u32; cw * ch];
            let mut p = RowPresenter::new();
            p.present_hole(&s.cv, &mut new, cw, fmt, 0, bright, || 0, Some(pr));
            let b = (bright * 256.0 + 0.5) as u32;
            blit_to_fb(&YuvView::i420(&f), &mut new, cw, pr, FbFormat { red: fmt.red, green: fmt.green, blue: fmt.blue, brightness: b }, &mut PlaneWork::default());
            assert!(old == new, "framebuffer diferente com {fmt:?} brilho {bright}");
        }
    }

    /// `cargo test --release -p fer-core c3121_bench -- --ignored --nocapture`: custo por quadro de video, antes e depois.
    #[test]
    #[ignore]
    fn c3121_bench_cost_per_video_frame() {
        use super::super::video::VideoInfo;
        use crate::present::{Fmt, RowPresenter};
        use mp3core::video::{to_rgb_with_workspace, RgbWorkspace, YuvFrame};
        use mp3core::yuvplane::{blit_to_fb, FbFormat, PlaneWork, YuvView};
        extern crate std;
        let mut s = open_sized(1200, 800);
        ready(&mut s);
        go_to(&mut s, "http://h.x/v/clipe.mp4");
        let r = s.take_net_request().unwrap();
        s.net_done(&done(r.id, 200, 0, 900_000, "clipe.mp4"), None);
        s.update(1.0 / 60.0);
        let _ = s.take_video_cmd();
        s.video_opened("/downloads/clipe.mp4", Ok(VideoInfo { width: 1920, height: 1080, secs: 20.0, has_audio: false, codec: "H.264" }));
        let (_, w, h) = s.video_view().unwrap();
        let f = YuvFrame { width: 1920, height: 1080, y: alloc::vec![90; 1920 * 1080], u: alloc::vec![100; 960 * 540], v: alloc::vec![150; 960 * 540] };
        let (cw, ch) = (s.cv.w, s.cv.h);
        let fmt = Fmt { red: 16, green: 8, blue: 0 };
        let mut fb = alloc::vec![0u32; cw * ch];
        let n = 60;
        // antes: RGB -> canvas (interface inteira redesenhada) -> hash de todas as linhas + copia das linhas do video
        s.set_video_overlay(false);
        let (mut p, mut work) = (RowPresenter::new(), RgbWorkspace::default());
        let t = std::time::Instant::now();
        for i in 0..n {
            let mut px = s.video_buffer();
            to_rgb_with_workspace(&f, w, h, &mut px, &mut work);
            for q in px.iter_mut().take(w) { *q ^= i as u32; } // quadro "novo"
            s.video_frame("/downloads/clipe.mp4", i as f32 / 30.0, w, h, px);
            s.render();
            p.present(&s.cv, &mut fb, cw, fmt, 0, 1.0, || 0);
        }
        let before = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        // depois: YUV direto no retangulo do framebuffer
        s.set_video_overlay(true);
        s.render();
        let pr = s.video_plane().unwrap();
        let mut pw = PlaneWork::default();
        let t = std::time::Instant::now();
        for _ in 0..n { blit_to_fb(&YuvView::i420(&f), &mut fb, cw, pr, FbFormat::NATIVE, &mut pw); }
        let after = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        std::println!("C3.121 tela {cw}x{ch}, video 1920x1080 -> {w}x{h}: antes {before:.2} ms/quadro, depois {after:.2} ms/quadro ({:.1}x)", before / after);
    }

    #[test]
    fn files_opens_a_local_mp4_in_the_video_player() {
        use super::super::video::VideoCmd;
        let mut s = open();
        let from = Rect::new(10.0, 10.0, 20.0, 20.0);
        s.browser_open_local("/usb/PEN/ferias.mp4", 5_000_000, from);
        assert_eq!(s.foreground(), Some(AppId::Web));
        assert!(matches!(&s.browser.tab().load, Load::Saved { name, .. } if name == "/usb/PEN/ferias.mp4"));
        assert_eq!(s.take_video_cmd(), Some(VideoCmd::Open("/usb/PEN/ferias.mp4".into())));
        s.render();
        assert!(s.browser.tab().url.starts_with("file://"));
    }
}

