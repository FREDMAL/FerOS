use super::*;
use proto::*;

#[test]
fn parses_http_urls_with_defaults_and_ports() {
    let u = Url::parse("http://Example.COM").unwrap();
    assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("example.com", 80, "/"));
    let u = Url::parse("  http://10.0.2.2:8000/a/b.txt?x=1#frag ").unwrap();
    assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("10.0.2.2", 8000, "/a/b.txt?x=1"));
    assert_eq!(u.ipv4(), Some([10, 0, 2, 2]));
    assert_eq!(u.host_header(), "10.0.2.2:8000");
    assert_eq!(Url::parse("http://a.com?q=1").unwrap().path, "/?q=1");
    assert_eq!(Url::parse("HTTP://a.com/").unwrap().host, "a.com");
    assert_eq!(Url::parse("http://a.com").unwrap().to_string(), "http://a.com/");
    let h = Url::parse("HTTPS://Www.Google.com.br").unwrap();
    assert_eq!((h.tls, h.host.as_str(), h.port, h.path.as_str()), (true, "www.google.com.br", 443, "/"));
    assert_eq!(h.host_header(), "www.google.com.br");
    assert_eq!(Url::parse("https://a.com:8443/x").unwrap().host_header(), "a.com:8443");
    assert_eq!(Url::parse("https://a.com:80/x").unwrap().host_header(), "a.com:80", "80 nao e padrao em https");
    assert_eq!(Url::parse("http://a.com:443/").unwrap().host_header(), "a.com:443");
    assert_eq!(Url::parse("https://a.com").unwrap().to_string(), "https://a.com/");
}

#[test]
fn refuses_other_schemes_and_dangerous_urls() {
    assert_eq!(Url::parse("ftp://x"), Err(UrlError::Scheme));
    assert_eq!(Url::parse("google.com"), Err(UrlError::Scheme));
    assert_eq!(Url::parse(""), Err(UrlError::Empty));
    assert_eq!(Url::parse("http://"), Err(UrlError::Host));
    assert_eq!(Url::parse("http://a.com:0/"), Err(UrlError::Port));
    assert_eq!(Url::parse("http://a.com:99999/"), Err(UrlError::Port));
    assert_eq!(Url::parse("http://u:p@a.com/"), Err(UrlError::Host));
    assert_eq!(Url::parse("http://a b.com/"), Err(UrlError::Host));
    assert_eq!(Url::parse("http://a.com/x y"), Err(UrlError::Host), "espaco no caminho = injecao de cabecalho");
    assert_eq!(Url::parse("http://a.com/x\r\nHost: evil"), Err(UrlError::Host));
    assert_eq!(Url::parse(&alloc::format!("http://a.com/{}", "x".repeat(MAX_URL))), Err(UrlError::TooLong));
    assert_eq!(Url::parse("http://a.com").unwrap().ipv4(), None);
    assert_eq!(Url::parse("http://1.2.3.256/").unwrap().ipv4(), None);
    assert_eq!(Url::parse("http://1.2.3/").unwrap().ipv4(), None);
}

#[test]
fn request_is_http11_close_with_host_gzip_and_cookies() {
    let r = String::from_utf8(build_request(&Url::parse("http://h.com:81/p?q").unwrap())).unwrap();
    assert!(r.starts_with("GET /p?q HTTP/1.1\r\nHost: h.com:81\r\n"), "{r}");
    assert!(r.contains("Connection: close\r\n") && r.contains("Accept-Encoding: gzip, deflate\r\n") && r.ends_with("\r\n\r\n"));
    assert!(!r.contains("Cookie:"));
    let r = String::from_utf8(crate::build_request_full(&Url::parse("https://h.com/").unwrap(), "GET", "", &[], Some("a=1; b=2"))).unwrap();
    assert!(r.contains("Cookie: a=1; b=2\r\n"));
    let r = String::from_utf8(crate::build_request_full(&Url::parse("https://h.com/").unwrap(), "GET", "", &[], Some("a=1\r\nEvil: x"))).unwrap();
    assert!(!r.contains("Evil"), "sem injeção de cabeçalho pela cookie");
}

