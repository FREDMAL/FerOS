//! Valores do JavaScript e as conversões da especificação (ToNumber, ToString de número, etc.).
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};

/// `f64::fract` não existe sem `std`.
pub trait FractExt { fn fract(self) -> f64; }
impl FractExt for f64 { #[inline] fn fract(self) -> f64 { self - libm::trunc(self) } }

/// Índice de um objeto no heap do `Rt`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Oid(pub u32);

#[derive(Clone, Debug)]
pub enum Value {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    /// Símbolo: a chave interna única (nunca colide com um nome escrito) e a descrição vem depois de `\0`.
    Sym(Rc<str>),
    Obj(Oid),
    /// C31: `BigInt` (imutável; compartilhado).
    Big(Rc<crate::bigint::BigInt>),
}

/// C31: chave do "buraco" de array (`new Array(3)`, `[1, , 3]`, `a[10] = x` além do fim): `map`/`forEach` & cia.
/// pulam; ler dá `undefined`. Só existe dentro do `Vec` de um array.
pub const HOLE: &str = "\0hole\0";

impl Value {
    pub fn hole() -> Value { Value::Sym(Rc::from(HOLE)) }
    #[inline] pub fn is_hole(&self) -> bool { matches!(self, Value::Sym(k) if &**k == HOLE) }
    /// O valor visto de fora (buraco = `undefined`).
    #[inline] pub fn unhole(self) -> Value { if self.is_hole() { Value::Undef } else { self } }
    pub fn str(s: &str) -> Value { Value::Str(Rc::from(s)) }
    pub fn is_nullish(&self) -> bool { matches!(self, Value::Undef | Value::Null) }
    pub fn as_obj(&self) -> Option<Oid> { if let Value::Obj(o) = self { Some(*o) } else { None } }
    pub fn truthy(&self) -> bool {
        match self {
            Value::Undef | Value::Null => false,
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0 && !n.is_nan(),
            Value::Str(s) => !s.is_empty(),
            Value::Sym(_) | Value::Obj(_) => true,
            Value::Big(b) => !b.is_zero(),
        }
    }
}

impl PartialEq for Value {
    /// `===` (SameValue para NaN fica de fora: NaN !== NaN).
    fn eq(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Undef, Value::Undef) | (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Sym(a), Value::Sym(b)) => Rc::ptr_eq(a, b) || a == b,
            (Value::Obj(a), Value::Obj(b)) => a == b,
            (Value::Big(a), Value::Big(b)) => a == b,
            _ => false,
        }
    }
}

/// C31: descrição de um símbolo (`None` em `Symbol()`, sem descrição; a chave guarda `\u{1}` nesse caso).
pub fn sym_description(k: &str) -> Option<&str> { let d = k.split('\0').nth(1).unwrap_or(""); if d == "\u{1}" { None } else { Some(d) } }
/// `String(símbolo)`: `Symbol(descrição)`.
pub fn sym_text(k: &str) -> String { format!("Symbol({})", sym_description(k).unwrap_or("")) }

/// Texto → número (ToNumber de string): espaços nas pontas, vazio = 0, `0x`/`0o`/`0b`, `Infinity`.
pub fn str_to_num(s: &str) -> f64 {
    let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if t.is_empty() { return 0.0; }
    let (neg, body) = match t.as_bytes()[0] { b'-' => (true, &t[1..]), b'+' => (false, &t[1..]), _ => (false, t) };
    let v = if body == "Infinity" { f64::INFINITY }
        else if body.len() > 2 && body.as_bytes()[0] == b'0' && matches!(body.as_bytes()[1] | 0x20, b'x' | b'o' | b'b') {
            if t.starts_with(['-', '+']) { return f64::NAN; }
            let radix = match body.as_bytes()[1] | 0x20 { b'x' => 16, b'o' => 8, _ => 2 };
            let mut v = 0f64;
            for c in body[2..].chars() { match c.to_digit(radix) { Some(d) => v = v * radix as f64 + d as f64, None => return f64::NAN } }
            v
        } else {
            if body.is_empty() || !body.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-')) { return f64::NAN; }
            if body.starts_with(['e', 'E']) || body == "." { return f64::NAN; }
            match body.parse::<f64>() { Ok(v) => v, Err(_) => return f64::NAN }
        };
    if neg { -v } else { v }
}

