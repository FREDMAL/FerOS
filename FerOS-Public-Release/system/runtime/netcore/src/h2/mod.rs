//! C24 (navegador, etapa N2): **HTTP/2** (RFC 9113), o cliente de UMA conexão, sem tocar em socket: quem chama passa
//! os bytes que chegaram (`feed`) e manda os que este módulo põe em `out`. Assim o mesmo código roda no `net-svc` (sobre
//! o TLS com ALPN `h2`) e nos testes do host (sobre um TCP local contra um servidor HTTP/2 de verdade).
//!
//! * Prefácio, `SETTINGS` (sem push; janela inicial de 1 MiB por fluxo e 16 MiB na conexão), `ACK` dos do servidor.
//! * Pedido: `HEADERS` (HPACK, [`hpack::encode`]) e `DATA` do corpo, dentro da janela e do tamanho de quadro do
//!   servidor.
//! * Resposta: `HEADERS` + `CONTINUATION` (HPACK completo), `DATA` com enchimento, `WINDOW_UPDATE` devolvendo a janela
//!   quando metade foi consumida, `RST_STREAM`, `GOAWAY`, `PING` (responde), `PRIORITY` (ignora), `PUSH_PROMISE`
//!   (proibido: desligamos o push, então é erro de protocolo).
//! * Vários fluxos ao mesmo tempo na mesma conexão (ids ímpares 1, 3, 5...).
pub mod hpack;
mod tables;

use alloc::string::String;
use alloc::vec::Vec;

