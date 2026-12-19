//! C23 (navegador, etapa N1): **cookies** (RFC 6265, o que os navegadores de fato fazem).
//!
//! O pote fica no `net-svc`, que é quem fala com os servidores: as cookies de um redirecionamento valem já no pedido
//! seguinte, e o processo do navegador (em sandbox) nunca vê as `HttpOnly`.
//!
//! * `Set-Cookie`: nome=valor, `Expires` (data HTTP), `Max-Age` (vence o `Expires`), `Domain` (só o próprio host ou
//!   um domínio acima dele, nunca um sufixo público), `Path` (o padrão é o diretório do pedido), `Secure`, `HttpOnly`,
//!   `SameSite` (guardado), e os prefixos `__Secure-` e `__Host-`.
//! * `Cookie`: as que valem para o endereço, os caminhos mais longos primeiro, depois as mais antigas.
//! * Tetos: 50 por domínio, 3000 no total, 4096 bytes por cookie; a mais antiga sai primeiro.
//! * Só na memória (a sessão acaba quando o `net-svc` reinicia). Guardar no disco é a etapa seguinte (`/config`, com
//!   o cuidado de um arquivo de senhas: cookies de sessão valem uma senha).
use crate::Url;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Domínio em minúsculas, sem ponto na frente.
    pub domain: String,
    /// Sem atributo `Domain`: vale só para o host exato.
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: String,
    /// Quando vence (s desde 1970); `None` = da sessão.
    pub expires: Option<u64>,
    /// Ordem de criação (desempate; a mais antiga sai primeiro quando enche).
    pub serial: u64,
}

/// Sufixos públicos mais comuns: ninguém pode pôr cookie para eles inteiros. (A lista completa da Mozilla tem
/// milhares de entradas; estas cobrem os domínios que mais aparecem por aqui. Fica registrado como limitação.)
const PUBLIC: &[&str] = &[
    "com", "net", "org", "edu", "gov", "mil", "int", "io", "dev", "app", "info", "biz", "co", "me", "tv",
    "br", "com.br", "net.br", "org.br", "gov.br", "edu.br", "blog.br", "art.br", "eco.br", "ind.br", "inf.br", "jus.br", "leg.br", "mp.br",
    "uk", "co.uk", "org.uk", "ac.uk", "gov.uk", "pt", "com.pt", "es", "com.es", "ar", "com.ar", "mx", "com.mx", "de", "fr", "it", "jp", "co.jp",
    "au", "com.au", "github.io", "blogspot.com", "appspot.com", "herokuapp.com", "vercel.app", "netlify.app", "pages.dev", "workers.dev",
];

pub const MAX_PER_DOMAIN: usize = 50;
pub const MAX_TOTAL: usize = 3000;
pub const MAX_BYTES: usize = 4096;

#[derive(Default)]
pub struct Jar { v: Vec<Cookie>, serial: u64 }

fn domain_match(host: &str, dom: &str) -> bool {
    host == dom || (host.len() > dom.len() && host.ends_with(dom) && host.as_bytes()[host.len() - dom.len() - 1] == b'.')
}
fn path_of(u: &Url) -> &str { u.path.split('?').next().unwrap_or("/") }
fn default_path(u: &Url) -> String {
    let p = path_of(u);
    if !p.starts_with('/') { return "/".into(); }
    match p.rfind('/') { Some(0) | None => "/".into(), Some(i) => p[..i].into() }
}
fn path_match(req: &str, cp: &str) -> bool {
    req == cp || (req.starts_with(cp) && (cp.ends_with('/') || req.as_bytes().get(cp.len()) == Some(&b'/')))
}

impl Jar {
    pub fn new() -> Jar { Jar::default() }
    pub fn len(&self) -> usize { self.v.len() }
    pub fn is_empty(&self) -> bool { self.v.is_empty() }
    pub fn cookies(&self) -> &[Cookie] { &self.v }
    pub fn clear(&mut self) { self.v.clear(); }

