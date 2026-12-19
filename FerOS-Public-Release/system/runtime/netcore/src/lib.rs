//! Logica pura da pilha de rede do Fer: nada aqui toca hardware, entao tudo e testado no host.
//!
//! * `Url`: http(s)://host[:porta]/caminho.
//! * `parse_head`: linha de status + cabecalhos de uma resposta HTTP/1.x.
//! * `resolve`: Location de um redirecionamento relativo ou absoluto.
//! * `download_name`: nome de arquivo seguro para a pasta /downloads.
//! * `proto`: mensagens IPC (payload <= 64 bytes) entre o navegador e o `net-svc`.
#![cfg_attr(not(test), no_std)]
extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// C23: corpo HTTP/1.1 (`chunked`) e descompressão (`gzip`, `deflate`) aos pedaços.
pub mod http;
/// C23: o pote de cookies (vive no `net-svc`).
pub mod cookie;
/// C24 (N2): cache HTTP (frescor, validadores, chave) — o `net-svc` guarda os corpos em `/cache/http`.
pub mod cache;
/// O analisador HTML5 (o DOM único do navegador), para quem usa a `netcore`.
pub use html5;
/// C24 (N2): HTTP/2 — HPACK e quadros (o cliente de uma conexão, testado contra um servidor de verdade no host).
pub mod h2;

/// C23: 8 KiB (antes 255 bytes: endereços de consentimento, login, busca e vídeo passam disso fácil). Os navegadores
/// aceitam muito mais; 8 KiB é o que a maioria dos servidores aceita na linha do pedido.
pub const MAX_URL: usize = 8192;
/// C23: identificação do navegador. O `Mozilla/5.0` na frente é o token de compatibilidade que todo navegador manda
/// (sem ele muitos servidores devolvem a página de "navegador não suportado"); o nome de verdade vem depois.
pub const USER_AGENT: &str = "Mozilla/5.0 (X11; FerOS x86_64) Fer/0.24";
/// C23: busca da barra de endereço. O Google exige JavaScript completo desde jan/2025 (a página de resultados é um
/// desafio contra robôs); a versão HTML do DuckDuckGo responde sem script. Quando o motor de JS do Fer passar no
/// desafio de uma página comum (etapa N3 do `docs/ROADMAP-NAVEGADOR.md`), isto vira uma opção nas Configurações.
pub fn search_url(q: &str) -> String { alloc::format!("https://html.duckduckgo.com/html/?q={}", form_encode(q.trim())) }
/// C23: 10 (antes 4: consentimento e login encadeiam mais que isso; os navegadores aceitam 20).
pub const MAX_REDIRECTS: u8 = 10;
/// Teto de um download. No Surface Go o sistema de arquivos é a RAM (`PoolFs`, sem teto por arquivo); com o NextFS em
/// disco, a gravação para nos 4 MiB dele (EFBIG) e o arquivo fica marcado como cortado, como antes.
pub const MAX_BODY: usize = u32::MAX as usize;
/// HTML de uma página lido para o desenho (o resto do arquivo fica no disco). Downloads não têm este teto (C3.107):
/// só param no espaço livre do disco/RAM (ou no pendrive).
pub const MAX_HTML: usize = 24 * 1024 * 1024;
/// Maximo de uma imagem de pagina (acima disso: cortada e o navegador a descarta).
pub const MAX_IMG_BODY: usize = 1024 * 1024;
/// Maximo de um script externo (acima disso: cortado e o navegador nao o roda).
pub const MAX_SCRIPT_BODY: usize = 1024 * 1024;
/// Maximo da resposta de um `fetch`/XHR e do corpo enviado.
pub const MAX_FETCH_BODY: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url { pub tls: bool, pub host: String, pub port: u16, pub path: String }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlError { Empty, TooLong, Scheme, Host, Port }

impl UrlError {
    pub fn code(self) -> i16 { match self { UrlError::Empty => 1, UrlError::TooLong => 2, UrlError::Scheme => 4, UrlError::Host => 5, UrlError::Port => 6 } }
    pub fn from_code(c: i16) -> Option<Self> { Some(match c { 1 => UrlError::Empty, 2 => UrlError::TooLong, 4 => UrlError::Scheme, 5 => UrlError::Host, 6 => UrlError::Port, _ => return None }) }
}

