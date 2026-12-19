//! C31: memória dos `ArrayBuffer` e as visões sobre ela (arrays tipados e `DataView`).
//!
//! Um `ArrayBuffer` é um `Rc<RefCell<Vec<u8>>>`; cada array tipado guarda o mesmo `Rc` com deslocamento, número de
//! elementos e tipo, então `new Uint8Array(f32.buffer)` vê os bytes do `Float32Array` (little-endian, como o x86).
use crate::bigint::BigInt;
use crate::value::{to_int32, Oid, Value};
use alloc::rc::Rc;
use core::cell::RefCell;

pub type Bytes = Rc<RefCell<alloc::vec::Vec<u8>>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ta { U8, I8, U16, I16, U32, I32, F32, F64, U8C, BI64, BU64 }

pub const ALL: [Ta; 11] = [Ta::I8, Ta::U8, Ta::U8C, Ta::I16, Ta::U16, Ta::I32, Ta::U32, Ta::F32, Ta::F64, Ta::BI64, Ta::BU64];

impl Ta {
    pub fn size(self) -> usize { match self { Ta::U8 | Ta::I8 | Ta::U8C => 1, Ta::U16 | Ta::I16 => 2, Ta::U32 | Ta::I32 | Ta::F32 => 4, _ => 8 } }
    pub fn is_big(self) -> bool { matches!(self, Ta::BI64 | Ta::BU64) }
    pub fn name(self) -> &'static str {
        match self {
            Ta::U8 => "Uint8Array", Ta::I8 => "Int8Array", Ta::U16 => "Uint16Array", Ta::I16 => "Int16Array", Ta::U32 => "Uint32Array",
            Ta::I32 => "Int32Array", Ta::F32 => "Float32Array", Ta::F64 => "Float64Array", Ta::U8C => "Uint8ClampedArray",
            Ta::BI64 => "BigInt64Array", Ta::BU64 => "BigUint64Array",
        }
    }
    pub fn index(self) -> usize { ALL.iter().position(|t| *t == self).unwrap_or(0) }
}

/// Visão sobre um buffer: arrays tipados (`len` elementos) e `DataView` (`ty` = U8, `len` bytes).
#[derive(Clone)]
pub struct View { pub buf: Bytes, pub buf_obj: Oid, pub off: usize, pub len: usize, pub ty: Ta }

impl View {
    pub fn byte_len(&self) -> usize { self.len * self.ty.size() }
    /// Os bytes ainda existem (um buffer transferido fica vazio).
    pub fn alive(&self) -> bool { self.off + self.byte_len() <= self.buf.borrow().len() }
    pub fn get(&self, i: usize) -> Option<Value> {
        if i >= self.len || !self.alive() { return None; }
        let b = self.buf.borrow();
        let p = self.off + i * self.ty.size();
        Some(decode(self.ty, &b[p..p + self.ty.size()], true))
    }
    /// Grava um valor já convertido (`Num` ou `Big`, conforme o tipo).
    pub fn set_raw(&self, i: usize, v: &Value) {
        if i >= self.len || !self.alive() { return; }
        let mut b = self.buf.borrow_mut();
        let p = self.off + i * self.ty.size();
        encode(self.ty, v, &mut b[p..p + self.ty.size()], true);
    }
}

/// ToUint8Clamp: arredonda meio para o par.
fn clamp_u8(x: f64) -> u8 {
    if x.is_nan() || x <= 0.0 { return 0; }
    if x >= 255.0 { return 255; }
    let f = libm::floor(x);
    if f + 0.5 < x { return (f + 1.0) as u8; }
    if x < f + 0.5 { return f as u8; }
    if (f as u8) % 2 == 0 { f as u8 } else { f as u8 + 1 }
}

/// Bytes → valor do tipo (`le` = little-endian).
pub fn decode(ty: Ta, s: &[u8], le: bool) -> Value {
    let mut a = [0u8; 8];
    a[..s.len()].copy_from_slice(s);
    if !le { a[..s.len()].reverse(); }
    match ty {
        Ta::U8 | Ta::U8C => Value::Num(a[0] as f64),
        Ta::I8 => Value::Num(a[0] as i8 as f64),
        Ta::U16 => Value::Num(u16::from_le_bytes([a[0], a[1]]) as f64),
        Ta::I16 => Value::Num(i16::from_le_bytes([a[0], a[1]]) as f64),
        Ta::U32 => Value::Num(u32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64),
        Ta::I32 => Value::Num(i32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64),
        Ta::F32 => Value::Num(f32::from_le_bytes([a[0], a[1], a[2], a[3]]) as f64),
        Ta::F64 => Value::Num(f64::from_le_bytes(a)),
        Ta::BI64 => Value::Big(Rc::new(BigInt::from_i64(i64::from_le_bytes(a)))),
        Ta::BU64 => Value::Big(Rc::new(BigInt::from_u64(u64::from_le_bytes(a)))),
    }
}

/// Valor já convertido → bytes.
pub fn encode(ty: Ta, v: &Value, out: &mut [u8], le: bool) {
    let n = match v { Value::Num(n) => *n, _ => 0.0 };
    let mut a = [0u8; 8];
    match ty {
        Ta::U8 | Ta::I8 => a[0] = to_int32(n) as u8,
        Ta::U8C => a[0] = clamp_u8(n),
        Ta::U16 | Ta::I16 => a[..2].copy_from_slice(&(to_int32(n) as u16).to_le_bytes()),
        Ta::U32 | Ta::I32 => a[..4].copy_from_slice(&(to_int32(n) as u32).to_le_bytes()),
        Ta::F32 => a[..4].copy_from_slice(&(n as f32).to_le_bytes()),
        Ta::F64 => a.copy_from_slice(&n.to_le_bytes()),
        Ta::BI64 | Ta::BU64 => { let u = match v { Value::Big(b) => b.low_u64(), _ => 0 }; a.copy_from_slice(&u.to_le_bytes()); }
    }
    let k = ty.size();
    if !le { a[..k].reverse(); }
    out[..k].copy_from_slice(&a[..k]);
}

/// Índice inteiro canônico (`"3"`; `"-0"`, `"1.5"`, `"-1"` também são numéricos, mas nunca acham elemento).
pub fn numeric_key(k: &str) -> Option<Option<usize>> {
    if let Some(i) = crate::value::array_index(k) { return Some(Some(i)); }
    if k == "-0" { return Some(None); }
    let n = crate::value::str_to_num(k);
    if !n.is_nan() && crate::value::num_to_string(n) == k { return Some(None); }
    if k == "Infinity" || k == "-Infinity" || k == "NaN" { return Some(None); }
    None
}
