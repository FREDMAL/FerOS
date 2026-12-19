//! C24 (navegador, etapa N2): **cache HTTP** (RFC 9111, o que um navegador de um usuário só precisa).
//!
//! * Guarda: `GET` com resposta 200, sem `no-store`, sem `Vary` além de `Accept-Encoding` (o Fer manda sempre o
//!   mesmo), sem ser pedaço (`206`) e até [`MAX_ENTRY`].
//! * Frescor: `max-age` (menos o `Age`), senão `Expires − Date`, senão 10% da idade desde o `Last-Modified` (no máximo 1
//!   dia). `no-cache` = sempre revalidar.
//! * Velho com validador (`ETag`/`Last-Modified`): o pedido vai com `If-None-Match`/`If-Modified-Since`; `304` serve o
//!   corpo guardado e renova o frescor.
//! * O `net-svc` guarda o corpo (já sem gzip) em `/cache/http/<chave>.bin` e isto aqui em `<chave>.meta`; o índice fica
//!   na memória dele, com teto [`MAX_TOTAL`] e o mais antigo saindo primeiro.
use crate::Head;
use alloc::string::String;
use alloc::vec::Vec;

pub const DIR: &str = "/cache/http";
/// C25.1: tetos que cabem no `/cache` de verdade (memória: 32 MiB e 256 arquivos, que também guardam as respostas em
/// andamento, as páginas e os downloads em fluxo). Na C24 eram 8 MiB por entrada e 48 MiB no total, sem limite de
/// quantidade: navegando, o cache enchia o `/cache` e nenhum pedido conseguia mais gravar a resposta (a atualização do
/// sistema ficava pedindo o primeiro bloco para sempre). Os blocos da atualização (1 MiB) ficam fora por tamanho.
pub const MAX_ENTRY: u64 = 512 << 10;
pub const MAX_TOTAL: u64 = 8 << 20;
/// Cada entrada usa dois arquivos (`.bin` e `.meta`): 64 entradas = 128 dos 256 do `/cache`.
pub const MAX_ENTRIES: usize = 64;
/// Teto da heurística do `Last-Modified` (s).
const HEURISTIC_MAX: u64 = 86_400;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Meta {
    pub url: String,
    pub content_type: String,
    /// Quando foi guardado e até quando vale sem perguntar (s desde 1970).
    pub stored: u64,
    pub fresh_until: u64,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub size: u64,
}

/// Chave do endereço (FNV-1a de 64 bits em hexa; o endereço inteiro fica no `.meta` e é conferido na leitura).
pub fn key(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.bytes() { h ^= b as u64; h = h.wrapping_mul(0x0100_0000_01b3); }
    alloc::format!("{h:016x}")
}
pub fn body_path(k: &str) -> String { alloc::format!("{DIR}/{k}.bin") }
pub fn meta_path(k: &str) -> String { alloc::format!("{DIR}/{k}.meta") }

fn directive(cc: &str, name: &str) -> Option<Option<u64>> {
    cc.split(',').map(|d| d.trim()).find_map(|d| {
        let (k, v) = match d.split_once('=') { Some((k, v)) => (k.trim(), Some(v.trim().trim_matches('"'))), None => (d, None) };
        (k == name).then(|| v.and_then(|v| v.parse::<u64>().ok()))
    })
}

/// A resposta pode ser guardada?
pub fn storable(method: &str, h: &Head) -> bool {
    method == "GET" && h.status == 200 && h.content_range.is_none()
        && directive(&h.cache_control, "no-store").is_none()
        && h.vary.split(',').map(|v| v.trim()).all(|v| v.is_empty() || v == "accept-encoding")
        && h.content_length.is_none_or(|n| n <= MAX_ENTRY)
}

/// Por quanto tempo (s) a resposta vale sem perguntar ao servidor.
pub fn lifetime(h: &Head, now: u64) -> u64 {
    let cc = &h.cache_control;
    if directive(cc, "no-cache").is_some() || directive(cc, "must-revalidate").is_some_and(|_| directive(cc, "max-age").is_none()) { return 0; }
    let life = if let Some(Some(m)) = directive(cc, "max-age") { m }
        else if let Some(e) = h.expires { e.saturating_sub(h.date.unwrap_or(now)) }
        else if let Some(lm) = h.last_modified.as_deref().and_then(crate::cookie::parse_http_date) { (h.date.unwrap_or(now).saturating_sub(lm) / 10).min(HEURISTIC_MAX) }
        else { 0 };
    life.saturating_sub(h.age)
}

