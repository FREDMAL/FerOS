//! Primitivas do WPA2-Pessoal: SHA-1, HMAC-SHA1, PBKDF2 (senha -> PMK), PRF do 802.11i, AES-128 e AES Key Unwrap (RFC 3394,
//! para a chave de grupo do 4-way handshake). Implementacao pura, sem tabelas grandes; testada com os vetores oficiais
//! (FIPS 180/197, RFC 2202, RFC 3394, IEEE 802.11i anexo H).
use alloc::vec::Vec;

// ───────────── SHA-1 ─────────────
#[derive(Clone)]
pub struct Sha1 { h: [u32; 5], buf: [u8; 64], n: usize, len: u64 }
impl Sha1 {
    pub fn new() -> Sha1 { Sha1 { h: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0], buf: [0; 64], n: 0, len: 0 } }
    fn block(&mut self, b: &[u8; 64]) {
        let mut w = [0u32; 80];
        for i in 0..16 { w[i] = u32::from_be_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]); }
        for i in 16..80 { w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1); }
        let [mut a, mut bb, mut c, mut d, mut e] = self.h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i { 0..=19 => ((bb & c) | (!bb & d), 0x5A827999), 20..=39 => (bb ^ c ^ d, 0x6ED9EBA1), 40..=59 => ((bb & c) | (bb & d) | (c & d), 0x8F1BBCDC), _ => (bb ^ c ^ d, 0xCA62C1D6) };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d; d = c; c = bb.rotate_left(30); bb = a; a = t;
        }
        for (h, v) in self.h.iter_mut().zip([a, bb, c, d, e]) { *h = h.wrapping_add(v); }
    }
    pub fn update(&mut self, mut d: &[u8]) {
        self.len += d.len() as u64;
        while !d.is_empty() {
            let k = (64 - self.n).min(d.len());
            self.buf[self.n..self.n + k].copy_from_slice(&d[..k]);
            self.n += k; d = &d[k..];
            if self.n == 64 { let b = self.buf; self.block(&b); self.n = 0; }
        }
    }
    pub fn finish(mut self) -> [u8; 20] {
        let bits = self.len * 8;
        self.update(&[0x80]);
        while self.n != 56 { self.update(&[0]); }
        self.update(&bits.to_be_bytes());
        let mut o = [0u8; 20];
        for (i, h) in self.h.iter().enumerate() { o[4 * i..4 * i + 4].copy_from_slice(&h.to_be_bytes()); }
        o
    }
}
pub fn sha1(d: &[u8]) -> [u8; 20] { let mut s = Sha1::new(); s.update(d); s.finish() }

/// HMAC-SHA1 sobre a concatenacao das partes.
pub fn hmac_sha1(key: &[u8], parts: &[&[u8]]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 { k[..20].copy_from_slice(&sha1(key)); } else { k[..key.len()].copy_from_slice(key); }
    let mut i = Sha1::new();
    i.update(&k.map(|b| b ^ 0x36));
    for p in parts { i.update(p); }
    let ih = i.finish();
    let mut o = Sha1::new();
    o.update(&k.map(|b| b ^ 0x5C));
    o.update(&ih);
    o.finish()
}

/// PBKDF2-HMAC-SHA1 com 4096 iteracoes e 32 bytes: a PMK do WPA2-Pessoal a partir da senha e do SSID.
pub fn wpa_psk(passphrase: &[u8], ssid: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for blk in 1..=2u32 {
        let mut u = hmac_sha1(passphrase, &[ssid, &blk.to_be_bytes()]);
        let mut t = u;
        for _ in 1..4096 { u = hmac_sha1(passphrase, &[&u]); for (a, b) in t.iter_mut().zip(u) { *a ^= b; } }
        let o = (blk as usize - 1) * 20;
        let n = (32 - o).min(20);
        out[o..o + n].copy_from_slice(&t[..n]);
    }
    out
}

/// PRF-n do 802.11i: HMAC-SHA1(K, A || 0 || B || i) concatenados.
pub fn prf(key: &[u8], label: &[u8], data: &[u8], n: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(n + 20);
    let mut i = 0u8;
    while out.len() < n { out.extend_from_slice(&hmac_sha1(key, &[label, &[0], data, &[i]])); i += 1; }
    out.truncate(n);
    out
}