    /// Um cabeçalho `Set-Cookie` recebido de `url` no instante `now` (s desde 1970; 0 = relógio desconhecido: as que
    /// têm data viram cookies da sessão). Devolve se guardou (ou apagou) alguma.
    pub fn store(&mut self, url: &Url, header: &str, now: u64) -> bool {
        if header.len() > MAX_BYTES { return false; }
        let mut parts = header.split(';');
        let Some((name, value)) = parts.next().and_then(|nv| nv.split_once('=')) else { return false };
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() || name.bytes().any(|b| b <= b' ' || b == 0x7f || b"()<>@,;:\\\"/[]?={}".contains(&b)) { return false; }
        if value.bytes().any(|b| b < 0x20 || b == 0x7f) { return false; }
        let host = url.host.as_str();
        let (mut domain, mut path, mut secure, mut http_only, mut same_site) = (None::<String>, None::<String>, false, false, String::new());
        let (mut expires, mut max_age) = (None::<u64>, None::<i64>);
        for a in parts {
            let (k, v) = match a.split_once('=') { Some((k, v)) => (k.trim(), v.trim()), None => (a.trim(), "") };
            match k.to_ascii_lowercase().as_str() {
                "domain" if !v.is_empty() => domain = Some(v.trim_start_matches('.').to_ascii_lowercase()),
                "path" if v.starts_with('/') => path = Some(v.into()),
                "secure" => secure = true,
                "httponly" => http_only = true,
                "samesite" => same_site = v.to_ascii_lowercase(),
                "max-age" => max_age = v.parse::<i64>().ok(),
                "expires" => expires = parse_http_date(v),
                _ => {}
            }
        }
        if secure && !url.tls { return false; } // só um site https pode criar uma cookie Secure
        let host_only = domain.is_none();
        let dom = match domain {
            Some(d) => {
                if !domain_match(host, &d) { return false; }
                if PUBLIC.contains(&d.as_str()) && d != host { return false; }
                if !d.contains('.') && d != host { return false; }
                d
            }
            None => String::from(host),
        };
        let path = path.unwrap_or_else(|| default_path(url));
        if name.starts_with("__Secure-") && !secure { return false; }
        if name.starts_with("__Host-") && (!secure || !host_only || path != "/") { return false; }
        // Max-Age vence o Expires; sem relógio, data vira cookie da sessão (mas Max-Age<=0 ainda apaga)
        let exp = match (max_age, expires) {
            (Some(s), _) if s <= 0 => Some(0),
            (Some(s), _) => (now > 0).then(|| now.saturating_add(s as u64)),
            (None, Some(t)) => (now > 0).then_some(t),
            (None, None) => None,
        };
        let pos = self.v.iter().position(|c| c.name == name && c.domain == dom && c.path == path);
        if exp.is_some_and(|t| t <= now) {
            if let Some(i) = pos { self.v.remove(i); return true; }
            return false;
        }
        self.serial += 1;
        let serial = pos.map_or(self.serial, |i| self.v[i].serial); // trocar o valor mantém a idade
        let c = Cookie { name: name.into(), value: value.into(), domain: dom.clone(), host_only, path, secure, http_only, same_site, expires: exp, serial };
        match pos { Some(i) => self.v[i] = c, None => self.v.push(c) }
        self.evict(&dom);
        true
    }

    fn evict(&mut self, dom: &str) {
        while self.v.iter().filter(|c| c.domain == dom).count() > MAX_PER_DOMAIN {
            if let Some(i) = self.v.iter().enumerate().filter(|(_, c)| c.domain == dom).min_by_key(|(_, c)| c.serial).map(|(i, _)| i) { self.v.remove(i); }
        }
        while self.v.len() > MAX_TOTAL {
            if let Some(i) = self.v.iter().enumerate().min_by_key(|(_, c)| c.serial).map(|(i, _)| i) { self.v.remove(i); }
        }
    }

    fn matching(&self, url: &Url, now: u64, include_http_only: bool) -> Vec<&Cookie> {
        let p = path_of(url);
        let mut m: Vec<&Cookie> = self.v.iter().filter(|c| {
            (if c.host_only { url.host == c.domain } else { domain_match(&url.host, &c.domain) })
                && path_match(p, &c.path)
                && (!c.secure || url.tls)
                && (include_http_only || !c.http_only)
                && c.expires.is_none_or(|t| now == 0 || t > now)
        }).collect();
        m.sort_by(|a, b| b.path.len().cmp(&a.path.len()).then(a.serial.cmp(&b.serial)));
        m
    }

    /// Valor do cabeçalho `Cookie` para um pedido a `url` (`None` = nenhuma).
    pub fn header(&self, url: &Url, now: u64) -> Option<String> {
        let m = self.matching(url, now, true);
        if m.is_empty() { return None; }
        let mut s = String::new();
        for c in m { if !s.is_empty() { s.push_str("; "); } s.push_str(&c.name); s.push('='); s.push_str(&c.value); }
        Some(s)
    }
    /// O que `document.cookie` mostra para `url` (sem as `HttpOnly`).
    pub fn for_script(&self, url: &Url, now: u64) -> String {
        let m = self.matching(url, now, false);
        let mut s = String::new();
        for c in m { if !s.is_empty() { s.push_str("; "); } s.push_str(&c.name); s.push('='); s.push_str(&c.value); }
        s
    }
    /// Tira as vencidas.
    pub fn expire(&mut self, now: u64) { if now > 0 { self.v.retain(|c| c.expires.is_none_or(|t| t > now)); } }