#[test]
fn c23_cabecalho_chunked_gzip_cookies_e_url_longa() {
    let h = parse_head(b"HTTP/1.1 302 Found\r\nLocation: /x\r\nSet-Cookie: a=1; Path=/\r\nSet-Cookie: b=2\r\nTransfer-Encoding: chunked\r\nContent-Length: 9\r\nContent-Encoding: GZIP\r\n\r\n").unwrap().unwrap();
    assert!(h.chunked && h.content_length.is_none());
    assert_eq!(h.encoding, "gzip");
    assert_eq!(h.set_cookies, ["a=1; Path=/", "b=2"]);
    let longa = alloc::format!("https://consent.google.com/ml?continue={}", "x".repeat(1500));
    assert!(Url::parse(&longa).is_ok(), "endereços de 1,5 KiB passam");
    assert_eq!(Url::parse(&alloc::format!("https://a.b/{}", "x".repeat(9000))), Err(UrlError::TooLong));
    // e atravessam o IPC em pedaços
    let mut asm = crate::proto::Assembler::default();
    let mut got = None;
    for p in crate::proto::encode_req(9, 0, &longa) { got = asm.feed(&p).or(got); }
    assert_eq!(got.unwrap().url, longa);
    assert_eq!(crate::search_url("gatos fofos & cia"), "https://html.duckduckgo.com/html/?q=gatos+fofos+%26+cia");
}

#[test]
fn parses_response_heads_incrementally() {
    let full = b"HTTP/1.0 200 OK\r\nContent-Type: Text/HTML; charset=utf-8\r\nContent-Length: 5\r\n\r\nhello";
    assert!(parse_head(&full[..30]).is_none(), "incompleto");
    let h = parse_head(full).unwrap().unwrap();
    assert_eq!((h.status, h.content_length, h.content_type.as_str()), (200, Some(5), "text/html; charset=utf-8"));
    assert_eq!(&full[h.len..], b"hello");
    let r = parse_head(b"HTTP/1.1 301 Moved\r\nLocation: /novo\r\nContent-Disposition: attachment; filename=\"a b.zip\"\r\n\r\n").unwrap().unwrap();
    assert_eq!(r.location.as_deref(), Some("/novo"));
    assert_eq!(r.disposition_name.as_deref(), Some("a b.zip"));
    assert!(is_redirect(301) && is_redirect(308) && !is_redirect(200) && !is_redirect(304));
    assert!(parse_head(b"SMTP 220 hi\r\n\r\n").unwrap().is_err());
    assert!(parse_head(b"HTTP/1.1 abc\r\n\r\n").unwrap().is_err());
    assert!(parse_head(b"HTTP/1.1 99 x\r\n\r\n").unwrap().is_err());
    assert!(parse_head(&[b'a'; 20000]).unwrap().is_err(), "cabecalho gigante");
    assert!(parse_head(b"HTTP/1.1 200 OK\r\n\xff\r\n\r\n").unwrap().is_err(), "nao-UTF8");
}

#[test]
fn resolves_redirects() {
    let b = Url::parse("http://h.com:8080/dir/page.html?x").unwrap();
    assert_eq!(resolve(&b, "/abs").unwrap().to_string(), "http://h.com:8080/abs");
    assert_eq!(resolve(&b, "rel.html").unwrap().to_string(), "http://h.com:8080/dir/rel.html");
    assert_eq!(resolve(&b, "http://o.com/z").unwrap().to_string(), "http://o.com/z");
    assert_eq!(resolve(&b, "//o.com/z").unwrap().to_string(), "http://o.com/z");
    assert_eq!(resolve(&b, "https://o.com/z").unwrap().to_string(), "https://o.com/z", "http -> https pode");
    let s = Url::parse("https://s.com/dir/p").unwrap();
    assert_eq!(resolve(&s, "/x").unwrap().to_string(), "https://s.com/x", "mantem o esquema");
    assert_eq!(resolve(&s, "y").unwrap().to_string(), "https://s.com/dir/y");
    assert_eq!(resolve(&s, "//o.com/z").unwrap().to_string(), "https://o.com/z");
    assert_eq!(resolve(&s, "http://s.com/").unwrap_err(), UrlError::Scheme, "nunca rebaixa de https para http");
}

#[test]
fn download_names_are_safe() {
    let u = |s: &str| Url::parse(s).unwrap();
    assert_eq!(download_name(&u("http://h/a/b/arq.txt?x=1"), None, ""), "arq.txt");
    assert_eq!(download_name(&u("http://h/a/"), None, "text/html"), "h.html");
    assert_eq!(download_name(&u("http://h/stream?id=3"), None, "audio/ogg; codecs=vorbis"), "stream.ogg", "áudio sem extensão ganha a do tipo");
    assert_eq!(download_name(&u("http://h/x/faixa.ogg"), None, "audio/ogg"), "faixa.ogg");
    assert_eq!(download_name(&u("http://h/"), None, "audio/mpeg"), "h.mp3");
    assert_eq!(download_name(&u("http://www.a.com/"), None, "application/zip"), "www_a_com.bin");
    assert_eq!(download_name(&u("http://h/x"), Some("../../etc/passwd"), ""), "_.._etc_passwd", "sem barras: sem travessia");
    assert_eq!(download_name(&u("http://h/.."), None, "text/plain"), "h.txt");
    assert_eq!(download_name(&u("http://h/a%20b.txt"), None, ""), "a_20b.txt");
    let long = alloc::format!("http://h/{}.pdf", "n".repeat(100));
    let n = download_name(&u(&long), None, "");
    assert_eq!(n.len(), 40);
    assert!(n.ends_with(".pdf"));
    assert!(!n.contains('/') && !n.contains('\\') && !n.starts_with('.'));
}