pub const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const DATA: u8 = 0; const HEADERS: u8 = 1; const PRIORITY: u8 = 2; const RST_STREAM: u8 = 3; const SETTINGS: u8 = 4;
const PUSH_PROMISE: u8 = 5; const PING: u8 = 6; const GOAWAY: u8 = 7; const WINDOW_UPDATE: u8 = 8; const CONTINUATION: u8 = 9;
const END_STREAM: u8 = 0x1; const ACK: u8 = 0x1; const END_HEADERS: u8 = 0x4; const PADDED: u8 = 0x8; const PRIO: u8 = 0x20;
/// Nossa janela por fluxo e na conexão.
pub const OUR_WINDOW: u32 = 1 << 20;
pub const OUR_CONN_WINDOW: u32 = 16 << 20;
/// Maior quadro que aceitamos (o padrão do protocolo).
pub const OUR_MAX_FRAME: usize = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum H2Error { Protocol(&'static str), Hpack(hpack::HpackError), FrameSize, Flow, GoneAway(u32) }

/// Um fluxo (um pedido) e o que já chegou da resposta.
#[derive(Clone, Debug, Default)]
pub struct Stream {
    pub id: u32,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Corpo que chegou e ainda não foi tirado (`take_body`).
    pub body: Vec<u8>,
    pub received: u64,
    pub done: bool,
    pub reset: Option<u32>,
    send_window: i64,
    recv_unacked: u32,
    pending_body: Vec<u8>,
}

pub struct Conn {
    dec: hpack::Decoder,
    buf: Vec<u8>,
    streams: Vec<Stream>,
    next_id: u32,
    peer_initial_window: i64,
    peer_max_frame: usize,
    peer_max_streams: u32,
    conn_send_window: i64,
    conn_recv_unacked: u32,
    /// Bloco de cabeçalhos em montagem (HEADERS sem END_HEADERS + CONTINUATIONs): fluxo, bytes, END_STREAM.
    hblock: Option<(u32, Vec<u8>, bool)>,
    pub goaway: Option<u32>,
    pub settings_acked: bool,
}

fn frame(out: &mut Vec<u8>, ty: u8, flags: u8, id: u32, payload: &[u8]) {
    let n = payload.len() as u32;
    out.extend_from_slice(&[(n >> 16) as u8, (n >> 8) as u8, n as u8, ty, flags]);
    out.extend_from_slice(&(id & 0x7fff_ffff).to_be_bytes());
    out.extend_from_slice(payload);
}

impl Conn {
    /// Abre a conexão: põe em `out` o prefácio, os nossos `SETTINGS` e o aumento da janela da conexão.
    pub fn new(out: &mut Vec<u8>) -> Conn {
        out.extend_from_slice(PREFACE);
        let mut s = Vec::new();
        for (k, v) in [(0x2u16, 0u32), (0x4, OUR_WINDOW), (0x5, OUR_MAX_FRAME as u32), (0x6, 256 * 1024)] { s.extend_from_slice(&k.to_be_bytes()); s.extend_from_slice(&v.to_be_bytes()); }
        frame(out, SETTINGS, 0, 0, &s);
        frame(out, WINDOW_UPDATE, 0, 0, &(OUR_CONN_WINDOW - 65_535).to_be_bytes());
        Conn { dec: hpack::Decoder::new(4096), buf: Vec::new(), streams: Vec::new(), next_id: 1, peer_initial_window: 65_535, peer_max_frame: 16_384, peer_max_streams: 100,
            conn_send_window: 65_535, conn_recv_unacked: 0, hblock: None, goaway: None, settings_acked: false }
    }
    /// Cabe mais um pedido agora?
    pub fn can_open(&self) -> bool { self.goaway.is_none() && (self.streams.iter().filter(|s| !s.done && s.reset.is_none()).count() as u32) < self.peer_max_streams && self.next_id < 0x7fff_fff0 }
    pub fn stream(&self, id: u32) -> Option<&Stream> { self.streams.iter().find(|s| s.id == id) }
    fn stream_mut(&mut self, id: u32) -> Option<&mut Stream> { self.streams.iter_mut().find(|s| s.id == id) }
    /// Tira o corpo que já chegou do fluxo `id` (resposta em fluxo).
    pub fn take_body(&mut self, id: u32) -> Vec<u8> { self.stream_mut(id).map(|s| core::mem::take(&mut s.body)).unwrap_or_default() }
    /// Esquece um fluxo terminado.
    pub fn forget(&mut self, id: u32) { self.streams.retain(|s| s.id != id); }

    /// Um pedido. `headers` = os normais, já em minúsculas (`user-agent`, `cookie`...). Devolve o id do fluxo.
    pub fn request(&mut self, method: &str, scheme: &str, authority: &str, path: &str, headers: &[(String, String)], body: &[u8], out: &mut Vec<u8>) -> Result<u32, H2Error> {
        if !self.can_open() { return Err(H2Error::Protocol("sem vaga para outro fluxo")); }
        let id = self.next_id;
        self.next_id += 2;
        let mut list: Vec<(&str, &str)> = alloc::vec![(":method", method), (":scheme", scheme), (":authority", authority), (":path", path)];
        for (k, v) in headers {
            // cabeçalhos de conexão não existem no HTTP/2 (RFC 9113 §8.2.2)
            if matches!(k.as_str(), "connection" | "keep-alive" | "proxy-connection" | "transfer-encoding" | "upgrade" | "host") { continue; }
            list.push((k.as_str(), v.as_str()));
        }
        let mut block = Vec::new();
        hpack::encode(&list, &mut block);
        let mut first = true;
        let chunks: Vec<&[u8]> = if block.is_empty() { alloc::vec![&block[..]] } else { block.chunks(self.peer_max_frame).collect() };
        let last = chunks.len() - 1;
        for (i, c) in chunks.into_iter().enumerate() {
            let mut fl = if i == last { END_HEADERS } else { 0 };
            if first && body.is_empty() { fl |= END_STREAM; }
            frame(out, if first { HEADERS } else { CONTINUATION }, fl, id, c);
            first = false;
        }
        self.streams.push(Stream { id, send_window: self.peer_initial_window, pending_body: body.to_vec(), done: false, ..Stream::default() });
        self.pump_body(out);
        Ok(id)
    }

    /// Manda o que der dos corpos pendentes (janelas e tamanho de quadro do servidor).
    fn pump_body(&mut self, out: &mut Vec<u8>) {
        let maxf = self.peer_max_frame;
        for i in 0..self.streams.len() {
            while !self.streams[i].pending_body.is_empty() {
                let room = self.conn_send_window.min(self.streams[i].send_window).min(maxf as i64);
                if room <= 0 { break; }
                let n = (room as usize).min(self.streams[i].pending_body.len());
                let chunk: Vec<u8> = self.streams[i].pending_body.drain(..n).collect();
                let end = self.streams[i].pending_body.is_empty();
                frame(out, DATA, if end { END_STREAM } else { 0 }, self.streams[i].id, &chunk);
                self.conn_send_window -= n as i64;
                self.streams[i].send_window -= n as i64;
            }
        }
    }

    /// Bytes que chegaram do servidor; as respostas (ACKs, janelas, PING) vão para `out`.
    pub fn feed(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<(), H2Error> {
        self.buf.extend_from_slice(input);
        let mut at = 0;
        loop {
            let b = &self.buf[at..];
            if b.len() < 9 { break; }
            let len = ((b[0] as usize) << 16) | ((b[1] as usize) << 8) | b[2] as usize;
            if len > OUR_MAX_FRAME { return Err(H2Error::FrameSize); }
            if b.len() < 9 + len { break; }
            let (ty, flags) = (b[3], b[4]);
            let id = u32::from_be_bytes([b[5], b[6], b[7], b[8]]) & 0x7fff_ffff;
            let payload = b[9..9 + len].to_vec();
            at += 9 + len;
            self.frame_in(ty, flags, id, &payload, out)?;
        }
        self.buf.drain(..at);
        self.pump_body(out);
        Ok(())
    }

    fn frame_in(&mut self, ty: u8, flags: u8, id: u32, p: &[u8], out: &mut Vec<u8>) -> Result<(), H2Error> {
        // durante um bloco de cabeçalhos só pode vir CONTINUATION do mesmo fluxo
        if let Some((hid, _, _)) = &self.hblock { if ty != CONTINUATION || id != *hid { return Err(H2Error::Protocol("quadro no meio de um bloco de cabeçalhos")); } }
        match ty {
            DATA => {
                if id == 0 { return Err(H2Error::Protocol("DATA no fluxo 0")); }
                let data = unpad(flags, p)?;
                self.conn_recv_unacked += p.len() as u32;
                if self.conn_recv_unacked > OUR_CONN_WINDOW { return Err(H2Error::Flow); }
                let mut ack_stream = None;
                if let Some(s) = self.stream_mut(id) {
                    s.body.extend_from_slice(data);
                    s.received += data.len() as u64;
                    s.recv_unacked += p.len() as u32;
                    if flags & END_STREAM != 0 { s.done = true; } else if s.recv_unacked >= OUR_WINDOW / 2 { ack_stream = Some(s.recv_unacked); s.recv_unacked = 0; }
                }
                if let Some(n) = ack_stream { frame(out, WINDOW_UPDATE, 0, id, &n.to_be_bytes()); }
                if self.conn_recv_unacked >= OUR_CONN_WINDOW / 2 { frame(out, WINDOW_UPDATE, 0, 0, &self.conn_recv_unacked.to_be_bytes()); self.conn_recv_unacked = 0; }
            }
            HEADERS => {
                if id == 0 { return Err(H2Error::Protocol("HEADERS no fluxo 0")); }
                let mut q = unpad(flags, p)?;
                if flags & PRIO != 0 { q = q.get(5..).ok_or(H2Error::FrameSize)?; }
                let end_stream = flags & END_STREAM != 0;
                if flags & END_HEADERS != 0 { self.headers_done(id, q, end_stream)?; } else { self.hblock = Some((id, q.to_vec(), end_stream)); }
            }
            CONTINUATION => {
                let Some((hid, mut blk, es)) = self.hblock.take() else { return Err(H2Error::Protocol("CONTINUATION sem HEADERS")) };
                blk.extend_from_slice(p);
                if blk.len() > 256 * 1024 { return Err(H2Error::Protocol("bloco de cabeçalhos grande demais")); }
                if flags & END_HEADERS != 0 { self.headers_done(hid, &blk, es)?; } else { self.hblock = Some((hid, blk, es)); }
            }
            PRIORITY => {}
            RST_STREAM => { let code = p.get(0..4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).unwrap_or(0); if let Some(s) = self.stream_mut(id) { s.reset = Some(code); s.done = true; } }
            SETTINGS => {
                if id != 0 || p.len() % 6 != 0 { return Err(H2Error::FrameSize); }
                if flags & ACK != 0 { self.settings_acked = true; return Ok(()); }
                for s in p.chunks(6) {
                    let k = u16::from_be_bytes([s[0], s[1]]);
                    let v = u32::from_be_bytes([s[2], s[3], s[4], s[5]]);
                    match k {
                        0x3 => self.peer_max_streams = v,
                        0x4 => {
                            if v > 0x7fff_ffff { return Err(H2Error::Flow); }
                            let d = v as i64 - self.peer_initial_window;
                            for st in &mut self.streams { st.send_window += d; }
                            self.peer_initial_window = v as i64;
                        }
                        0x5 => { if !(16_384..=16_777_215).contains(&v) { return Err(H2Error::Protocol("SETTINGS_MAX_FRAME_SIZE inválido")); } self.peer_max_frame = v as usize; }
                        _ => {}
                    }
                }
                frame(out, SETTINGS, ACK, 0, &[]);
            }
            PUSH_PROMISE => return Err(H2Error::Protocol("PUSH_PROMISE com o push desligado")),
            PING => { if flags & ACK == 0 { if p.len() != 8 { return Err(H2Error::FrameSize); } frame(out, PING, ACK, 0, p); } }
            GOAWAY => {
                let last = p.get(0..4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]) & 0x7fff_ffff).unwrap_or(0);
                self.goaway = Some(last);
                // fluxos depois do último aceito nunca serão respondidos
                for s in self.streams.iter_mut().filter(|s| s.id > last && !s.done) { s.reset = Some(7); s.done = true; }
            }
            WINDOW_UPDATE => {
                let inc = p.get(0..4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]) & 0x7fff_ffff).ok_or(H2Error::FrameSize)? as i64;
                if inc == 0 { return Err(H2Error::Protocol("WINDOW_UPDATE de 0")); }
                if id == 0 { self.conn_send_window += inc; } else if let Some(s) = self.stream_mut(id) { s.send_window += inc; }
            }
            _ => {} // tipos desconhecidos são ignorados (§5.5)
        }
        Ok(())
    }

    fn headers_done(&mut self, id: u32, block: &[u8], end_stream: bool) -> Result<(), H2Error> {
        let hs = self.dec.decode(block).map_err(H2Error::Hpack)?;
        let Some(s) = self.stream_mut(id) else { return Ok(()) };
        let status = hs.iter().find(|(k, _)| k == ":status").and_then(|(_, v)| v.parse::<u16>().ok());
        match status {
            // 1xx: resposta informativa, a de verdade vem depois
            Some(st) if (100..200).contains(&st) => {}
            Some(st) => { s.status = st; s.headers = hs.into_iter().filter(|(k, _)| !k.starts_with(':')).collect(); }
            None if s.status != 0 => s.headers.extend(hs), // trailers
            None => return Err(H2Error::Protocol("resposta sem :status")),
        }
        if end_stream { s.done = true; }
        Ok(())
    }
}