impl Url {
    pub fn parse(s: &str) -> Result<Url, UrlError> {
        let s = s.trim();
        if s.is_empty() { return Err(UrlError::Empty); }
        if s.len() > MAX_URL { return Err(UrlError::TooLong); }
        let lower_has = |p: &str| s.len() >= p.len() && s.as_bytes()[..p.len()].eq_ignore_ascii_case(p.as_bytes());
        let (tls, rest) = if lower_has("http://") { (false, &s[7..]) }
            else if lower_has("https://") { (true, &s[8..]) }
            else { return Err(UrlError::Scheme) };
        let (auth, path) = match rest.find(['/', '?', '#']) {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let path = path.split('#').next().unwrap_or("/");
        let path = if path.is_empty() { "/".into() } else if path.starts_with('?') { alloc::format!("/{path}") } else { String::from(path) };
        if auth.contains('@') { return Err(UrlError::Host); } // credenciais na URL: recusadas
        let (host, port) = match auth.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().ok().filter(|p| *p != 0).ok_or(UrlError::Port)?),
            None => (auth, if tls { 443 } else { 80 }),
        };
        if host.is_empty() || host.len() > 253 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') { return Err(UrlError::Host); }
        if path.bytes().any(|b| b <= b' ' || b == 0x7f) { return Err(UrlError::Host); } // sem espacos/controle: evita injecao de cabecalho
        Ok(Url { tls, host: host.to_ascii_lowercase(), port, path })
    }
    pub fn scheme(&self) -> &'static str { if self.tls { "https" } else { "http" } }
    /// Valor do cabecalho Host (sem a porta quando e a padrao do esquema).
    pub fn host_header(&self) -> String { if self.port == if self.tls { 443 } else { 80 } { self.host.clone() } else { alloc::format!("{}:{}", self.host, self.port) } }
    pub fn to_string(&self) -> String { alloc::format!("{}://{}{}", self.scheme(), self.host_header(), self.path) }
    /// `Some(octetos)` se o host e um IPv4 literal.
    pub fn ipv4(&self) -> Option<[u8; 4]> {
        let mut o = [0u8; 4];
        let mut n = 0;
        for part in self.host.split('.') {
            if n == 4 || part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) { return None; }
            o[n] = part.parse::<u16>().ok().filter(|v| *v <= 255)? as u8;
            n += 1;
        }
        (n == 4).then_some(o)
    }
}

/// Requisicao GET minima (sem cookies).
pub fn build_request(u: &Url) -> Vec<u8> { build_request_ex(u, "GET", "", &[]) }

/// Pedido com método, tipo do corpo e corpo (`fetch`/`XMLHttpRequest`), sem cookies.
pub fn build_request_ex(u: &Url, method: &str, content_type: &str, body: &[u8]) -> Vec<u8> { build_request_full(u, method, content_type, body, None) }

/// C23: pedido HTTP/1.1. Ainda `Connection: close` (uma conexão por pedido; manter a conexão aberta é a etapa N2), mas
/// já aceita `chunked` e `gzip`/`deflate` (o corpo de uma página costuma vir 4 a 8 vezes menor) e leva as cookies.
pub fn build_request_full(u: &Url, method: &str, content_type: &str, body: &[u8], cookie: Option<&str>) -> Vec<u8> {
    build_request_h(u, method, content_type, body, cookie, &[], false)
}

/// C24 (N2): o pedido completo: cabeçalhos extras da página (`Range`, `If-None-Match`...; já filtrados por
/// [`header_allowed`]) e a conexão mantida (`keep_alive`: sem `Connection: close`, o padrão do HTTP/1.1).
pub fn build_request_h(u: &Url, method: &str, content_type: &str, body: &[u8], cookie: Option<&str>, extra: &[(String, String)], keep_alive: bool) -> Vec<u8> {
    let accept = extra.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept"));
    let mut h = alloc::format!("{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\n{}Accept-Language: pt-BR,pt;q=0.9,en;q=0.6\r\nAccept-Encoding: gzip, deflate\r\n{}", method, u.path, u.host_header(), USER_AGENT,
        if accept { "" } else { "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n" }, if keep_alive { "" } else { "Connection: close\r\n" });
    if let Some(c) = cookie.filter(|c| !c.is_empty() && !c.contains(['\r', '\n'])) { h.push_str("Cookie: "); h.push_str(c); h.push_str("\r\n"); }
    for (k, v) in extra.iter().filter(|(k, v)| header_allowed(k, v)) { h.push_str(k); h.push_str(": "); h.push_str(v); h.push_str("\r\n"); }
    if !body.is_empty() || !matches!(method, "GET" | "HEAD") {
        if !content_type.is_empty() { h.push_str(&alloc::format!("Content-Type: {}\r\n", content_type)); }
        h.push_str(&alloc::format!("Content-Length: {}\r\n", body.len()));
    }
    h.push_str("\r\n");
    let mut v = h.into_bytes();
    v.extend_from_slice(body);
    v
}