    /// C24 (N2): as cookies **persistentes** (com data) em texto, uma por linha, campos separados por TAB:
    /// `domínio  host_only  caminho  secure  http_only  vence  nome  valor  same_site`. As da sessão não vão para o disco.
    pub fn to_text(&self, now: u64) -> String {
        let mut s = String::from("# cookies do Fer (net-svc). Valem como senhas: nao compartilhe este arquivo.\n");
        for c in self.v.iter().filter(|c| c.expires.is_some_and(|t| now == 0 || t > now)) {
            s.push_str(&alloc::format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", c.domain, c.host_only as u8, c.path, c.secure as u8, c.http_only as u8, c.expires.unwrap_or(0), c.name, c.value, c.same_site));
        }
        s
    }
    /// Lê o que `to_text` gravou (linhas estragadas ou vencidas são puladas).
    pub fn load_text(&mut self, text: &str, now: u64) -> usize {
        let mut n = 0;
        for l in text.lines() {
            if l.starts_with('#') || l.trim().is_empty() { continue; }
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 8 { continue; }
            let Ok(exp) = f[5].parse::<u64>() else { continue };
            if now > 0 && exp <= now { continue; }
            if f[6].is_empty() || f[0].is_empty() || !f[2].starts_with('/') || f[7].bytes().any(|b| b < 0x20 || b == 0x7f) { continue; }
            self.serial += 1;
            self.v.push(Cookie { domain: f[0].into(), host_only: f[1] == "1", path: f[2].into(), secure: f[3] == "1", http_only: f[4] == "1", expires: Some(exp),
                name: f[6].into(), value: f[7].into(), same_site: f.get(8).copied().unwrap_or("").into(), serial: self.serial });
            n += 1;
        }
        let doms: Vec<String> = self.v.iter().map(|c| c.domain.clone()).collect();
        for d in doms { self.evict(&d); }
        n
    }
}

/// Data HTTP (`Sun, 06 Nov 1994 08:49:37 GMT`, e as variantes que os servidores mandam: `-` entre as partes, ano de
/// 2 dígitos, dia da semana por extenso) em s desde 1970. `None` se não der para ler.
pub fn parse_http_date(s: &str) -> Option<u64> {
    let toks: Vec<&str> = s.split(|c: char| c == ' ' || c == '-' || c == ',' || c == '\t').filter(|t| !t.is_empty()).collect();
    let (mut day, mut mon, mut year, mut hms) = (None, None, None, None);
    for t in toks {
        if hms.is_none() && t.contains(':') {
            let mut it = t.split(':').map(|x| x.parse::<u64>().ok());
            if let (Some(Some(h)), Some(Some(m)), Some(Some(sec))) = (it.next(), it.next(), it.next()) { if h < 24 && m < 60 && sec < 61 { hms = Some(h * 3600 + m * 60 + sec); continue; } }
        }
        if mon.is_none() && t.len() >= 3 {
            const M: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
            if let Some(i) = M.iter().position(|m| t[..3].eq_ignore_ascii_case(m)) { mon = Some(i as u64 + 1); continue; }
        }
        if t.bytes().all(|b| b.is_ascii_digit()) {
            let n: u64 = t.parse().ok()?;
            if day.is_none() && t.len() <= 2 && (1..=31).contains(&n) { day = Some(n); continue; }
            if year.is_none() && (t.len() == 2 || t.len() == 4) { year = Some(if t.len() == 2 { if n < 70 { 2000 + n } else { 1900 + n } } else { n }); continue; }
        }
    }
    let (d, m, y, hms) = (day?, mon?, year?, hms?);
    if y < 1601 { return None; }
    // dias desde 1970 (algoritmo de Howard Hinnant)
    let (y2, m2) = if m <= 2 { (y as i64 - 1, m as i64 + 9) } else { (y as i64, m as i64 - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    if days < 0 { return Some(0); }
    Some(days as u64 * 86400 + hms)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Url { Url::parse(s).unwrap() }
    const NOW: u64 = 1_793_795_415; // 2026

    #[test]
    fn datas_http_nos_formatos_que_os_servidores_mandam() {
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
        assert_eq!(parse_http_date("Sunday, 06-Nov-94 08:49:37 GMT"), Some(784111777));
        assert_eq!(parse_http_date("Sun Nov  6 08:49:37 1994"), Some(784111777));
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_http_date("amanhã"), None);
    }

    #[test]
    fn dominio_caminho_secure_e_httponly() {
        let mut j = Jar::new();
        let g = u("https://www.google.com.br/search?q=x");
        assert!(j.store(&g, "NID=abc; Domain=.google.com.br; Path=/; Secure; HttpOnly; Max-Age=3600", NOW));
        assert!(j.store(&g, "pref=1", NOW)); // host only, caminho padrão "/"
        assert!(!j.store(&g, "x=1; Domain=com.br", NOW), "sufixo público");
        assert!(!j.store(&g, "x=1; Domain=example.com", NOW), "outro domínio");
        assert!(!j.store(&u("http://a.example.com/"), "s=1; Secure", NOW), "Secure só por https");
        assert_eq!(j.header(&u("https://mail.google.com.br/"), NOW).as_deref(), Some("NID=abc"));
        assert_eq!(j.header(&u("http://www.google.com.br/"), NOW).as_deref(), Some("pref=1"), "a Secure não vai por http");
        assert_eq!(j.header(&g, NOW).as_deref(), Some("NID=abc; pref=1"));
        assert_eq!(j.for_script(&g, NOW), "pref=1", "HttpOnly fica fora do document.cookie");
        assert!(j.store(&u("https://h.com/a/b/c.html"), "k=v", NOW));
        assert_eq!(j.header(&u("https://h.com/a/b/x"), NOW).as_deref(), Some("k=v"));
        assert_eq!(j.header(&u("https://h.com/a/bx"), NOW), None, "caminho padrão /a/b não casa /a/bx");
        assert_eq!(j.header(&u("https://h.com/"), NOW), None);
    }

    #[test]
    fn c24_so_as_persistentes_vao_para_o_disco_e_voltam_iguais() {
        let mut j = Jar::new();
        let h = u("https://h.com/a/");
        j.store(&h, "sessao=1", NOW);
        j.store(&h, "fica=2; Max-Age=3600; Secure; HttpOnly; SameSite=Lax", NOW);
        j.store(&u("https://x.h.com/"), "dom=3; Domain=h.com; Path=/; Max-Age=60", NOW);
        let t = j.to_text(NOW);
        assert!(!t.contains("sessao"), "a da sessão não vai para o disco");
        let mut k = Jar::new();
        assert_eq!(k.load_text(&t, NOW), 2);
        assert_eq!(k.header(&u("https://h.com/a/x"), NOW).as_deref(), Some("fica=2; dom=3"));
        assert_eq!(k.for_script(&u("https://h.com/a/x"), NOW), "dom=3");
        assert_eq!(k.load_text(&t, NOW + 100_000), 0, "vencidas não voltam");
        assert_eq!(Jar::new().load_text("lixo\n\t\t\n", NOW), 0);
    }

    #[test]
    fn vencer_apagar_trocar_e_prefixos() {
        let mut j = Jar::new();
        let h = u("https://h.com/");
        j.store(&h, "a=1; Max-Age=10", NOW);
        j.store(&h, "b=2; Expires=Thu, 01 Jan 2099 00:00:00 GMT", NOW);
        assert_eq!(j.header(&h, NOW).as_deref(), Some("a=1; b=2"));
        assert_eq!(j.header(&h, NOW + 11).as_deref(), Some("b=2"), "a venceu");
        j.store(&h, "b=3", NOW);
        assert_eq!(j.len(), 2, "trocar o valor não duplica");
        j.store(&h, "b=; Max-Age=0", NOW);
        assert_eq!(j.header(&h, NOW).as_deref(), Some("a=1"));
        assert!(!j.store(&h, "__Host-x=1; Secure; Path=/app", NOW));
        assert!(!j.store(&h, "__Secure-x=1", NOW));
        assert!(j.store(&h, "__Host-x=1; Secure; Path=/", NOW));
        // tetos
        for i in 0..80 { j.store(&h, &alloc::format!("c{i}=v"), NOW); }
        assert_eq!(j.cookies().iter().filter(|c| c.domain == "h.com").count(), MAX_PER_DOMAIN);
        assert!(j.header(&h, NOW).unwrap().contains("c79=v"), "as mais novas ficam");
    }
}
