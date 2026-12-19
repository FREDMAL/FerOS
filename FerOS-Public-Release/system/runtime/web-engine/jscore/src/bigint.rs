//! C31: inteiros de precisão arbitrária para o `BigInt` do JavaScript.
//!
//! Sinal e magnitude em dígitos de 32 bits (do menos para o mais significativo, sem zeros sobrando no fim). As operações
//! bit a bit seguem o complemento de dois infinito da especificação (`-1n & 0xffn === 255n`); a divisão trunca para
//! zero e o resto tem o sinal do dividendo, como no JavaScript.
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct BigInt { pub neg: bool, pub mag: Vec<u32> }

fn trim(m: &mut Vec<u32>) { while m.last() == Some(&0) { m.pop(); } }

fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
    if a.len() != b.len() { return a.len().cmp(&b.len()); }
    for i in (0..a.len()).rev() { if a[i] != b[i] { return a[i].cmp(&b[i]); } }
    Ordering::Equal
}
fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(a.len() + 1);
    let mut carry = 0u64;
    for i in 0..a.len() { let s = a[i] as u64 + *b.get(i).unwrap_or(&0) as u64 + carry; out.push(s as u32); carry = s >> 32; }
    if carry > 0 { out.push(carry as u32); }
    out
}
/// a - b com |a| >= |b|.
fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for i in 0..a.len() {
        let mut d = a[i] as i64 - *b.get(i).unwrap_or(&0) as i64 - borrow;
        borrow = if d < 0 { d += 1 << 32; 1 } else { 0 };
        out.push(d as u32);
    }
    trim(&mut out);
    out
}
fn mul_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    if a.is_empty() || b.is_empty() { return Vec::new(); }
    let mut out = vec![0u32; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut carry = 0u64;
        for (j, &y) in b.iter().enumerate() {
            let t = out[i + j] as u64 + x as u64 * y as u64 + carry;
            out[i + j] = t as u32;
            carry = t >> 32;
        }
        let mut k = i + b.len();
        while carry > 0 { let t = out[k] as u64 + carry; out[k] = t as u32; carry = t >> 32; k += 1; }
    }
    trim(&mut out);
    out
}
/// Divide por um dígito: (quociente, resto).
fn divmod_small(a: &[u32], d: u32) -> (Vec<u32>, u32) {
    let mut q = vec![0u32; a.len()];
    let mut r = 0u64;
    for i in (0..a.len()).rev() { let cur = (r << 32) | a[i] as u64; q[i] = (cur / d as u64) as u32; r = cur % d as u64; }
    trim(&mut q);
    (q, r as u32)
}
fn shl_mag(a: &[u32], n: usize) -> Vec<u32> {
    if a.is_empty() { return Vec::new(); }
    let (w, b) = (n / 32, n % 32);
    let mut out = vec![0u32; w];
    if b == 0 { out.extend_from_slice(a); } else {
        let mut carry = 0u32;
        for &x in a { out.push((x << b) | carry); carry = x >> (32 - b); }
        if carry > 0 { out.push(carry); }
    }
    out
}
fn shr_mag(a: &[u32], n: usize) -> Vec<u32> {
    let (w, b) = (n / 32, n % 32);
    if w >= a.len() { return Vec::new(); }
    let mut out: Vec<u32> = Vec::with_capacity(a.len() - w);
    for i in w..a.len() {
        let lo = a[i] >> b;
        let hi = if b > 0 && i + 1 < a.len() { a[i + 1] << (32 - b) } else { 0 };
        out.push(lo | hi);
    }
    trim(&mut out);
    out
}
/// Divisão longa (Knuth, algoritmo D): (quociente, resto) das magnitudes; `b` não é zero.
fn divmod_mag(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmp_mag(a, b) == Ordering::Less { return (Vec::new(), a.to_vec()); }
    if b.len() == 1 { let (q, r) = divmod_small(a, b[0]); return (q, if r == 0 { Vec::new() } else { vec![r] }); }
    let s = b[b.len() - 1].leading_zeros() as usize;
    let b = shl_mag(b, s);
    let alen = a.len();
    let mut a = shl_mag(a, s);
    a.resize(alen + 1, 0);
    let n = b.len();
    let m = a.len() - n;
    let mut q = vec![0u32; m];
    let bt = b[n - 1] as u64;
    let bt2 = b[n - 2] as u64;
    for j in (0..m).rev() {
        let num = ((a[j + n] as u64) << 32) | a[j + n - 1] as u64;
        let mut qh = num / bt;
        let mut rh = num % bt;
        while qh >= 1 << 32 || qh * bt2 > ((rh << 32) | a[j + n - 2] as u64) {
            qh -= 1; rh += bt;
            if rh >= 1 << 32 { break; }
        }
        // a[j..j+n+1] -= qh * b
        let mut borrow = 0i64;
        let mut carry = 0u64;
        for i in 0..n {
            let p = qh * b[i] as u64 + carry;
            carry = p >> 32;
            let t = a[i + j] as i64 - (p & 0xffff_ffff) as i64 - borrow;
            a[i + j] = t as u32;
            borrow = if t < 0 { 1 } else { 0 };
        }
        let t = a[j + n] as i64 - carry as i64 - borrow;
        a[j + n] = t as u32;
        if t < 0 {
            // somou demais: devolve um `b`
            qh -= 1;
            let mut c = 0u64;
            for i in 0..n { let s2 = a[i + j] as u64 + b[i] as u64 + c; a[i + j] = s2 as u32; c = s2 >> 32; }
            a[j + n] = a[j + n].wrapping_add(c as u32);
        }
        q[j] = qh as u32;
    }
    trim(&mut q);
    a.truncate(n);
    trim(&mut a);
    (q, shr_mag(&a, s))
}