impl Meta {
    pub fn from_head(url: &str, h: &Head, now: u64, size: u64) -> Meta {
        Meta { url: url.into(), content_type: h.content_type.clone(), stored: now, fresh_until: now + lifetime(h, now), etag: h.etag.clone(), last_modified: h.last_modified.clone(), size }
    }
    pub fn fresh(&self, now: u64) -> bool { now > 0 && now < self.fresh_until }
    /// Dá para perguntar "mudou?" em vez de baixar de novo.
    pub fn validatable(&self) -> bool { self.etag.is_some() || self.last_modified.is_some() }
    /// Cabeçalhos da pergunta condicional.
    pub fn conditional(&self) -> Vec<(String, String)> {
        let mut v = Vec::new();
        if let Some(e) = &self.etag { v.push((String::from("If-None-Match"), e.clone())); }
        if let Some(l) = &self.last_modified { v.push((String::from("If-Modified-Since"), l.clone())); }
        v
    }
    /// O `304` chegou: renova o frescor (e os validadores, se vieram).
    pub fn refresh(&mut self, h: &Head, now: u64) {
        self.fresh_until = now + lifetime(h, now);
        if h.etag.is_some() { self.etag = h.etag.clone(); }
        if h.last_modified.is_some() { self.last_modified = h.last_modified.clone(); }
    }
    pub fn to_text(&self) -> String {
        alloc::format!("url\t{}\ntype\t{}\nstored\t{}\nfresh\t{}\netag\t{}\nlm\t{}\nsize\t{}\n", self.url, self.content_type, self.stored, self.fresh_until,
            self.etag.as_deref().unwrap_or(""), self.last_modified.as_deref().unwrap_or(""), self.size)
    }
    pub fn from_text(t: &str) -> Option<Meta> {
        let mut m = Meta::default();
        for l in t.lines() {
            let (k, v) = l.split_once('\t')?;
            match k {
                "url" => m.url = v.into(),
                "type" => m.content_type = v.into(),
                "stored" => m.stored = v.parse().ok()?,
                "fresh" => m.fresh_until = v.parse().ok()?,
                "etag" => m.etag = (!v.is_empty()).then(|| v.into()),
                "lm" => m.last_modified = (!v.is_empty()).then(|| v.into()),
                "size" => m.size = v.parse().ok()?,
                _ => {}
            }
        }
        (!m.url.is_empty()).then_some(m)
    }
}

/// Índice das entradas (na memória do `net-svc`): o mais antigo sai quando passa do teto.
#[derive(Default)]
pub struct Index { v: Vec<(String, u64, u64)>, pub total: u64 }