/// C24 (N2): cabeçalho que uma página pode pôr num pedido. Os "proibidos" da especificação Fetch (os que o
/// navegador controla: `Host`, `Cookie`, `Connection`, `Content-Length`, `Accept-Encoding`, `Sec-*`, `Proxy-*`...)
/// ficam de fora; nome só com `[A-Za-z0-9-]`, valor sem quebra de linha, até 2 KiB.
pub fn header_allowed(k: &str, v: &str) -> bool {
    const PROIBIDOS: &[&str] = &["accept-charset", "accept-encoding", "access-control-request-headers", "access-control-request-method", "connection", "content-length",
        "cookie", "cookie2", "date", "dnt", "expect", "host", "keep-alive", "origin", "referer", "te", "trailer", "transfer-encoding", "upgrade", "via", "user-agent"];
    let kl = k.to_ascii_lowercase();
    !k.is_empty() && k.len() <= 64 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !PROIBIDOS.contains(&kl.as_str()) && !kl.starts_with("sec-") && !kl.starts_with("proxy-")
        && v.len() <= 2048 && !v.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0)
}

/// Pedido de `fetch`/XHR: método (só letras, até 10), tipo do corpo e endereço, viajando no campo de URL do `K_REQ`
/// separados por `0x1f`. O corpo vai num arquivo (`proto::body_path(id)`), gravado pela GUI antes do pedido.
/// C24 (N2): um quarto campo, opcional, com os cabeçalhos da página (`nome: valor` separados por `0x1e`), por exemplo
/// o `Range` de um player de vídeo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchSpec { pub method: String, pub content_type: String, pub url: String, pub headers: Vec<(String, String)> }
impl FetchSpec {
    pub fn encode(&self) -> String {
        let mut s = alloc::format!("{}\x1f{}\x1f{}", self.method, self.content_type, self.url);
        let hs: Vec<String> = self.headers.iter().filter(|(k, v)| header_allowed(k, v)).map(|(k, v)| alloc::format!("{k}: {v}")).collect();
        if !hs.is_empty() { s.push('\x1f'); s.push_str(&hs.join("\x1e")); }
        s
    }
    pub fn decode(s: &str) -> Option<FetchSpec> {
        let mut it = s.splitn(4, '\x1f');
        let (m, t, u) = (it.next()?, it.next()?, it.next()?);
        let m = m.trim().to_ascii_uppercase();
        if m.is_empty() || m.len() > 10 || !m.bytes().all(|b| b.is_ascii_uppercase()) { return None; }
        if t.contains(['\r', '\n']) || t.len() > 200 { return None; }
        let headers = it.next().map(|h| h.split('\x1e').filter_map(|l| l.split_once(':')).map(|(k, v)| (String::from(k.trim()), String::from(v.trim()))).filter(|(k, v)| header_allowed(k, v)).take(32).collect()).unwrap_or_default();
        Some(FetchSpec { method: m, content_type: String::from(t.trim()), url: String::from(u), headers })
    }
    /// Pedido GET simples.
    pub fn get(url: &str) -> FetchSpec { FetchSpec { method: String::from("GET"), content_type: String::new(), url: String::from(url), headers: Vec::new() } }
    /// O redirecionamento troca o método? (303 sempre; 301/302 em POST, como os navegadores) — então vira GET sem corpo.
    pub fn after_redirect(&self, status: u16) -> FetchSpec {
        let to_get = status == 303 || ((status == 301 || status == 302) && self.method == "POST");
        if to_get { FetchSpec { method: String::from("GET"), content_type: String::new(), url: self.url.clone(), headers: self.headers.clone() } } else { self.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Head {
    pub status: u16,
    pub content_length: Option<u64>,
    pub content_type: String,
    pub location: Option<String>,
    pub disposition_name: Option<String>,
    /// C23: `Transfer-Encoding: chunked`, o `Content-Encoding` e cada `Set-Cookie` (podem vir vários).
    pub chunked: bool,
    pub encoding: String,
    pub set_cookies: Vec<String>,
    /// C24 (N2): o que o cache e a conexão mantida precisam: `Cache-Control`, `Expires`, `Date`, `Age`, `ETag`,
    /// `Last-Modified`, `Vary`, `Content-Range` e `Connection: close`.
    pub cache_control: String,
    pub expires: Option<u64>,
    pub date: Option<u64>,
    pub age: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub vary: String,
    pub content_range: Option<String>,
    pub conn_close: bool,
    pub http10: bool,
    /// Bytes consumidos pelo cabecalho (ate depois do CRLFCRLF).
    pub len: usize,
}

/// `None` = cabecalho incompleto (mais bytes por vir). `Some(Err)` = lixo.
pub fn parse_head(buf: &[u8]) -> Option<Result<Head, ()>> {
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n");
    let end = match end { Some(e) => e, None => return if buf.len() > 16 * 1024 { Some(Err(())) } else { None } };
    let text = core::str::from_utf8(&buf[..end]).ok().map(Ok).unwrap_or(Err(()));
    let Ok(text) = text else { return Some(Err(())) };
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let mut it = status_line.splitn(3, ' ');
    let ver = it.next().unwrap_or("");
    if !ver.starts_with("HTTP/1.") { return Some(Err(())); }
    let Some(status) = it.next().and_then(|s| s.parse::<u16>().ok()).filter(|s| (100..600).contains(s)) else { return Some(Err(())) };
    let mut h = Head { status, len: end + 4, http10: ver == "HTTP/1.0", conn_close: ver == "HTTP/1.0", ..Head::default() };
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let v = v.trim();
        if k.eq_ignore_ascii_case("content-length") { h.content_length = v.parse().ok(); }
        else if k.eq_ignore_ascii_case("content-type") { h.content_type = v.to_ascii_lowercase(); }
        else if k.eq_ignore_ascii_case("location") { h.location = Some(v.into()); }
        else if k.eq_ignore_ascii_case("content-disposition") { h.disposition_name = disposition_filename(v); }
        else if k.eq_ignore_ascii_case("transfer-encoding") { h.chunked = v.to_ascii_lowercase().split(',').any(|t| t.trim() == "chunked"); }
        else if k.eq_ignore_ascii_case("content-encoding") { h.encoding = v.to_ascii_lowercase(); }
        else if k.eq_ignore_ascii_case("set-cookie") && h.set_cookies.len() < 64 { h.set_cookies.push(v.into()); }
        else if k.eq_ignore_ascii_case("cache-control") { if !h.cache_control.is_empty() { h.cache_control.push(','); } h.cache_control.push_str(&v.to_ascii_lowercase()); }
        else if k.eq_ignore_ascii_case("expires") { h.expires = Some(cookie::parse_http_date(v).unwrap_or(0)); }
        else if k.eq_ignore_ascii_case("date") { h.date = cookie::parse_http_date(v); }
        else if k.eq_ignore_ascii_case("age") { h.age = v.parse().unwrap_or(0); }
        else if k.eq_ignore_ascii_case("etag") { h.etag = Some(v.into()); }
        else if k.eq_ignore_ascii_case("last-modified") { h.last_modified = Some(v.into()); }
        else if k.eq_ignore_ascii_case("vary") { if !h.vary.is_empty() { h.vary.push(','); } h.vary.push_str(&v.to_ascii_lowercase()); }
        else if k.eq_ignore_ascii_case("content-range") { h.content_range = Some(v.into()); }
        else if k.eq_ignore_ascii_case("connection") { let l = v.to_ascii_lowercase(); if l.contains("close") { h.conn_close = true; } else if l.contains("keep-alive") { h.conn_close = false; } }
    }
    // com `chunked`, o Content-Length não vale (RFC 9112 §6.3)
    if h.chunked { h.content_length = None; }
    Some(Ok(h))
}

fn disposition_filename(v: &str) -> Option<String> {
    let i = v.to_ascii_lowercase().find("filename=")?;
    let rest = v[i + 9..].trim_start();
    let name = if let Some(r) = rest.strip_prefix('"') { r.split('"').next()? } else { rest.split(';').next()?.trim() };
    (!name.is_empty()).then(|| name.into())
}

pub fn is_redirect(status: u16) -> bool { matches!(status, 301 | 302 | 303 | 307 | 308) }

/// Resolve `location` contra `base`. **Nunca rebaixa**: de `https://` para `http://` devolve `Err(Scheme)`.
pub fn resolve(base: &Url, location: &str) -> Result<Url, UrlError> {
    let l = location.trim();
    let sch = base.scheme();
    let u = if l.contains("://") { Url::parse(l)? }
        else if let Some(rest) = l.strip_prefix("//") { Url::parse(&alloc::format!("{sch}://{rest}"))? }
        else if l.starts_with('/') { Url::parse(&alloc::format!("{sch}://{}{}", base.host_header(), l))? }
        else {
            let dir = match base.path.split('?').next().unwrap_or("/").rfind('/') { Some(i) => &base.path[..=i], None => "/" };
            Url::parse(&alloc::format!("{sch}://{}{}{}", base.host_header(), dir, l))?
        };
    if base.tls && !u.tls { return Err(UrlError::Scheme); }
    Ok(u)
}

/// Nome seguro para /downloads: ultimo segmento do caminho (ou do Content-Disposition), so ASCII
/// alfanumerico, `.`, `-`, `_`; nunca vazio, nunca `.`/`..`, no maximo 40 bytes (limite do NextFS e da lista).
/// Extensão de um tipo de mídia (`Content-Type`) que o Fer reconhece.
pub fn media_ext(content_type: &str) -> Option<&'static str> {
    let t = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    Some(match t.as_str() {
        "audio/ogg" | "application/ogg" | "audio/vorbis" | "audio/x-vorbis+ogg" => "ogg",
        "audio/mpeg" | "audio/mp3" | "audio/mpeg3" | "audio/x-mpeg" => "mp3",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/opus" => "opus",
        "audio/aac" | "audio/mp4" | "audio/x-m4a" => "m4a",
        "video/webm" | "audio/webm" => "webm",
        "video/mp4" => "mp4",
        "video/ogg" => "ogv",
        _ => return None,
    })
}

pub fn download_name(u: &Url, disposition: Option<&str>, content_type: &str) -> String {
    let raw = disposition.map(String::from).unwrap_or_else(|| {
        let p = u.path.split(['?', '#']).next().unwrap_or("");
        String::from(p.rsplit('/').next().unwrap_or(""))
    });
    let mut s: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    while s.starts_with('.') { s.remove(0); }
    let media = media_ext(content_type);
    if s.is_empty() {
        let ext = if content_type.starts_with("text/html") { "html" } else if content_type.starts_with("text/plain") { "txt" } else { media.unwrap_or("bin") };
        s = alloc::format!("{}.{}", u.host.replace('.', "_"), ext);
    } else if let Some(ext) = media {
        // áudio/vídeo servido sem extensão no endereço (`/stream?id=3`): a extensão é o que faz o player reconhecê-lo
        if !s.contains('.') { s = alloc::format!("{s}.{ext}"); }
    }
    if s.len() > 40 {
        // preserva a extensao
        let (stem, ext) = match s.rfind('.') { Some(i) if s.len() - i <= 8 => (String::from(&s[..i]), String::from(&s[i..])), _ => (s.clone(), String::new()) };
        let keep = 40 - ext.len();
        s = alloc::format!("{}{}", &stem[..keep.min(stem.len())], ext);
    }
    s
}

pub mod html;
pub mod web;
pub mod image;
pub mod slim;

/// Codifica um valor de formulario (`application/x-www-form-urlencoded`): letras, digitos e `-_.~` ficam, espaco vira `+`,
/// o resto (UTF-8 byte a byte) vira `%XX`.
pub fn form_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&alloc::format!("%{:02X}", b)),
        }
    }
    o
}