impl BigInt {
    pub fn zero() -> BigInt { BigInt::default() }
    pub fn is_zero(&self) -> bool { self.mag.is_empty() }
    fn norm(mut self) -> BigInt { trim(&mut self.mag); if self.mag.is_empty() { self.neg = false; } self }
    pub fn from_u64(v: u64) -> BigInt { BigInt { neg: false, mag: vec![v as u32, (v >> 32) as u32] }.norm() }
    pub fn from_i64(v: i64) -> BigInt { let mut b = BigInt::from_u64(v.unsigned_abs()); b.neg = v < 0 && !b.is_zero(); b }

    /// Número inteiro (finito, sem parte fracionária) → BigInt exato.
    pub fn from_f64(x: f64) -> Option<BigInt> {
        if !x.is_finite() || libm::trunc(x) != x { return None; }
        if x == 0.0 { return Some(BigInt::zero()); }
        let bits = x.to_bits();
        let neg = bits >> 63 == 1;
        let exp = ((bits >> 52) & 0x7ff) as i32;
        let frac = bits & ((1u64 << 52) - 1);
        let (mant, e) = if exp == 0 { (frac, -1074) } else { (frac | 1 << 52, exp - 1075) };
        let m = BigInt::from_u64(mant);
        let mut r = if e >= 0 { BigInt { neg: false, mag: shl_mag(&m.mag, e as usize) } } else { BigInt { neg: false, mag: shr_mag(&m.mag, (-e) as usize) } };
        r.neg = neg;
        Some(r.norm())
    }
    /// BigInt → Number (arredondado ao mais próximo, empate para o par).
    pub fn to_f64(&self) -> f64 {
        let bits = self.bit_len();
        let v = if bits <= 64 {
            (self.mag.first().copied().unwrap_or(0) as u64 | (*self.mag.get(1).unwrap_or(&0) as u64) << 32) as f64
        } else {
            let sh = bits - 64;
            let top = shr_mag(&self.mag, sh);
            let mut t = top[0] as u64 | (*top.get(1).unwrap_or(&0) as u64) << 32;
            // bit "pegajoso": algo abaixo dos 64 bits de cima desempata o arredondamento
            let sticky = (0..sh).any(|i| self.mag[i / 32] >> (i % 32) & 1 == 1);
            if sticky { t |= 1; }
            libm::scalbn(t as f64, sh as i32)
        };
        if self.neg { -v } else { v }
    }
    pub fn bit_len(&self) -> usize { match self.mag.last() { Some(&h) => self.mag.len() * 32 - h.leading_zeros() as usize, None => 0 } }

