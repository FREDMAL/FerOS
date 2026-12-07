//! TLS 1.2/1.3 cliente sobre um socket TCP do smoltcp: rustls (API "unbuffered", sem `std`) + provedor RustCrypto.
//!
//! **Seguranca — leia `docs/legacy/REDE.md`.**
//! * Certificados do servidor SAO validados (cadeia ate as raizes do Mozilla em `webpki-roots`, nome do host, validade
//!   pelo RTC). Sem RTC ou sem RDRAND o HTTPS e RECUSADO (`E_TLS_UNAVAILABLE`), nunca degradado.
//! * O provedor `rustls-rustcrypto` e ALPHA e nao foi auditado; as raizes sao as do momento da compilacao (sem
//!   atualizacao, sem revogacao/OCSP/CRL); sem Certificate Transparency.
//! * Se o servidor fechar o TCP sem `close_notify`, o fim do corpo e aceito (como muitos navegadores): um atacante na
//!   rede poderia truncar uma resposta sem Content-Length.
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::time::Duration;

use netcore::proto::{E_TLS, E_TLS_CERT, E_TLS_UNAVAILABLE};
use fer_rt::sys;
use rustls::client::UnbufferedClientConnection;
use rustls::pki_types::{ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{ConnectionState, EncodeError, UnbufferedStatus};
use rustls::{ClientConfig, RootCertStore};
use smoltcp::socket::tcp;

use crate::rng;

#[derive(Debug)]
struct Clock;
impl TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> { sys::wall_time().map(|s| UnixTime::since_unix_epoch(Duration::from_secs(s))) }
}

/// O HTTPS so e oferecido quando ha entropia de hardware E um relogio.
pub fn available() -> bool { rng::available() && sys::wall_time().is_some() }

pub fn config() -> Result<Arc<ClientConfig>, i16> {
    if !available() { return Err(E_TLS_UNAVAILABLE); }
    #[allow(unused_mut)]
    let mut roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    #[cfg(feature = "test-root")]
    {
        // IMAGEM DE TESTE: uma CA extra, so para o teste de ponta a ponta com servidor local.
        let der = rustls::pki_types::CertificateDer::from(include_bytes!(env!("FER_TEST_ROOT_DER")).as_slice());
        roots.add(der).map_err(|_| E_TLS)?;
        fer_rt::println!("[net] ATENCAO: imagem de TESTE com CA extra");
    }
    let cfg = ClientConfig::builder_with_details(Arc::new(rustls_rustcrypto::provider()), Arc::new(Clock))
        .with_safe_default_protocol_versions()
        .map_err(|_| E_TLS)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

fn map_err(e: rustls::Error) -> i16 {
    match e {
        rustls::Error::InvalidCertificate(_) | rustls::Error::NoCertificatesPresented => E_TLS_CERT,
        _ => E_TLS,
    }
}

const INC_MAX: usize = 20 * 1024; // um registro TLS tem no maximo 16 KiB + sobrecarga

pub struct Tls {
    conn: UnbufferedClientConnection,
    inc: Vec<u8>,
    filled: usize,
    out: Vec<u8>,
    to_send: Vec<u8>,
    plain: Vec<u8>,
    ready: bool,
    peer_closed: bool,
}

impl Tls {
    pub fn new(cfg: Arc<ClientConfig>, host: &str) -> Result<Tls, i16> {
        let name = ServerName::try_from(String::from(host)).map_err(|_| E_TLS)?;
        let conn = UnbufferedClientConnection::new(cfg, name).map_err(map_err)?;
        Ok(Tls { conn, inc: alloc::vec![0u8; INC_MAX], filled: 0, out: Vec::new(), to_send: Vec::new(), plain: Vec::new(), ready: false, peer_closed: false })
    }
    /// Handshake concluido (podemos enviar dados de aplicacao).
    pub fn ready(&self) -> bool { self.ready }
    pub fn queue(&mut self, data: &[u8]) { self.to_send.extend_from_slice(data); }
    /// Tudo o que foi enfileirado ja saiu para o TCP?
    pub fn flushed(&self) -> bool { self.to_send.is_empty() && self.out.is_empty() }
    /// Bytes de aplicacao ja decifrados.
    pub fn take(&mut self, out: &mut [u8]) -> usize {
        let n = self.plain.len().min(out.len());
        out[..n].copy_from_slice(&self.plain[..n]);
        self.plain.drain(..n);
        n
    }
    pub fn has_plain(&self) -> bool { !self.plain.is_empty() }
    /// O par fechou (close_notify) ou o TCP acabou sem mais nada a decifrar.
    pub fn eof(&self, sock: &tcp::Socket) -> bool {
        self.plain.is_empty() && (self.peer_closed || (!sock.may_recv() && !sock.can_recv() && self.filled == 0))
    }

    /// Move bytes entre o TCP e o rustls e avanca a maquina de estados o quanto der sem bloquear.
    pub fn drive(&mut self, sock: &mut tcp::Socket) -> Result<(), i16> {
        if !self.out.is_empty() && sock.can_send() {
            let n = sock.send_slice(&self.out).map_err(|_| E_TLS)?;
            self.out.drain(..n);
        }
        if self.filled < self.inc.len() && sock.can_recv() {
            let n = sock.recv_slice(&mut self.inc[self.filled..]).map_err(|_| E_TLS)?;
            self.filled += n;
        }
        loop {
            let UnbufferedStatus { mut discard, state } = self.conn.process_tls_records(&mut self.inc[..self.filled]);
            let mut again = false;
            match state.map_err(map_err)? {
                ConnectionState::ReadTraffic(mut rt) => {
                    while let Some(r) = rt.next_record() {
                        let r = r.map_err(map_err)?;
                        discard += r.discard;
                        self.plain.extend_from_slice(r.payload);
                    }
                    again = true;
                }
                ConnectionState::EncodeTlsData(mut e) => {
                    let start = self.out.len();
                    self.out.resize(start + 2048, 0);
                    loop {
                        match e.encode(&mut self.out[start..]) {
                            Ok(n) => { self.out.truncate(start + n); break; }
                            Err(EncodeError::InsufficientSize(s)) => self.out.resize(start + s.required_size, 0),
                            Err(_) => return Err(E_TLS),
                        }
                    }
                    again = true;
                }
                ConnectionState::TransmitTlsData(t) => { t.done(); again = true; }
                ConnectionState::WriteTraffic(mut w) => {
                    self.ready = true;
                    if !self.to_send.is_empty() {
                        let n = self.to_send.len().min(8 * 1024);
                        let start = self.out.len();
                        self.out.resize(start + n + 256, 0);
                        match w.encrypt(&self.to_send[..n], &mut self.out[start..]) {
                            Ok(m) => { self.out.truncate(start + m); self.to_send.drain(..n); again = true; }
                            Err(_) => return Err(E_TLS),
                        }
                    }
                }
                ConnectionState::PeerClosed => self.peer_closed = true,
                ConnectionState::Closed => self.peer_closed = true,
                _ => {} // BlockedHandshake (falta dado), ReadEarlyData (nao usamos)
            }
            if discard > 0 {
                self.inc.copy_within(discard..self.filled, 0);
                self.filled -= discard;
            }
            if !again { break; }
        }
        if !self.out.is_empty() && sock.can_send() {
            let n = sock.send_slice(&self.out).map_err(|_| E_TLS)?;
            self.out.drain(..n);
        }
        Ok(())
    }
}