/// Protocolo IPC browser <-> net-svc (payload <= 64 bytes; kind = 16 bits).
pub mod proto {
    use super::*;
    /// browser -> net: pedaco de URL. `[id u32][modo u8][ultimo u8][bytes<=58]`.
    pub const K_REQ: u16 = 0x4E01;
    /// net -> browser: resultado. `[id u32][status u16][erro i16][tamanho u32][nome<=48]`.
    pub const K_DONE: u16 = 0x4E02;
    /// browser -> net: pedido de estado. net -> browser: `K_STATE`.
    pub const K_HELLO: u16 = 0x4E03;
    /// net -> browser: `[estado u8][ip 4][mac 6]` (0 = sem placa, 1 = sem link/DHCP, 2 = pronto).
    pub const K_STATE: u16 = 0x4E04;
    /// C24 (N2): net -> browser, **resposta em fluxo**: `[id u32][bytes do conteúdo já gravados u64][total u64, 0 = ?]`.
    /// O arquivo da resposta (`cache_path(id)`, ou o de /downloads) cresce enquanto baixa; quem quer ler antes do fim
    /// (um player de vídeo) lê até `bytes`. Vai a cada `PROG_STEP` bytes (e não mais que 20 por segundo).
    pub const K_PROG: u16 = 0x4E05;
    pub const PROG_STEP: usize = 256 * 1024;
    pub fn encode_prog(id: u32, bytes: u64, total: u64) -> Vec<u8> { let mut v = Vec::with_capacity(20); v.extend_from_slice(&id.to_le_bytes()); v.extend_from_slice(&bytes.to_le_bytes()); v.extend_from_slice(&total.to_le_bytes()); v }
    pub fn decode_prog(p: &[u8]) -> Option<(u32, u64, u64)> {
        if p.len() < 20 { return None; }
        Some((u32::from_le_bytes(p[0..4].try_into().ok()?), u64::from_le_bytes(p[4..12].try_into().ok()?), u64::from_le_bytes(p[12..20].try_into().ok()?)))
    }
    pub const MODE_PAGE: u8 = 0;
    pub const MODE_DOWNLOAD: u8 = 1;
    /// Imagem de uma pagina: corpo (ate `MAX_IMG_BODY`) em `/cache/img.bin`, nunca em /downloads.
    pub const MODE_IMAGE: u8 = 2;
    /// Script externo de uma pagina (`<script src>`): corpo (ate `MAX_SCRIPT_BODY`) em `/cache/script.js`.
    pub const MODE_SCRIPT: u8 = 3;
    /// `fetch`/`XMLHttpRequest` de uma pagina: o campo de URL leva um `FetchSpec`; o corpo do pedido (se houver) vem em
    /// `body_path(id)`; a resposta (ate `MAX_FETCH_BODY`) vai para `cache_path(id)` e `Done::name` leva o Content-Type.
    pub const MODE_FETCH: u8 = 4;
    /// C24 (N2): **fluxo**: como `MODE_FETCH` (pode levar `Range`), mas sem teto e com `K_PROG` enquanto baixa (vídeo,
    /// áudio, arquivos grandes de uma página).
    pub const MODE_STREAM: u8 = 5;
    /// Varios pedidos andam ao mesmo tempo no `net-svc` (C3.107): cada um grava a resposta no seu arquivo.
    pub const MAX_PARALLEL: usize = 6;
    /// Arquivo da resposta do pedido `id` (paginas, imagens, scripts, fetch; downloads vao para /downloads).
    pub fn cache_path(id: u32) -> String { alloc::format!("/cache/r{id}.bin") }
    /// Arquivo do corpo ENVIADO num `fetch`/XHR com corpo.
    pub fn body_path(id: u32) -> String { alloc::format!("/cache/q{id}.bin") }
    /// C23: endereço final do pedido `id` quando houve redirecionamento (os links relativos da página se resolvem a
    /// partir dele, não do endereço pedido). O `net-svc` grava; quem lê a resposta lê e apaga.
    pub fn url_path(id: u32) -> String { alloc::format!("/cache/u{id}.txt") }
    pub const CHUNK: usize = 58;