    pub fn parse(s: &str, radix: u32) -> Option<BigInt> {
        let (neg, d) = match s.as_bytes().first() { Some(b'-') => (true, &s[1..]), Some(b'+') => (false, &s[1..]), _ => (false, s) };
        if d.is_empty() { return None; }
        let mut mag: Vec<u32> = Vec::new();
        for c in d.chars() {
            let v = c.to_digit(radix)?;
            let mut carry = v as u64;
            for x in mag.iter_mut() { let t = *x as u64 * radix as u64 + carry; *x = t as u32; carry = t >> 32; }
            if carry > 0 { mag.push(carry as u32); }
        }
        Some(BigInt { neg, mag }.norm())
    }
    /// Texto do JavaScript (`StringToBigInt`): espaços nas pontas, vazio = 0n, `0x`/`0o`/`0b` sem sinal.
    pub fn from_js_str(s: &str) -> Option<BigInt> {
        let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if t.is_empty() { return Some(BigInt::zero()); }
        let b = t.as_bytes();
        if b.len() > 2 && b[0] == b'0' && matches!(b[1] | 0x20, b'x' | b'o' | b'b') {
            let radix = match b[1] | 0x20 { b'x' => 16, b'o' => 8, _ => 2 };
            return BigInt::parse(&t[2..], radix).filter(|_| !t[2..].starts_with(['+', '-']));
        }
        BigInt::parse(t, 10)
    }
    pub fn to_string_radix(&self, radix: u32) -> String {
        if self.is_zero() { return "0".into(); }
        // pedaços: o maior radix^k que cabe em 32 bits
        let (mut chunk, mut k) = (radix, 1u32);
        while (chunk as u64) * (radix as u64) <= u32::MAX as u64 { chunk *= radix; k += 1; }
        let mut digits: Vec<u8> = Vec::new();
        let mut cur = self.mag.clone();
        while !cur.is_empty() {
            let (q, mut r) = divmod_small(&cur, chunk);
            for _ in 0..k { if q.is_empty() && r == 0 { break; } digits.push(core::char::from_digit(r % radix, radix).unwrap_or('0') as u8); r /= radix; }
            cur = q;
        }
        if self.neg { digits.push(b'-'); }
        digits.reverse();
        String::from_utf8(digits).unwrap_or_default()
    }