fn unpad(flags: u8, p: &[u8]) -> Result<&[u8], H2Error> {
    if flags & PADDED == 0 { return Ok(p); }
    let pad = *p.first().ok_or(H2Error::FrameSize)? as usize;
    if pad + 1 > p.len() { return Err(H2Error::Protocol("enchimento maior que o quadro")); }
    Ok(&p[1..p.len() - pad])
}

/// Cabeçalho HTTP/1-like a partir da resposta de um fluxo (para reaproveitar o caminho do HTTP/1.1: cookies, cache,
/// gzip). O `Transfer-Encoding` não existe no HTTP/2.
pub fn to_head(s: &Stream) -> crate::Head {
    let mut txt = alloc::format!("HTTP/1.1 {} X\r\n", s.status);
    for (k, v) in &s.headers { if k != "transfer-encoding" && !v.contains(['\r', '\n']) { txt.push_str(k); txt.push_str(": "); txt.push_str(v); txt.push_str("\r\n"); } }
    txt.push_str("\r\n");
    let mut h = crate::parse_head(txt.as_bytes()).and_then(|r| r.ok()).unwrap_or_default();
    h.chunked = false;
    h.http10 = false;
    h.conn_close = false;
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Servidor de mentira: monta quadros como um servidor mandaria.
    fn srv_headers(id: u32, hs: &[(&str, &str)], end: bool) -> Vec<u8> {
        let mut b = Vec::new();
        hpack::encode(hs, &mut b);
        let mut o = Vec::new();
        frame(&mut o, HEADERS, END_HEADERS | if end { END_STREAM } else { 0 }, id, &b);
        o
    }

    #[test]
    fn um_pedido_e_resposta_com_continuation_enchimento_e_janela() {
        let mut out = Vec::new();
        let mut c = Conn::new(&mut out);
        assert!(out.starts_with(PREFACE));
        out.clear();
        let id = c.request("GET", "https", "a.b", "/x", &[("user-agent".into(), "Fer".into()), ("connection".into(), "close".into())], &[], &mut out).unwrap();
        assert_eq!(id, 1);
        // o servidor: SETTINGS, cabeçalhos picados em HEADERS + CONTINUATION, dados com enchimento em pedaços
        let mut s = Vec::new();
        frame(&mut s, SETTINGS, 0, 0, &[0, 4, 0, 0, 0xff, 0xff]);
        let mut blk = Vec::new();
        hpack::encode(&[(":status", "200"), ("content-type", "text/html"), ("set-cookie", "a=1")], &mut blk);
        let (h1, h2) = blk.split_at(5);
        frame(&mut s, HEADERS, 0, 1, h1);
        frame(&mut s, CONTINUATION, END_HEADERS, 1, h2);
        let corpo: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        for (k, ch) in corpo.chunks(16_000).enumerate() {
            let mut p = vec![3u8];
            p.extend_from_slice(ch);
            p.extend_from_slice(&[0, 0, 0]);
            let last = (k + 1) * 16_000 >= corpo.len();
            frame(&mut s, DATA, PADDED | if last { END_STREAM } else { 0 }, 1, &p);
        }
        let mut got = Vec::new();
        for piece in s.chunks(777) { out.clear(); c.feed(piece, &mut out).unwrap(); got.extend(c.take_body(1)); }
        let st = c.stream(1).unwrap();
        assert!(st.done && st.status == 200);
        assert_eq!(st.headers, vec![(String::from("content-type"), String::from("text/html")), (String::from("set-cookie"), String::from("a=1"))]);
        assert_eq!(got, corpo);
        let h = to_head(st);
        assert_eq!((h.status, h.content_type.as_str(), h.set_cookies.len()), (200, "text/html", 1));
    }

    #[test]
    fn varios_fluxos_goaway_rst_ping_e_push_proibido() {
        let mut out = Vec::new();
        let mut c = Conn::new(&mut out);
        let a = c.request("GET", "https", "h", "/a", &[], &[], &mut out).unwrap();
        let b = c.request("POST", "https", "h", "/b", &[], b"corpo", &mut out).unwrap();
        let d = c.request("GET", "https", "h", "/d", &[], &[], &mut out).unwrap();
        assert_eq!((a, b, d), (1, 3, 5));
        let mut s = srv_headers(3, &[(":status", "201")], true);
        frame(&mut s, RST_STREAM, 0, 1, &8u32.to_be_bytes());
        frame(&mut s, PING, 0, 0, &[1, 2, 3, 4, 5, 6, 7, 8]);
        frame(&mut s, GOAWAY, 0, 0, &[0, 0, 0, 3, 0, 0, 0, 0]);
        out.clear();
        c.feed(&s, &mut out).unwrap();
        assert_eq!(c.stream(3).unwrap().status, 201);
        assert_eq!(c.stream(1).unwrap().reset, Some(8));
        assert_eq!(c.stream(5).unwrap().reset, Some(7), "depois do GOAWAY o fluxo 5 não será respondido");
        assert!(!c.can_open());
        assert!(out.windows(8).any(|w| w == [1, 2, 3, 4, 5, 6, 7, 8]), "PING respondido");
        let mut p = Vec::new();
        frame(&mut p, PUSH_PROMISE, END_HEADERS, 1, &[0, 0, 0, 2]);
        assert!(c.feed(&p, &mut out).is_err());
    }
}