    /// Erros de rede (>= 100; 1..=6 sao `UrlError`).
    pub const E_NO_NIC: i16 = 100;
    pub const E_NO_LINK: i16 = 101;
    pub const E_DNS: i16 = 102;
    pub const E_CONNECT: i16 = 103;
    pub const E_TIMEOUT: i16 = 104;
    pub const E_PROTOCOL: i16 = 105;
    pub const E_FS: i16 = 106;
    pub const E_REDIRECTS: i16 = 107;
    pub const E_BUSY: i16 = 108;
    pub const E_TRUNCATED: i16 = 109; // corpo cortado em MAX_BODY, ou a conexao caiu antes do Content-Length (ainda salvo)
    pub const E_TLS_UNAVAILABLE: i16 = 110; // sem RDRAND ou sem relogio: HTTPS recusado
    pub const E_TLS_CERT: i16 = 111; // certificado invalido / nao confiavel / expirado / nome errado
    pub const E_TLS: i16 = 112; // falha de handshake/protocolo TLS

    pub fn encode_req(id: u32, mode: u8, url: &str) -> Vec<Vec<u8>> {
        let b = url.as_bytes();
        let n = b.len().div_ceil(CHUNK).max(1);
        (0..n).map(|i| {
            let part = &b[(i * CHUNK).min(b.len())..((i + 1) * CHUNK).min(b.len())];
            let mut v = Vec::with_capacity(6 + part.len());
            v.extend_from_slice(&id.to_le_bytes());
            v.push(mode);
            v.push((i + 1 == n) as u8);
            v.extend_from_slice(part);
            v
        }).collect()
    }