    pub fn neg(&self) -> BigInt { BigInt { neg: !self.neg, mag: self.mag.clone() }.norm() }
    pub fn add(&self, o: &BigInt) -> BigInt {
        if self.neg == o.neg { return BigInt { neg: self.neg, mag: add_mag(&self.mag, &o.mag) }.norm(); }
        match cmp_mag(&self.mag, &o.mag) {
            Ordering::Equal => BigInt::zero(),
            Ordering::Greater => BigInt { neg: self.neg, mag: sub_mag(&self.mag, &o.mag) }.norm(),
            Ordering::Less => BigInt { neg: o.neg, mag: sub_mag(&o.mag, &self.mag) }.norm(),
        }
    }
    pub fn sub(&self, o: &BigInt) -> BigInt { self.add(&o.neg()) }
    pub fn mul(&self, o: &BigInt) -> BigInt { BigInt { neg: self.neg != o.neg, mag: mul_mag(&self.mag, &o.mag) }.norm() }
    /// Divisão truncada; `None` se o divisor for zero.
    pub fn divrem(&self, o: &BigInt) -> Option<(BigInt, BigInt)> {
        if o.is_zero() { return None; }
        let (q, r) = divmod_mag(&self.mag, &o.mag);
        Some((BigInt { neg: self.neg != o.neg, mag: q }.norm(), BigInt { neg: self.neg, mag: r }.norm()))
    }
    pub fn pow(&self, mut e: u64) -> BigInt {
        let mut base = self.clone();
        let mut r = BigInt::from_u64(1);
        while e > 0 { if e & 1 == 1 { r = r.mul(&base); } e >>= 1; if e > 0 { base = base.mul(&base); } }
        r
    }
    pub fn cmp(&self, o: &BigInt) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&self.mag, &o.mag),
            (true, true) => cmp_mag(&o.mag, &self.mag),
        }
    }
    /// Compara com um Number (`None` se for NaN).
    pub fn cmp_f64(&self, x: f64) -> Option<Ordering> {
        if x.is_nan() { return None; }
        if x == f64::INFINITY { return Some(Ordering::Less); }
        if x == f64::NEG_INFINITY { return Some(Ordering::Greater); }
        let t = libm::trunc(x);
        let tb = BigInt::from_f64(t)?;
        match self.cmp(&tb) {
            Ordering::Equal => Some(if x > t { Ordering::Less } else if x < t { Ordering::Greater } else { Ordering::Equal }),
            o => Some(o),
        }
    }
    pub fn shl(&self, n: i64) -> BigInt {
        if n < 0 { return self.shr(-n); }
        BigInt { neg: self.neg, mag: shl_mag(&self.mag, n as usize) }.norm()
    }
    /// Deslocamento aritmético (arredonda para baixo, como no complemento de dois).
    pub fn shr(&self, n: i64) -> BigInt {
        if n < 0 { return self.shl(-n); }
        let n = n as usize;
        if !self.neg { return BigInt { neg: false, mag: shr_mag(&self.mag, n) }.norm(); }
        // negativo: -((|x| - 1) >> n) - 1
        let m1 = sub_mag(&self.mag, &[1]);
        let q = shr_mag(&m1, n);
        BigInt { neg: true, mag: add_mag(&q, &[1]) }.norm()
    }

    /// Complemento de dois em `words` dígitos.
    fn twos(&self, words: usize) -> Vec<u32> {
        let mut v = self.mag.clone();
        v.resize(words, 0);
        if self.neg { for x in v.iter_mut() { *x = !*x; } let mut c = 1u64; for x in v.iter_mut() { let t = *x as u64 + c; *x = t as u32; c = t >> 32; if c == 0 { break; } } }
        v
    }
    fn from_twos(mut v: Vec<u32>) -> BigInt {
        let neg = v.last().is_some_and(|&h| h >> 31 == 1);
        if neg { for x in v.iter_mut() { *x = !*x; } let mut c = 1u64; for x in v.iter_mut() { let t = *x as u64 + c; *x = t as u32; c = t >> 32; if c == 0 { break; } } }
        BigInt { neg, mag: v }.norm()
    }
    fn bitop(&self, o: &BigInt, f: impl Fn(u32, u32) -> u32) -> BigInt {
        let w = self.mag.len().max(o.mag.len()) + 1;
        let (a, b) = (self.twos(w), o.twos(w));
        BigInt::from_twos(a.iter().zip(b.iter()).map(|(x, y)| f(*x, *y)).collect())
    }
    pub fn and(&self, o: &BigInt) -> BigInt { self.bitop(o, |x, y| x & y) }
    pub fn or(&self, o: &BigInt) -> BigInt { self.bitop(o, |x, y| x | y) }
    pub fn xor(&self, o: &BigInt) -> BigInt { self.bitop(o, |x, y| x ^ y) }
    pub fn not(&self) -> BigInt { self.neg().sub(&BigInt::from_u64(1)) }

    /// `BigInt.asUintN(bits, x)`: x mod 2^bits.
    pub fn as_uint_n(&self, bits: usize) -> BigInt {
        if bits == 0 { return BigInt::zero(); }
        let w = bits.div_ceil(32).max(self.mag.len()) + 1;
        let mut v = self.twos(w);
        v.truncate(bits.div_ceil(32));
        if bits % 32 != 0 { if let Some(h) = v.last_mut() { *h &= (1u32 << (bits % 32)) - 1; } }
        BigInt { neg: false, mag: v }.norm()
    }
    /// `BigInt.asIntN(bits, x)`: o mesmo, lido com sinal.
    pub fn as_int_n(&self, bits: usize) -> BigInt {
        if bits == 0 { return BigInt::zero(); }
        let u = self.as_uint_n(bits);
        let top = (bits - 1) / 32;
        let set = u.mag.get(top).is_some_and(|&x| x >> ((bits - 1) % 32) & 1 == 1);
        if set { u.sub(&BigInt::from_u64(1).shl(bits as i64)) } else { u }
    }
    /// Os 64 bits de baixo (para `BigInt64Array`).
    pub fn low_u64(&self) -> u64 { let v = self.twos(self.mag.len().max(2) + 1); v[0] as u64 | (v[1] as u64) << 32 }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn b(s: &str) -> BigInt { BigInt::parse(s, 10).unwrap() }
    #[test]
    fn aritmetica_basica() {
        assert_eq!(b("123456789012345678901234567890").mul(&b("987654321098765432109876543210")).to_string_radix(10), "121932631137021795226185032733622923332237463801111263526900");
        let (q, r) = b("121932631137021795226185032733622923332237463801111263526901").divrem(&b("987654321098765432109876543210")).unwrap();
        assert_eq!((q.to_string_radix(10).as_str(), r.to_string_radix(10).as_str()), ("123456789012345678901234567890", "1"));
        let (q, r) = b("-7").divrem(&b("2")).unwrap();
        assert_eq!((q.to_string_radix(10).as_str(), r.to_string_radix(10).as_str()), ("-3", "-1"));
        assert_eq!(b("2").pow(100).to_string_radix(16), "10000000000000000000000000");
        assert_eq!(b("-1").and(&b("255")).to_string_radix(10), "255");
        assert_eq!(b("-256").shr(4).to_string_radix(10), "-16");
        assert_eq!(b("-255").shr(4).to_string_radix(10), "-16");
        assert_eq!(b("255").as_int_n(8).to_string_radix(10), "-1");
        assert_eq!(b("-1").as_uint_n(64).to_string_radix(10), "18446744073709551615");
        assert_eq!(BigInt::from_f64(1e21).unwrap().to_string_radix(10), "1000000000000000000000");
        assert_eq!(b("9007199254740993").to_f64(), 9007199254740992.0);
        assert_eq!(b("9007199254740995").to_f64(), 9007199254740996.0);
        // divisões com muitos dígitos, conferidas multiplicando de volta
        let x = b("3").pow(500);
        let y = b("7").pow(130).add(&b("12345"));
        let (q, r) = x.divrem(&y).unwrap();
        assert_eq!(q.mul(&y).add(&r), x);
        assert!(r.cmp(&y) == Ordering::Less && !r.neg);
    }

    /// Divisão conferida com uma divisão bit a bit lenta, em tamanhos e padrões variados (dígitos cheios de 1s, zeros).
    #[test]
    fn divisao_confere_com_a_lenta() {
        fn slow(a: &BigInt, b: &BigInt) -> (BigInt, BigInt) {
            let mut q = BigInt::zero(); let mut r = BigInt::zero();
            for i in (0..a.bit_len()).rev() {
                r = r.shl(1);
                if a.mag[i / 32] >> (i % 32) & 1 == 1 { r = r.add(&BigInt::from_u64(1)); }
                if r.cmp(b) != Ordering::Less { r = r.sub(b); q = q.add(&BigInt::from_u64(1).shl(i as i64)); }
            }
            (q, r)
        }
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = move || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed };
        for round in 0..400 {
            let gen = |n: usize, next: &mut dyn FnMut() -> u64| -> BigInt {
                let mut m: Vec<u32> = (0..n).map(|_| { let v = next(); match v % 5 { 0 => u32::MAX, 1 => 0, _ => v as u32 } }).collect();
                if let Some(h) = m.last_mut() { if *h == 0 { *h = 1; } }
                BigInt { neg: false, mag: m }.norm()
            };
            let la = 1 + (next() % 9) as usize; let lb = 1 + (next() % la as u64) as usize;
            let a = gen(la, &mut next); let b = gen(lb, &mut next);
            if b.is_zero() { continue; }
            let (q, r) = a.divrem(&b).unwrap();
            let (q2, r2) = slow(&a, &b);
            assert_eq!((q.to_string_radix(16), r.to_string_radix(16)), (q2.to_string_radix(16), r2.to_string_radix(16)), "rodada {round}: {} / {}", a.to_string_radix(16), b.to_string_radix(16));
            assert_eq!(BigInt::parse(&a.to_string_radix(10), 10).unwrap(), a);
        }
    }
}