impl Index {
    pub fn new() -> Index { Index::default() }
    pub fn has(&self, k: &str) -> bool { self.v.iter().any(|e| e.0 == k) }
    pub fn len(&self) -> usize { self.v.len() }
    pub fn is_empty(&self) -> bool { self.v.is_empty() }
    /// Põe (ou troca) a entrada; devolve as chaves que saem para caber.
    pub fn put(&mut self, k: &str, size: u64, now: u64) -> Vec<String> {
        self.remove(k);
        self.v.push((k.into(), size, now));
        self.total += size;
        let mut out = Vec::new();
        while (self.total > MAX_TOTAL || self.v.len() > MAX_ENTRIES) && self.v.len() > 1 {
            let i = self.v.iter().enumerate().filter(|(_, e)| e.0 != k).min_by_key(|(_, e)| e.2).map(|(i, _)| i).unwrap();
            let (key, s, _) = self.v.remove(i);
            self.total -= s;
            out.push(key);
        }
        out
    }
    pub fn touch(&mut self, k: &str, now: u64) { if let Some(e) = self.v.iter_mut().find(|e| e.0 == k) { e.2 = now; } }
    /// C25.1: esvazia (faltou espaço no `/cache`): devolve as chaves para apagar os arquivos.
    pub fn clear(&mut self) -> Vec<String> { self.total = 0; core::mem::take(&mut self.v).into_iter().map(|e| e.0).collect() }
    pub fn remove(&mut self, k: &str) { if let Some(i) = self.v.iter().position(|e| e.0 == k) { let (_, s, _) = self.v.remove(i); self.total -= s; } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_head;
    fn head(s: &str) -> Head { parse_head(alloc::format!("{s}\r\n\r\n").as_bytes()).unwrap().unwrap() }
    const NOW: u64 = 1_793_795_415;

    #[test]
    fn c25_1_cache_cabe_no_cache_de_verdade() {
        // 32 MiB e 256 arquivos no /cache: o cache HTTP fica com no máximo 8 MiB e 128 arquivos
        assert!(MAX_TOTAL <= 8 << 20 && MAX_ENTRIES * 2 <= 128);
        let mut ix = Index::new();
        let mut out = 0;
        for i in 0..200u64 { out += ix.put(&alloc::format!("k{i}"), 1000, i).len(); }
        assert_eq!(ix.len(), MAX_ENTRIES, "muitas entradas pequenas: sai a mais antiga");
        assert_eq!(out, 200 - MAX_ENTRIES);
        assert!(ix.has("k199") && !ix.has("k0"));
        assert_eq!(ix.clear().len(), MAX_ENTRIES);
        assert!(ix.is_empty() && ix.total == 0);
        // um bloco da atualização (1 MiB, com Last-Modified) não é guardado
        assert!(!storable("GET", &head("HTTP/1.0 200 OK\r\nContent-Length: 1048576\r\nLast-Modified: Sat, 12 Dec 2026 22:03:00 GMT")));
        assert!(!storable("GET", &head("HTTP/1.0 200 OK\r\nContent-Length: 1000\r\nCache-Control: no-store")));
        assert!(storable("GET", &head("HTTP/1.0 200 OK\r\nContent-Length: 6000\r\nLast-Modified: Sat, 12 Dec 2026 22:03:00 GMT")));
    }

    #[test]
    fn frescor_pelas_regras_na_ordem_certa() {
        assert_eq!(lifetime(&head("HTTP/1.1 200 OK\r\nCache-Control: public, max-age=600\r\nAge: 100\r\nExpires: Thu, 01 Jan 2099 00:00:00 GMT"), NOW), 500, "max-age vence Expires, menos o Age");
        assert_eq!(lifetime(&head("HTTP/1.1 200 OK\r\nDate: Sun, 06 Nov 1994 08:49:37 GMT\r\nExpires: Sun, 06 Nov 1994 09:49:37 GMT"), NOW), 3600);
        assert_eq!(lifetime(&head("HTTP/1.1 200 OK\r\nCache-Control: no-cache, max-age=600"), NOW), 0);
        assert_eq!(lifetime(&head("HTTP/1.1 200 OK\r\nDate: Sun, 16 Nov 1994 08:49:37 GMT\r\nLast-Modified: Sun, 06 Nov 1994 08:49:37 GMT"), NOW), 86_400, "10% de 10 dias, no teto de 1 dia");
        assert_eq!(lifetime(&head("HTTP/1.1 200 OK"), NOW), 0);
    }

    #[test]
    fn o_que_nao_se_guarda() {
        assert!(storable("GET", &head("HTTP/1.1 200 OK\r\nCache-Control: max-age=60\r\nVary: Accept-Encoding")));
        assert!(!storable("POST", &head("HTTP/1.1 200 OK")));
        assert!(!storable("GET", &head("HTTP/1.1 200 OK\r\nCache-Control: no-store")));
        assert!(!storable("GET", &head("HTTP/1.1 200 OK\r\nVary: Cookie")));
        assert!(!storable("GET", &head("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-9/100")));
        assert!(!storable("GET", &head("HTTP/1.1 200 OK\r\nContent-Length: 999999999")));
    }

    #[test]
    fn meta_revalidacao_e_indice() {
        let h = head("HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nCache-Control: max-age=60\r\nETag: \"v1\"\r\nLast-Modified: Sun, 06 Nov 1994 08:49:37 GMT");
        let mut m = Meta::from_head("https://a.b/c.css", &h, NOW, 123);
        assert!(m.fresh(NOW + 59) && !m.fresh(NOW + 61));
        assert_eq!(Meta::from_text(&m.to_text()), Some(m.clone()));
        assert_eq!(m.conditional(), alloc::vec![("If-None-Match".into(), "\"v1\"".into()), ("If-Modified-Since".into(), "Sun, 06 Nov 1994 08:49:37 GMT".into())]);
        m.refresh(&head("HTTP/1.1 304 Not Modified\r\nCache-Control: max-age=600\r\nETag: \"v2\""), NOW + 100);
        assert!(m.fresh(NOW + 650) && m.etag.as_deref() == Some("\"v2\""));
        assert_ne!(key("https://a.b/1"), key("https://a.b/2"));
        let mut ix = Index::new();
        assert!(ix.put("a", MAX_TOTAL / 2, 1).is_empty());
        assert!(ix.put("b", MAX_TOTAL / 2, 2).is_empty());
        ix.touch("a", 3);
        assert_eq!(ix.put("c", 10, 4), alloc::vec![String::from("b")], "sai o usado há mais tempo");
        assert!(ix.has("a") && ix.has("c") && ix.total == MAX_TOTAL / 2 + 10);
    }
}