#[test]
fn request_chunking_roundtrips_for_every_length() {
    for len in [0usize, 1, 57, 58, 59, 116, 117, 255] {
        let url: String = "u".repeat(len);
        let parts = encode_req(7, MODE_DOWNLOAD, &url);
        assert!(parts.iter().all(|p| p.len() <= 64));
        let mut a = Assembler::default();
        let mut out = None;
        for (i, p) in parts.iter().enumerate() {
            let r = a.feed(p);
            if i + 1 < parts.len() { assert!(r.is_none(), "so no ultimo pedaco"); } else { out = r; }
        }
        let r = out.unwrap();
        assert_eq!((r.id, r.mode, r.url.len()), (7, MODE_DOWNLOAD, len));
    }
}

#[test]
fn assembler_restarts_on_new_id_and_caps_length() {
    let mut a = Assembler::default();
    let first = encode_req(1, 0, &"a".repeat(100));
    assert!(a.feed(&first[0]).is_none());
    // um pedido novo (outro id) descarta o pela metade
    let second = encode_req(2, 0, "http://x/");
    let r = a.feed(&second[0]).unwrap();
    assert_eq!((r.id, r.url.as_str()), (2, "http://x/"));
    // pedacos demais: descartado, sem crescer sem limite
    let mut a = Assembler::default();
    let mut p = std::vec![0u8; 64];
    p[..4].copy_from_slice(&9u32.to_le_bytes());
    let mut got = None;
    for _ in 0..10 { got = a.feed(&p).or(got); }
    assert!(got.is_none());
    assert!(a.feed(&[1, 2]).is_none(), "curto demais");
}

#[test]
fn done_roundtrips_and_truncates_the_name() {
    let d = Done { id: 5, status: 200, error: E_TRUNCATED, size: 1234, name: "arquivo.bin".into() };
    assert_eq!(decode_done(&encode_done(&d)), Some(d));
    let big = Done { id: 1, status: 0, error: -1, size: 0, name: "n".repeat(100) };
    let w = encode_done(&big);
    assert!(w.len() <= 64);
    assert_eq!(decode_done(&w).unwrap().name.len(), 48);
    assert_eq!(decode_done(&[0; 5]), None);
}

#[test]
fn every_error_has_a_text_and_url_codes_roundtrip() {
    for e in [UrlError::Empty, UrlError::TooLong, UrlError::Scheme, UrlError::Host, UrlError::Port] {
        assert_eq!(UrlError::from_code(e.code()), Some(e));
        assert_ne!(error_text(e.code()), "Erro de rede");
    }
    for e in [E_NO_NIC, E_NO_LINK, E_DNS, E_CONNECT, E_TIMEOUT, E_PROTOCOL, E_FS, E_REDIRECTS, E_BUSY, E_TRUNCATED, E_TLS_UNAVAILABLE, E_TLS_CERT, E_TLS] {
        assert_ne!(error_text(e), "Erro de rede", "{e}");
    }
    assert_eq!(UrlError::from_code(77), None);
}

#[test]
fn form_values_are_percent_encoded() {
    assert_eq!(form_encode("ola mundo"), "ola+mundo");
    assert_eq!(form_encode("a&b=c?d#e/f"), "a%26b%3Dc%3Fd%23e%2Ff");
    assert_eq!(form_encode("ação"), "a%C3%A7%C3%A3o");
    assert_eq!(form_encode("AZaz09-_.~"), "AZaz09-_.~");
    assert_eq!(form_encode(""), "");
    assert_eq!(form_encode("%2B+"), "%252B%2B");
}