    /// Reune pedacos de UM pedido por vez.
    #[derive(Default)]
    pub struct Assembler { id: u32, mode: u8, buf: Vec<u8>, active: bool }
    pub struct Request { pub id: u32, pub mode: u8, pub url: String }
    impl Assembler {
        pub fn feed(&mut self, p: &[u8]) -> Option<Request> {
            if p.len() < 6 { return None; }
            let id = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            if !self.active || self.id != id { self.id = id; self.mode = p[4]; self.buf.clear(); self.active = true; }
            if self.buf.len() + p.len() - 6 > MAX_URL { self.active = false; self.buf.clear(); return None; }
            self.buf.extend_from_slice(&p[6..]);
            if p[5] == 0 { return None; }
            self.active = false;
            let url = String::from_utf8(core::mem::take(&mut self.buf)).ok()?;
            Some(Request { id, mode: self.mode, url })
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Done { pub id: u32, pub status: u16, pub error: i16, pub size: u32, pub name: String }
    pub fn encode_done(d: &Done) -> Vec<u8> {
        let mut v = Vec::with_capacity(12 + 48);
        v.extend_from_slice(&d.id.to_le_bytes());
        v.extend_from_slice(&d.status.to_le_bytes());
        v.extend_from_slice(&d.error.to_le_bytes());
        v.extend_from_slice(&d.size.to_le_bytes());
        v.extend_from_slice(&d.name.as_bytes()[..d.name.len().min(48)]);
        v
    }
    pub fn decode_done(p: &[u8]) -> Option<Done> {
        if p.len() < 12 { return None; }
        Some(Done {
            id: u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
            status: u16::from_le_bytes([p[4], p[5]]),
            error: i16::from_le_bytes([p[6], p[7]]),
            size: u32::from_le_bytes([p[8], p[9], p[10], p[11]]),
            name: String::from_utf8(p[12..].to_vec()).ok()?,
        })
    }

    pub fn error_text(e: i16) -> &'static str {
        match e {
            1 => "Endereço vazio", 2 => "Endereço longo demais (máximo 255 caracteres)",
            4 => "Só endereços http:// e https:// são suportados",
            5 => "Endereço inválido", 6 => "Porta inválida",
            E_NO_NIC => "Nenhuma placa de rede encontrada", E_NO_LINK => "Sem rede: o DHCP não respondeu",
            E_DNS => "Não foi possível resolver o nome (DNS)", E_CONNECT => "Conexão recusada ou sem resposta",
            E_TIMEOUT => "Tempo esgotado", E_PROTOCOL => "Resposta HTTP inválida",
            E_FS => "Falha ao gravar o arquivo (disco cheio ou sem permissão)", E_REDIRECTS => "Redirecionamentos demais (ou tentativa de sair de https:// para http://)",
            E_TLS_UNAVAILABLE => "HTTPS indisponível: sem RDRAND (entropia) ou sem relógio. No QEMU use -cpu max",
            E_TLS_CERT => "Certificado do site inválido, expirado ou não confiável: conexão recusada",
            E_TLS => "Falha na negociação TLS",
            E_BUSY => "O serviço de rede está ocupado", E_TRUNCATED => "Resposta incompleta (cortada): salvo o que chegou",
            _ => "Erro de rede",
        }
    }