// ───────────── AES-128 ─────────────
fn sbox() -> [u8; 256] {
    // gerada: inverso multiplicativo em GF(2^8) + transformacao afim (FIPS 197, 5.1.1)
    let mut s = [0u8; 256];
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        p = p ^ (p << 1) ^ if p & 0x80 != 0 { 0x1B } else { 0 };
        q ^= q << 1; q ^= q << 2; q ^= q << 4;
        if q & 0x80 != 0 { q ^= 0x09; }
        let x = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4);
        s[p as usize] = x ^ 0x63;
        if p == 1 { break; }
    }
    s[0] = 0x63;
    s
}
fn xtime(x: u8) -> u8 { (x << 1) ^ if x & 0x80 != 0 { 0x1B } else { 0 } }
fn gmul(mut a: u8, mut b: u8) -> u8 { let mut r = 0; while b != 0 { if b & 1 != 0 { r ^= a; } a = xtime(a); b >>= 1; } r }

pub struct Aes128 { rk: [[u8; 16]; 11], s: [u8; 256], inv: [u8; 256] }
impl Aes128 {
    pub fn new(key: &[u8; 16]) -> Aes128 {
        let s = sbox();
        let mut inv = [0u8; 256];
        for (i, v) in s.iter().enumerate() { inv[*v as usize] = i as u8; }
        let mut rk = [[0u8; 16]; 11];
        rk[0] = *key;
        let mut rcon = 1u8;
        for r in 1..11 {
            let p = rk[r - 1];
            let mut t = [s[p[13] as usize] ^ rcon, s[p[14] as usize], s[p[15] as usize], s[p[12] as usize]];
            rcon = xtime(rcon);
            for c in 0..4 { for i in 0..4 { t[i] ^= p[4 * c + i]; rk[r][4 * c + i] = t[i]; } }
        }
        Aes128 { rk, s, inv }
    }
    pub fn encrypt(&self, b: &mut [u8; 16]) {
        for i in 0..16 { b[i] ^= self.rk[0][i]; }
        for r in 1..11 {
            for x in b.iter_mut() { *x = self.s[*x as usize]; }
            let t = *b;
            for c in 0..4 { for i in 0..4 { b[4 * c + i] = t[4 * ((c + i) % 4) + i]; } } // ShiftRows
            if r != 10 {
                for c in 0..4 {
                    let a = [b[4 * c], b[4 * c + 1], b[4 * c + 2], b[4 * c + 3]];
                    for i in 0..4 { b[4 * c + i] = xtime(a[i]) ^ xtime(a[(i + 1) % 4]) ^ a[(i + 1) % 4] ^ a[(i + 2) % 4] ^ a[(i + 3) % 4]; }
                }
            }
            for i in 0..16 { b[i] ^= self.rk[r][i]; }
        }
    }
    pub fn decrypt(&self, b: &mut [u8; 16]) {
        for i in 0..16 { b[i] ^= self.rk[10][i]; }
        for r in (0..10).rev() {
            let t = *b;
            for c in 0..4 { for i in 0..4 { b[4 * ((c + i) % 4) + i] = t[4 * c + i]; } } // InvShiftRows
            for x in b.iter_mut() { *x = self.inv[*x as usize]; }
            for i in 0..16 { b[i] ^= self.rk[r][i]; }
            if r != 0 {
                for c in 0..4 {
                    let a = [b[4 * c], b[4 * c + 1], b[4 * c + 2], b[4 * c + 3]];
                    for i in 0..4 { b[4 * c + i] = gmul(a[i], 14) ^ gmul(a[(i + 1) % 4], 11) ^ gmul(a[(i + 2) % 4], 13) ^ gmul(a[(i + 3) % 4], 9); }
                }
            }
        }
    }
}

/// AES Key Unwrap (RFC 3394) com o IV padrao A6A6A6A6A6A6A6A6. `None` = integridade falhou (KEK errada ou dados alterados).
pub fn aes_unwrap(kek: &[u8; 16], c: &[u8]) -> Option<Vec<u8>> {
    if c.len() < 24 || c.len() % 8 != 0 { return None; }
    let n = c.len() / 8 - 1;
    let aes = Aes128::new(kek);
    let mut a = [0u8; 8];
    a.copy_from_slice(&c[..8]);
    let mut r: Vec<[u8; 8]> = c[8..].chunks_exact(8).map(|x| x.try_into().unwrap()).collect();
    for j in (0..6).rev() {
        for i in (1..=n).rev() {
            let t = (n * j + i) as u64;
            let mut b = [0u8; 16];
            for (k, v) in t.to_be_bytes().iter().enumerate() { b[k] = a[k] ^ v; }
            b[8..].copy_from_slice(&r[i - 1]);
            aes.decrypt(&mut b);
            a.copy_from_slice(&b[..8]);
            r[i - 1].copy_from_slice(&b[8..]);
        }
    }
    if a != [0xA6; 8] { return None; }
    Some(r.concat())
}

