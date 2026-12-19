//! C24 (N2): o cliente HTTP/2 do Fer contra um servidor de OUTRA implementação (a biblioteca `h2` do Python, por TCP
//! local, sem TLS): três fluxos ao mesmo tempo, um corpo de 3 MiB passando pelo controle de fluxo (o servidor só manda
//! quando a nossa janela deixa), um POST com corpo e as `Set-Cookie`. Pulado (com aviso) se não houver Python com `h2`.
use netcore::h2::{to_head, Conn};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn cliente_h2_contra_servidor_h2_de_verdade() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/h2_servidor.py");
    let Ok(mut srv) = Command::new("python3").arg(script).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() else { eprintln!("sem python3: pulado"); return };
    let mut line = String::new();
    BufReader::new(srv.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let Ok(port) = line.trim().parse::<u16>() else {
        let mut e = String::new(); srv.stderr.take().unwrap().read_to_string(&mut e).ok();
        eprintln!("servidor h2 não subiu (falta `pip install h2`?): {e}"); return;
    };
    let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    let mut out = Vec::new();
    let mut c = Conn::new(&mut out);
    let auth = format!("127.0.0.1:{port}");
    let hs = vec![("user-agent".to_string(), "Fer".to_string())];
    let a = c.request("GET", "http", &auth, "/pequeno", &hs, &[], &mut out).unwrap();
    let b = c.request("GET", "http", &auth, "/grande", &hs, &[], &mut out).unwrap();
    let eco: Vec<u8> = (0..100_000u32).map(|i| b'a' + (i % 26) as u8).collect();
    let e = c.request("POST", "http", &auth, "/eco", &hs, &eco, &mut out).unwrap();
    tcp.write_all(&out).unwrap();
    let (mut corpo_b, mut corpo_e, mut corpo_a) = (Vec::new(), Vec::new(), Vec::new());
    let t0 = Instant::now();
    let mut buf = vec![0u8; 65536];
    while !(c.stream(a).is_some_and(|s| s.done) && c.stream(b).is_some_and(|s| s.done) && c.stream(e).is_some_and(|s| s.done)) {
        assert!(t0.elapsed() < Duration::from_secs(20), "travou (controle de fluxo?) com {} bytes do grande", corpo_b.len());
        match tcp.read(&mut buf) {
            Ok(0) => panic!("o servidor fechou"),
            Ok(n) => { out.clear(); c.feed(&buf[..n], &mut out).unwrap(); if !out.is_empty() { tcp.write_all(&out).unwrap(); } }
            Err(_) => {}
        }
        corpo_a.extend(c.take_body(a)); corpo_b.extend(c.take_body(b)); corpo_e.extend(c.take_body(e));
    }
    assert_eq!(String::from_utf8(corpo_a).unwrap(), "olá do servidor h2");
    let grande: Vec<u8> = (0..3 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
    assert!(corpo_b == grande, "3 MiB iguais ({} recebidos)", corpo_b.len());
    assert_eq!(corpo_e, eco, "POST de 100 KB ecoado (passou da janela inicial de 64 KiB do servidor)");
    let h = to_head(c.stream(b).unwrap());
    assert_eq!((h.status, h.content_length, h.set_cookies.len()), (200, Some(3 * 1024 * 1024), 1));
    println!("h2: 3 fluxos, {} bytes, em {:?}", 3 * 1024 * 1024 + 100_000, t0.elapsed());
    drop(tcp);
    let _ = srv.wait();
}