    /// Wi-Fi (QCA6174 no `net-svc`) <-> GUI. Mensagens IPC de no maximo 64 bytes de carga.
    pub mod wifi {
        use alloc::{string::String, vec::Vec};
        /// GUI -> net: `[op][dados]`.
        pub const K_WIFI: u16 = 0x4E10;
        /// net -> GUI: estado (`State::encode`).
        pub const K_WIFI_STATE: u16 = 0x4E11;
        /// net -> GUI: uma rede da varredura (`Net::encode`).
        pub const K_WIFI_NET: u16 = 0x4E12;
        /// net -> GUI: mensagem de texto (progresso/erro), ate 64 bytes UTF-8.
        pub const K_WIFI_MSG: u16 = 0x4E13;
        pub const OP_ENABLE: u8 = 1;
        pub const OP_DISABLE: u8 = 2;
        pub const OP_SCAN: u8 = 3;
        /// `[op][len][ssid <= 32]`: guarda o SSID; o `OP_PASS` seguinte conecta.
        pub const OP_SSID: u8 = 4;
        pub const OP_DISCONNECT: u8 = 5;
        pub const OP_STATUS: u8 = 6;
        /// `[op][len][senha <= 62]` (vazia = rede aberta): conecta ao SSID guardado.
        pub const OP_PASS: u8 = 7;
        // estados
        pub const S_NO_CHIP: u8 = 0;
        pub const S_OFF: u8 = 1;
        pub const S_STARTING: u8 = 2;
        pub const S_READY: u8 = 3;
        pub const S_SCANNING: u8 = 4;
        pub const S_CONNECTING: u8 = 5;
        /// Associado, esperando o DHCP.
        pub const S_LINK: u8 = 6;
        /// Associado e com IP.
        pub const S_ONLINE: u8 = 7;
        pub const S_FAILED: u8 = 8;
        pub const SEC_OPEN: u8 = 0;
        pub const SEC_WPA2: u8 = 1;
        pub const SEC_UNSUPPORTED: u8 = 2;
        pub const MAX_PASS: usize = 62;