/// Número → texto como o JavaScript escreve (Number.prototype.toString(10)): o menor texto que volta ao mesmo número,
/// notação exponencial abaixo de 1e-6 e a partir de 1e21.
pub fn num_to_string(n: f64) -> String {
    if n.is_nan() { return "NaN".into(); }
    if n == 0.0 { return "0".into(); }
    if n.is_infinite() { return if n > 0.0 { "Infinity".into() } else { "-Infinity".into() }; }
    if n.fract() == 0.0 && n.abs() < 1e21 { return format!("{}", n as i128); }
    // dígitos mínimos (o `{}` do Rust já dá o mais curto que volta ao mesmo f64) → reescreve no formato do JS
    let s = format!("{:e}", n);
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let k = digits.len() as i32;
    let e = exp + 1; // posição do ponto decimal relativa ao começo dos dígitos
    let mut out = String::new();
    if neg { out.push('-'); }
    if k <= e && e <= 21 {
        out.push_str(&digits);
        for _ in 0..(e - k) { out.push('0'); }
    } else if 0 < e && e <= 21 {
        out.push_str(&digits[..e as usize]);
        out.push('.');
        out.push_str(&digits[e as usize..]);
    } else if -6 < e && e <= 0 {
        out.push_str("0.");
        for _ in 0..(-e) { out.push('0'); }
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 { out.push('.'); out.push_str(&digits[1..]); }
        out.push('e');
        out.push(if e - 1 >= 0 { '+' } else { '-' });
        out.push_str(&(e - 1).abs().to_string());
    }
    out
}

/// Número em outra base (2..36), como `n.toString(radix)`.
pub fn num_to_radix(n: f64, radix: u32) -> String {
    if radix == 10 || n.is_nan() || n.is_infinite() { return num_to_string(n); }
    let neg = n < 0.0;
    let mut int = libm::floor(n.abs());
    let mut frac = n.abs() - int;
    let mut ds = alloc::vec::Vec::new();
    if int == 0.0 { ds.push(b'0'); }
    while int >= 1.0 { let d = libm::fmod(int, radix as f64) as u32; ds.push(core::char::from_digit(d, radix).unwrap_or('0') as u8); int = libm::floor(int / radix as f64); }
    ds.reverse();
    let mut s = String::from_utf8(ds).unwrap_or_default();
    if frac > 0.0 {
        s.push('.');
        for _ in 0..20 { frac *= radix as f64; let d = libm::floor(frac) as u32; s.push(core::char::from_digit(d, radix).unwrap_or('0')); frac -= d as f64; if frac <= 0.0 { break; } }
    }
    if neg { format!("-{s}") } else { s }
}

/// Índice de array (`"0"`, `"12"`; não `"01"` nem `"-1"`).
pub fn array_index(k: &str) -> Option<usize> {
    let b = k.as_bytes();
    if b.is_empty() || b.len() > 10 || (b.len() > 1 && b[0] == b'0') || !b.iter().all(|c| c.is_ascii_digit()) { return None; }
    k.parse::<u32>().ok().filter(|v| *v != u32::MAX).map(|v| v as usize)
}

pub fn to_int32(n: f64) -> i32 {
    if !n.is_finite() { return 0; }
    let m = libm::fmod(libm::trunc(n), 4294967296.0);
    let m = if m < 0.0 { m + 4294967296.0 } else { m };
    (m as u64 as u32) as i32
}
pub fn to_uint32(n: f64) -> u32 { to_int32(n) as u32 }
pub fn to_integer(n: f64) -> f64 { if n.is_nan() { 0.0 } else { libm::trunc(n) } }