#[cfg(test)]
mod png_fit {
    use crate::image::*;
    fn crc(d: &[u8]) -> u32 { let mut c = 0xffff_ffffu32; for &b in d { c ^= b as u32; for _ in 0..8 { c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 }; } } !c }
    fn chunk(o: &mut Vec<u8>, ty: &[u8], d: &[u8]) { o.extend((d.len() as u32).to_be_bytes()); let mut x = ty.to_vec(); x.extend(d); o.extend(&x); o.extend(crc(&x).to_be_bytes()); }
    fn make(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut raw = Vec::new();
        for y in 0..h { raw.push(if y % 2 == 0 { 0 } else { 1 }); let mut prev = [0u8; 4];
            for x in 0..w { let p = f(x, y); if y % 2 == 0 { raw.extend(p); } else { for k in 0..4 { raw.push(p[k].wrapping_sub(prev[k])); } prev = p; } } }
        let mut o = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
        let mut ih = Vec::new(); ih.extend(w.to_be_bytes()); ih.extend(h.to_be_bytes()); ih.extend([8, 6, 0, 0, 0]);
        chunk(&mut o, b"IHDR", &ih);
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 1);
        for c in z.chunks(40000) { chunk(&mut o, b"IDAT", c); }
        chunk(&mut o, b"IEND", &[]);
        o
    }
    #[test]
    fn a_4k_png_opens_downscaled_and_matches_the_plain_decoder() {
        let png = make(3840, 2160, |x, y| [(x * 255 / 3839) as u8, (y * 255 / 2159) as u8, 90, 255]);
        let (img, orig) = decode_png_fit(&png, 1280, 720, 120_000_000).unwrap();
        assert_eq!(orig, (3840, 2160));
        assert_eq!((img.w, img.h), (1280, 720));
        let c = img.px[360 * 1280 + 640];
        let (r, g) = ((c >> 16) & 255, (c >> 8) & 255);
        assert!((r as i32 - 127).abs() <= 3 && (g as i32 - 127).abs() <= 3, "{r} {g}");
    }
    #[test]
    fn small_png_is_not_enlarged_and_keeps_exact_pixels() {
        let png = make(16, 8, |x, y| [x as u8 * 10, y as u8 * 20, 7, 255]);
        let (img, _) = decode_png_fit(&png, 1000, 1000, 1000).unwrap();
        assert_eq!((img.w, img.h), (16, 8));
        assert_eq!(img.px[3 * 16 + 5], 0xff00_0000 | (50 << 16) | (60 << 8) | 7);
        assert!(decode_png_fit(&png, 10, 10, 50).is_err());
    }
}

#[test]
fn fetch_specs_requests_with_bodies_and_redirect_rules() {
    let f = crate::FetchSpec { method: "POST".into(), content_type: "application/json".into(), url: "https://api.x/y?z=1".into(), headers: Vec::new() };
    assert_eq!(crate::FetchSpec::decode(&f.encode()), Some(f.clone()));
    // C24: cabeçalhos da página (Range) viajam; os proibidos (Cookie, Host, Sec-*) e as quebras de linha não
    let g = crate::FetchSpec { headers: alloc::vec![("Range".into(), "bytes=0-1023".into()), ("Cookie".into(), "roubo=1".into()), ("Sec-Fetch-Mode".into(), "x".into()), ("X-Ok".into(), "a\r\nHost: evil".into())], ..f.clone() };
    let d = crate::FetchSpec::decode(&g.encode()).unwrap();
    assert_eq!(d.headers, alloc::vec![(String::from("Range"), String::from("bytes=0-1023"))]);
    let r = String::from_utf8(crate::build_request_h(&Url::parse("https://v.x/a.mp4").unwrap(), "GET", "", &[], None, &d.headers, true)).unwrap();
    assert!(r.contains("Range: bytes=0-1023\r\n") && !r.contains("Connection: close"), "{r}");
    assert!(crate::FetchSpec::decode("PO ST\x1f\x1fhttp://a").is_none());
    assert!(crate::FetchSpec::decode("GET\x1fx\r\nEvil: 1\x1fhttp://a").is_none(), "sem injeção de cabeçalho");
    let u = crate::Url::parse("http://api.x/y").unwrap();
    let r = String::from_utf8(crate::build_request_ex(&u, "POST", "application/json", b"{\"a\":1}")).unwrap();
    assert!(r.starts_with("POST /y HTTP/1.1\r\nHost: api.x\r\n"), "{r}");
    assert!(r.contains("Content-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}"), "{r}");
    assert!(!String::from_utf8(crate::build_request(&u)).unwrap().contains("Content-Length"));
    assert_eq!(f.after_redirect(302).method, "GET");
    assert_eq!(f.after_redirect(307).method, "POST");
    assert_eq!(crate::proto::cache_path(7), "/cache/r7.bin");
}

#[test]
fn c23_meta_refresh_fora_do_noscript() {
    use crate::html::meta_refresh;
    assert_eq!(meta_refresh(b"<html><head><meta http-equiv=\"refresh\" content=\"0; url=/resultados?q=a\"></head>"), Some((0, "/resultados?q=a".into())));
    assert_eq!(meta_refresh(b"<meta HTTP-EQUIV='Refresh' CONTENT='5;URL=https://x.y/z'>"), Some((5, "https://x.y/z".into())));
    assert_eq!(meta_refresh(b"<meta http-equiv=refresh content=30>"), Some((30, "".into())));
    assert_eq!(meta_refresh(b"<noscript><meta content=\"0;url=/httpservice/retry/enablejs\" http-equiv=\"refresh\"></noscript>"), None, "quem roda JS ignora o noscript");
    assert_eq!(meta_refresh(b"<head><title>x</title></head><body><p>meta http-equiv refresh</p>"), None);
}