        pub fn cmd(op: u8) -> Vec<u8> { alloc::vec![op] }
        fn with_bytes(op: u8, b: &[u8], max: usize) -> Vec<u8> {
            let b = &b[..b.len().min(max)];
            let mut v = alloc::vec![op, b.len() as u8];
            v.extend_from_slice(b);
            v
        }
        pub fn ssid_cmd(ssid: &[u8]) -> Vec<u8> { with_bytes(OP_SSID, ssid, 32) }
        pub fn pass_cmd(pass: &[u8]) -> Vec<u8> { with_bytes(OP_PASS, pass, MAX_PASS) }
        /// `(op, dados)` de um comando recebido.
        pub fn parse_cmd(p: &[u8]) -> Option<(u8, &[u8])> {
            let op = *p.first()?;
            if op == OP_SSID || op == OP_PASS { let n = *p.get(1)? as usize; Some((op, p.get(2..2 + n)?)) } else { Some((op, &[])) }
        }

        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct State { pub state: u8, pub rssi: i8, pub channel: u8, pub ip: [u8; 4], pub ssid: String }
        impl State {
            pub fn encode(&self) -> Vec<u8> {
                let s = &self.ssid.as_bytes()[..self.ssid.len().min(32)];
                let mut v = alloc::vec![self.state, self.rssi as u8, self.channel];
                v.extend_from_slice(&self.ip);
                v.push(s.len() as u8);
                v.extend_from_slice(s);
                v
            }
            pub fn decode(p: &[u8]) -> Option<State> {
                let n = *p.get(7)? as usize;
                Some(State { state: p[0], rssi: p[1] as i8, channel: p[2], ip: [p[3], p[4], p[5], p[6]], ssid: String::from_utf8_lossy(p.get(8..8 + n)?).into_owned() })
            }
        }

        #[derive(Clone, Debug, Default, PartialEq, Eq)]
        pub struct Net { pub index: u8, pub total: u8, pub rssi: i8, pub sec: u8, pub channel: u8, pub ssid: String }
        impl Net {
            pub fn encode(&self) -> Vec<u8> {
                let s = &self.ssid.as_bytes()[..self.ssid.len().min(32)];
                let mut v = alloc::vec![self.index, self.total, self.rssi as u8, self.sec, self.channel, s.len() as u8];
                v.extend_from_slice(s);
                v
            }
            pub fn decode(p: &[u8]) -> Option<Net> {
                let n = *p.get(5)? as usize;
                Some(Net { index: p[0], total: p[1], rssi: p[2] as i8, sec: p[3], channel: p[4], ssid: String::from_utf8_lossy(p.get(6..6 + n)?).into_owned() })
            }
        }

        /// Corta uma mensagem em ate 64 bytes sem partir um caractere UTF-8.
        pub fn msg(text: &str) -> Vec<u8> {
            let mut end = text.len().min(64);
            while !text.is_char_boundary(end) { end -= 1; }
            text.as_bytes()[..end].to_vec()
        }

        /// Barras de sinal (0..4) a partir do RSSI em dBm.
        pub fn bars(rssi: i8) -> u8 { match rssi { r if r >= -55 => 4, r if r >= -65 => 3, r if r >= -75 => 2, r if r >= -85 => 1, _ => 0 } }

        #[cfg(test)]
        mod tests {
            use super::*;
            #[test]
            fn messages_round_trip_within_64_bytes() {
                let s = State { state: S_ONLINE, rssi: -48, channel: 6, ip: [192, 168, 0, 7], ssid: "Casa da Maria 5G".into() };
                assert_eq!(State::decode(&s.encode()), Some(s.clone()));
                let long = State { ssid: "x".repeat(40), ..s };
                assert!(long.encode().len() <= 64);
                assert_eq!(State::decode(&long.encode()).unwrap().ssid.len(), 32);
                let n = Net { index: 2, total: 9, rssi: -71, sec: SEC_WPA2, channel: 149, ssid: "Vizinho".into() };
                assert_eq!(Net::decode(&n.encode()), Some(n));
                assert_eq!(parse_cmd(&ssid_cmd(b"Casa")), Some((OP_SSID, &b"Casa"[..])));
                let p = pass_cmd(&[b'a'; 63]);
                assert_eq!(p.len(), 64);
                assert_eq!(parse_cmd(&p).unwrap().1.len(), MAX_PASS);
                assert_eq!(parse_cmd(&[OP_SCAN]), Some((OP_SCAN, &[][..])));
                assert_eq!(parse_cmd(&[OP_SSID, 5, b'a']), None, "cortada");
                assert_eq!(msg(&"ã".repeat(40)).len(), 64);
                assert!(core::str::from_utf8(&msg(&"é".repeat(33))).is_ok());
                assert_eq!((bars(-40), bars(-70), bars(-90)), (4, 2, 0));
            }
        }
    }
}

#[cfg(test)]
mod tests;