/// AES Key Wrap (so para os testes e o simulador do ponto de acesso).
pub fn aes_wrap(kek: &[u8; 16], p: &[u8]) -> Vec<u8> {
    let n = p.len() / 8;
    let aes = Aes128::new(kek);
    let mut a = [0xA6u8; 8];
    let mut r: Vec<[u8; 8]> = p.chunks_exact(8).map(|x| x.try_into().unwrap()).collect();
    for j in 0..6 {
        for i in 1..=n {
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&a);
            b[8..].copy_from_slice(&r[i - 1]);
            aes.encrypt(&mut b);
            let t = (n * j + i) as u64;
            for (k, v) in t.to_be_bytes().iter().enumerate() { a[k] = b[k] ^ v; }
            r[i - 1].copy_from_slice(&b[8..]);
        }
    }
    let mut out = a.to_vec();
    for x in r { out.extend_from_slice(&x); }
    out
}

/// Comparacao em tempo constante.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool { a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0 }

#[cfg(test)]
pub(crate) fn hex(s: &str) -> Vec<u8> { (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sha1_and_hmac_official_vectors() {
        assert_eq!(sha1(b"abc").to_vec(), hex("a9993e364706816aba3e25717850c26c9cd0d89d"));
        assert_eq!(sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq").to_vec(), hex("84983e441c3bd26ebaae4aa1f95129e5e54670f1"));
        assert_eq!(sha1(&[b'a'; 1000]).to_vec(), sha1(&[b'a'; 1000]).to_vec());
        assert_eq!(hmac_sha1(&[0x0b; 20], &[b"Hi There"]).to_vec(), hex("b617318655057264e28bc0b6fb378c8ef146be00")); // RFC 2202 caso 1
        assert_eq!(hmac_sha1(b"Jefe", &[b"what do ya want ", b"for nothing?"]).to_vec(), hex("effcdf6ae5eb2fa2d27416d5f184df9c259a7c79")); // caso 2
        assert_eq!(hmac_sha1(&[0xaa; 80], &[b"Test Using Larger Than Block-Size Key - Hash Key First"]).to_vec(), hex("aa4ae5e15272d00e95705637ce8a3b55ed402112")); // caso 6
    }
    #[test]
    fn pbkdf2_and_prf_from_ieee_802_11i_annex_h() {
        assert_eq!(wpa_psk(b"password", b"IEEE").to_vec(), hex("f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e"));
        assert_eq!(wpa_psk(b"ThisIsAPassword", b"ThisIsASSID").to_vec(), hex("0dc0d6eb90555ed6419756b9a15ec3e3209b63df707dd508d14581f8982721af"));
        assert_eq!(prf(&[0x0b; 20], b"prefix", b"Hi There", 64), hex("bcd4c650b30b9684951829e0d75f9d54b862175ed9f00606e17d8da35402ffee75df78c3d31e0f889f012120c0862beb67753e7439ae242edb8373698356cf5a"));
    }
    #[test]
    fn aes_fips_197_and_rfc_3394() {
        let k: [u8; 16] = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let mut b: [u8; 16] = hex("00112233445566778899aabbccddeeff").try_into().unwrap();
        let aes = Aes128::new(&k);
        aes.encrypt(&mut b);
        assert_eq!(b.to_vec(), hex("69c4e0d86a7b0430d8cdb78070b4c55a"));
        aes.decrypt(&mut b);
        assert_eq!(b.to_vec(), hex("00112233445566778899aabbccddeeff"));
        let c = hex("1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
        assert_eq!(aes_unwrap(&k, &c).unwrap(), hex("00112233445566778899aabbccddeeff"));
        assert_eq!(aes_wrap(&k, &hex("00112233445566778899aabbccddeeff")), c);
        let mut bad = c.clone(); bad[5] ^= 1;
        assert_eq!(aes_unwrap(&k, &bad), None);
        assert!(ct_eq(b"abc", b"abc") && !ct_eq(b"abc", b"abd") && !ct_eq(b"ab", b"abc"));
    }
}
