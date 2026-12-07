//! Suplicante WPA2-Pessoal (lado da estacao do 4-way handshake e do group key handshake, IEEE 802.11-2016 12.7.6/12.7.7),
//! o que o wpa_supplicant faz no Linux. So AKM PSK (00-0F-AC:2) com par CCMP e descritor de chave versao 2 (HMAC-SHA1-128 +
//! AES Key Wrap). A cifragem dos dados e do FIRMWARE: aqui so se derivam e entregam as chaves.
//!
//! Formato EAPOL-Key (depois do tipo Ethernet 0x888E): versao 802.1X (1), tipo 3, tamanho (2, BE), descritor 2, key info (2),
//! key length (2), replay counter (8), nonce (32), IV (16), RSC (8), reservado (8), MIC (16), tamanho dos dados (2), dados.
use crate::crypto::{aes_unwrap, ct_eq, hmac_sha1, prf};
use alloc::vec::Vec;

pub const KI_VER_MASK: u16 = 0x0007;
pub const KI_VER_AES_HMAC_SHA1: u16 = 2;
pub const KI_PAIRWISE: u16 = 1 << 3;
pub const KI_INSTALL: u16 = 1 << 6;
pub const KI_ACK: u16 = 1 << 7;
pub const KI_MIC: u16 = 1 << 8;
pub const KI_SECURE: u16 = 1 << 9;
pub const KI_ERROR: u16 = 1 << 10;
pub const KI_REQUEST: u16 = 1 << 11;
pub const KI_ENC_DATA: u16 = 1 << 12;
const FIXED: usize = 4 + 95;
const OFF_INFO: usize = 5;
const OFF_REPLAY: usize = 9;
const OFF_NONCE: usize = 17;
const OFF_RSC: usize = 65;
const OFF_MIC: usize = 81;
const OFF_DATALEN: usize = 97;

/// Uma mensagem EAPOL-Key ja separada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyMsg<'a> { pub version: u8, pub info: u16, pub replay: u64, pub nonce: &'a [u8], pub rsc: &'a [u8], pub mic: &'a [u8], pub data: &'a [u8] }

pub fn parse(b: &[u8]) -> Option<KeyMsg<'_>> {
    if b.len() < FIXED || b[1] != 3 || b[4] != 2 { return None; }
    let body_len = u16::from_be_bytes([b[2], b[3]]) as usize;
    if 4 + body_len > b.len() || body_len < 95 { return None; }
    let dl = u16::from_be_bytes([b[OFF_DATALEN], b[OFF_DATALEN + 1]]) as usize;
    let data = b.get(FIXED..FIXED + dl)?;
    Some(KeyMsg {
        version: b[0], info: u16::from_be_bytes([b[OFF_INFO], b[OFF_INFO + 1]]), replay: u64::from_be_bytes(b[OFF_REPLAY..OFF_REPLAY + 8].try_into().ok()?),
        nonce: &b[OFF_NONCE..OFF_NONCE + 32], rsc: &b[OFF_RSC..OFF_RSC + 8], mic: &b[OFF_MIC..OFF_MIC + 16], data,
    })
}

/// MIC (HMAC-SHA1-128) de uma mensagem com o campo MIC zerado.
pub fn mic(kck: &[u8], msg: &[u8]) -> [u8; 16] {
    let mut m = msg.to_vec();
    m[OFF_MIC..OFF_MIC + 16].fill(0);
    let h = hmac_sha1(kck, &[&m]);
    let mut o = [0u8; 16];
    o.copy_from_slice(&h[..16]);
    o
}

/// Monta uma mensagem EAPOL-Key (com o MIC calculado se `kck`).
pub fn build(version: u8, info: u16, key_len: u16, replay: u64, nonce: &[u8; 32], data: &[u8], kck: Option<&[u8]>) -> Vec<u8> {
    let mut v = Vec::with_capacity(FIXED + data.len());
    v.push(version);
    v.push(3);
    v.extend_from_slice(&((95 + data.len()) as u16).to_be_bytes());
    v.push(2);
    v.extend_from_slice(&info.to_be_bytes());
    v.extend_from_slice(&key_len.to_be_bytes());
    v.extend_from_slice(&replay.to_be_bytes());
    v.extend_from_slice(nonce);
    v.extend_from_slice(&[0u8; 16 + 8 + 8 + 16]); // IV, RSC, reservado, MIC
    v.extend_from_slice(&(data.len() as u16).to_be_bytes());
    v.extend_from_slice(data);
    if let Some(k) = kck { let m = mic(k, &v); v[OFF_MIC..OFF_MIC + 16].copy_from_slice(&m); }
    v
}

/// PTK = PRF-384(PMK, "Pairwise key expansion", min(AA,SPA) || max(AA,SPA) || min(ANonce,SNonce) || max(ANonce,SNonce)).
pub fn derive_ptk(pmk: &[u8; 32], aa: &[u8; 6], spa: &[u8; 6], anonce: &[u8], snonce: &[u8]) -> [u8; 48] {
    let mut d = Vec::with_capacity(76);
    let (a1, a2) = if aa < spa { (aa, spa) } else { (spa, aa) };
    d.extend_from_slice(a1); d.extend_from_slice(a2);
    let (n1, n2) = if anonce < snonce { (anonce, snonce) } else { (snonce, anonce) };
    d.extend_from_slice(n1); d.extend_from_slice(n2);
    let p = prf(pmk, b"Pairwise key expansion", &d, 48);
    let mut o = [0u8; 48];
    o.copy_from_slice(&p);
    o
}

/// GTK KDE (dd len 00-0F-AC 01 keyid 0 gtk...) dentro dos dados de chave decifrados: `(indice, chave)`.
pub fn find_gtk(kd: &[u8]) -> Option<(u8, Vec<u8>)> {
    let mut b = kd;
    while b.len() >= 2 {
        let (id, n) = (b[0], b[1] as usize);
        if id == 0xDD && n == 0 { break; } // preenchimento
        let d = b.get(2..2 + n)?;
        if id == 0xDD && n >= 6 && d[..4] == [0x00, 0x0F, 0xAC, 0x01] { return Some((d[4] & 3, d[6..].to_vec())); }
        b = &b[2 + n..];
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Mandar este corpo EAPOL ao AP (tipo Ethernet 0x888E), SEM cifragem se ainda nao ha PTK instalada.
    Send(Vec<u8>),
    /// Instalar a chave temporal de par (CCMP, 16 bytes) DEPOIS que o `Send` anterior saiu.
    InstallPtk([u8; 16]),
    /// Instalar a chave de grupo (CCMP 16 bytes ou TKIP 32 bytes) no indice dado.
    InstallGtk { idx: u8, key: Vec<u8> },
    /// Chaves no lugar: liberar o trafego (porta 802.1X "autorizada").
    Authorized,
    Fail(&'static str),
}

pub struct Supplicant {
    pmk: [u8; 32],
    aa: [u8; 6],
    spa: [u8; 6],
    /// O RSN IE exatamente como foi no pedido de associacao (vai na mensagem 2).
    rsn_ie: Vec<u8>,
    anonce: [u8; 32],
    snonce: [u8; 32],
    ptk: Option<[u8; 48]>,
    last_replay: Option<u64>,
    pub done: bool,
}

impl Supplicant {
    pub fn new(pmk: [u8; 32], aa: [u8; 6], spa: [u8; 6], rsn_ie: Vec<u8>) -> Supplicant {
        Supplicant { pmk, aa, spa, rsn_ie, anonce: [0; 32], snonce: [0; 32], ptk: None, last_replay: None, done: false }
    }

    fn replay_ok(&self, r: u64) -> bool { self.last_replay.is_none_or(|l| r > l) }

    /// Uma mensagem EAPOL vinda do AP. `rng` enche o SNonce (precisa ser imprevisivel: RDRAND no Fer).
    pub fn rx(&mut self, frame: &[u8], rng: &mut dyn FnMut(&mut [u8])) -> Vec<Action> {
        let Some(m) = parse(frame) else { return alloc::vec![] };
        if m.info & KI_VER_MASK != KI_VER_AES_HMAC_SHA1 { return alloc::vec![Action::Fail("descritor de chave nao suportado (so AES/HMAC-SHA1)")]; }
        if m.info & KI_ACK == 0 || m.info & KI_REQUEST != 0 { return alloc::vec![]; }
        let pairwise = m.info & KI_PAIRWISE != 0;
        if pairwise && m.info & KI_MIC == 0 {
            // ── mensagem 1/4 (também a de uma renovação da PTK com a conexão no ar) ──
            if !self.replay_ok(m.replay) && self.ptk.is_some() { return alloc::vec![]; }
            // ANonce novo = handshake novo: a 3/4 dele instala a chave nova (sem isto a renovação deixava a chave velha
            // aqui e a nova no AP, e o tráfego parava até o AP derrubar). Mesmo ANonce = repetição: nada muda.
            if m.nonce != self.anonce { self.done = false; }
            self.anonce.copy_from_slice(m.nonce);
            rng(&mut self.snonce);
            let ptk = derive_ptk(&self.pmk, &self.aa, &self.spa, &self.anonce, &self.snonce);
            self.ptk = Some(ptk);
            let reply = build(m.version, KI_VER_AES_HMAC_SHA1 | KI_PAIRWISE | KI_MIC, 0, m.replay, &self.snonce, &self.rsn_ie, Some(&ptk[..16]));
            return alloc::vec![Action::Send(reply)];
        }
        let Some(ptk) = self.ptk else { return alloc::vec![] };
        if m.info & KI_MIC == 0 || !ct_eq(&mic(&ptk[..16], frame), m.mic) { return alloc::vec![Action::Fail("MIC invalido (senha errada?)")]; }
        if !self.replay_ok(m.replay) { return alloc::vec![]; }
        let kek: [u8; 16] = ptk[16..32].try_into().unwrap();
        let kd = if m.info & KI_ENC_DATA != 0 {
            match aes_unwrap(&kek, m.data) { Some(d) => d, None => return alloc::vec![Action::Fail("dados de chave nao decifram")] }
        } else { m.data.to_vec() };
        if pairwise {
            // ── mensagem 3/4 ──
            if m.nonce != self.anonce { return alloc::vec![Action::Fail("ANonce mudou entre as mensagens 1 e 3")]; }
            if m.info & KI_INSTALL == 0 { return alloc::vec![Action::Fail("mensagem 3 sem Install")]; }
            self.last_replay = Some(m.replay);
            let reply = build(m.version, KI_VER_AES_HMAC_SHA1 | KI_PAIRWISE | KI_MIC | KI_SECURE, 0, m.replay, &[0; 32], &[], Some(&ptk[..16]));
            // 3/4 repetida (o AP nao recebeu a 4/4): reenvia a 4/4 e NAO reinstala as chaves (reinstalar zera o contador: KRACK)
            if self.done { return alloc::vec![Action::Send(reply)]; }
            let mut tk = [0u8; 16];
            tk.copy_from_slice(&ptk[32..48]);
            let mut out = alloc::vec![Action::Send(reply), Action::InstallPtk(tk)];
            match find_gtk(&kd) {
                Some((idx, key)) => out.push(Action::InstallGtk { idx, key }),
                None => return alloc::vec![Action::Fail("mensagem 3 sem chave de grupo")],
            }
            out.push(Action::Authorized);
            self.done = true;
            out
        } else {
            // ── group key handshake 1/2 (renovacao da GTK) ──
            let Some((idx, key)) = find_gtk(&kd) else { return alloc::vec![Action::Fail("renovacao sem GTK")] };
            self.last_replay = Some(m.replay);
            let reply = build(m.version, KI_VER_AES_HMAC_SHA1 | KI_MIC | KI_SECURE, 0, m.replay, &[0; 32], &[], Some(&ptk[..16]));
            alloc::vec![Action::Send(reply), Action::InstallGtk { idx, key }]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{aes_wrap, hex, wpa_psk};

    /// Vetores gerados por um AUTENTICADOR independente em Python (`hashlib`/`hmac` + AES do pacote `cryptography`),
    /// em `tools/vectors/wpa-vectors.py`: SSID "Fer", senha "senha-de-teste", nonces e GTK fixos.
    const AA: [u8; 6] = [0xa0, 0xb1, 0xc2, 0xd3, 0xe4, 0xf5];
    const SPA: [u8; 6] = [0x00, 0x0e, 0x8e, 0x12, 0x34, 0x56];
    fn rsn_ie() -> Vec<u8> { crate::ieee80211::our_rsn_ie(crate::ieee80211::SUITE_CCMP) }

    #[test]
    fn full_handshake_against_the_python_authenticator() {
        let pmk = wpa_psk(b"senha-de-teste", b"Fer");
        assert_eq!(pmk.to_vec(), hex(PY_PMK));
        let mut s = Supplicant::new(pmk, AA, SPA, rsn_ie());
        let snonce = hex(PY_SNONCE);
        let mut rng = |b: &mut [u8]| b.copy_from_slice(&snonce);
        let a = s.rx(&hex(PY_MSG1), &mut rng);
        let Action::Send(m2) = &a[0] else { panic!("{:?}", a) };
        assert_eq!(m2, &hex(PY_MSG2), "mensagem 2 identica a esperada pelo autenticador");
        let a = s.rx(&hex(PY_MSG3), &mut rng);
        assert_eq!(a[0], Action::Send(hex(PY_MSG4)));
        assert_eq!(a[1], Action::InstallPtk(hex(PY_TK).try_into().unwrap()));
        assert_eq!(a[2], Action::InstallGtk { idx: 1, key: hex(PY_GTK) });
        assert_eq!(a[3], Action::Authorized);
        assert!(s.done);
        // a mesma mensagem 3 de novo (retransmissao com o mesmo contador): ignorada
        assert!(s.rx(&hex(PY_MSG3), &mut rng).is_empty());
        // 3/4 repetida com contador novo (o AP nao recebeu a 4/4): so reenvia a 4/4, sem reinstalar chaves
        let pmk = wpa_psk(b"senha-de-teste", b"Fer");
        let ptk = derive_ptk(&pmk, &AA, &SPA, &hex(PY_ANONCE), &snonce);
        let mut m3b = hex(PY_MSG3);
        m3b[9..17].copy_from_slice(&3u64.to_be_bytes());
        let mc = mic(&ptk[..16], &m3b);
        m3b[81..97].copy_from_slice(&mc);
        let a = s.rx(&m3b, &mut rng);
        assert_eq!(a.len(), 1);
        let Action::Send(m4b) = &a[0] else { panic!("{:?}", a) };
        assert_eq!(parse(m4b).unwrap().replay, 3);
    }

    #[test]
    fn wrong_password_is_detected_at_message_3() {
        let mut s = Supplicant::new(wpa_psk(b"outra-senha", b"Fer"), AA, SPA, rsn_ie());
        let snonce = hex(PY_SNONCE);
        let mut rng = |b: &mut [u8]| b.copy_from_slice(&snonce);
        assert!(matches!(s.rx(&hex(PY_MSG1), &mut rng)[0], Action::Send(_)));
        assert_eq!(s.rx(&hex(PY_MSG3), &mut rng), alloc::vec![Action::Fail("MIC invalido (senha errada?)")]);
    }

    #[test]
    fn group_rekey_and_gtk_kde_parsing() {
        let pmk = wpa_psk(b"senha-de-teste", b"Fer");
        let mut s = Supplicant::new(pmk, AA, SPA, rsn_ie());
        let snonce = hex(PY_SNONCE);
        let mut rng = |b: &mut [u8]| b.copy_from_slice(&snonce);
        s.rx(&hex(PY_MSG1), &mut rng);
        s.rx(&hex(PY_MSG3), &mut rng);
        let ptk = derive_ptk(&pmk, &AA, &SPA, &hex(PY_ANONCE), &snonce);
        let mut kd = alloc::vec![0xdd, 22, 0x00, 0x0f, 0xac, 0x01, 0x02, 0x00];
        kd.extend_from_slice(&[0x77; 16]);
        kd.extend_from_slice(&[0xdd, 0, 0, 0, 0, 0, 0, 0]); // preenchimento ate multiplo de 8
        let enc = aes_wrap(&ptk[16..32].try_into().unwrap(), &kd);
        let g1 = build(2, KI_VER_AES_HMAC_SHA1 | KI_ACK | KI_MIC | KI_SECURE | KI_ENC_DATA, 16, 5, &[0; 32], &enc, Some(&ptk[..16]));
        let a = s.rx(&g1, &mut rng);
        assert_eq!(a[1], Action::InstallGtk { idx: 2, key: alloc::vec![0x77; 16] });
        let Action::Send(r) = &a[0] else { panic!() };
        let p = parse(r).unwrap();
        assert_eq!((p.info, p.replay), (KI_VER_AES_HMAC_SHA1 | KI_MIC | KI_SECURE, 5));
        assert!(ct_eq(&mic(&ptk[..16], r), p.mic));
        assert_eq!(find_gtk(&[0x30, 2, 1, 0, 0xdd, 0]), None);
    }
}

#[cfg(test)]
#[path = "wpa_vectors.rs"]
mod vectors;
#[cfg(test)]
use vectors::*;
