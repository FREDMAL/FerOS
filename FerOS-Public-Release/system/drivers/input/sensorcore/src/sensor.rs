//! **Sensor HID** (página de uso 0x20, "Sensors"): parser do descritor de relatório e o acelerômetro 3D.
//!
//! O firmware do ISH apresenta os sensores como um dispositivo HID comum. Cada sensor é uma coleção física (o
//! acelerômetro 3D é o uso 0x200073) com um número de relatório próprio. Os **relatórios de entrada** trazem os dados
//! (eixos X/Y/Z em 0x200453..0x200455, com o expoente da unidade). Os **relatórios de propriedade** (feature)
//! controlam o sensor: estado de energia (0x200319: D0 = ligado), estado de relato (0x200316: "todos os eventos") e o
//! intervalo entre relatórios (0x20030E, em ms). Por padrão o sensor pode estar desligado ou calado: o driver lê a
//! propriedade, liga e escolhe o intervalo, e manda de volta.
//!
//! Os estados são "seletores": a propriedade é um campo-vetor cujos usos são as opções (D0..D4, ou nenhum/todos/...)
//! e o valor escrito é `mínimo lógico + posição da opção`, como no `hid-sensor-hub` do Linux.
use alloc::vec::Vec;

pub const PAGE_SENSOR: u32 = 0x20;
pub const U_SENSOR: u32 = 0x20_0001;
pub const U_ACCEL_3D: u32 = 0x20_0073;
pub const U_ACCEL: u32 = 0x20_0452;
pub const U_ACCEL_X: u32 = 0x20_0453;
pub const U_ACCEL_Y: u32 = 0x20_0454;
pub const U_ACCEL_Z: u32 = 0x20_0455;
pub const U_REPORT_INTERVAL: u32 = 0x20_030E;
pub const U_REPORTING_STATE: u32 = 0x20_0316;
pub const U_POWER_STATE: u32 = 0x20_0319;
/// Opções: relatar todos os eventos; energia D0 (ligado).
pub const U_REPORTING_ALL: u32 = 0x20_0841;
pub const U_POWER_D0: u32 = 0x20_0851;
/// Variantes antigas (rascunho de 2011) das mesmas opções, que alguns firmwares ainda usam.
pub const U_REPORTING_ALL_OLD: u32 = 0x20_0801;
pub const U_POWER_D0_OLD: u32 = 0x20_0811;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Main { Input, Output, Feature }

/// Um campo do relatório (vetores de valores separados em um campo por elemento; seletores ficam inteiros).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub main: Main,
    pub report_id: u8,
    /// Posição em bits a partir do primeiro byte DEPOIS do número do relatório.
    pub bit_off: u32,
    pub size: u32,
    /// Elementos (seletores: quantos valores cabem; valores: sempre 1 depois de separados).
    pub count: u32,
    pub lmin: i32,
    pub lmax: i32,
    /// Expoente da unidade (valor real = bruto × 10^exp).
    pub exp: i8,
    /// Usos (página << 16 | uso). Seletor: as opções; valor: o uso do elemento.
    pub usages: Vec<u32>,
    pub array: bool,
    /// Usos das coleções abertas (de fora para dentro).
    pub colls: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Desc { pub fields: Vec<Field>, pub uses_ids: bool }

#[derive(Clone, Copy, Default)]
struct Global { page: u32, lmin: i32, lmax: i32, size: u32, count: u32, id: u8, exp: i8 }

fn item_val(d: &[u8]) -> (u32, i32) {
    let mut u = 0u32;
    for (i, &b) in d.iter().enumerate() { u |= (b as u32) << (8 * i); }
    let s = match d.len() { 1 => u as u8 as i8 as i32, 2 => u as u16 as i16 as i32, 4 => u as i32, _ => 0 };
    (u, s)
}

/// Expoente da unidade no formato HID (4 bits com sinal: 0x8..0xF = -8..-1).
pub fn unit_exp(v: u32) -> i8 { let n = (v & 0xF) as i8; if n >= 8 { n - 16 } else { n } }

const MAX_FIELDS: usize = 512;

impl Desc {
    pub fn parse(d: &[u8]) -> Desc {
        let mut out = Desc::default();
        let (mut g, mut stack) = (Global::default(), Vec::<Global>::new());
        let mut usages: Vec<u32> = Vec::new();
        let (mut umin, mut umax) = (None::<u32>, None::<u32>);
        let mut colls: Vec<u32> = Vec::new();
        // posição em bits por (tipo, número do relatório)
        let mut offs: Vec<(Main, u8, u32)> = Vec::new();
        let mut i = 0;
        while i < d.len() {
            let p = d[i];
            if p == 0xFE { i += 3 + *d.get(i + 1).unwrap_or(&0) as usize; continue; }
            let n = match p & 3 { 3 => 4, k => k as usize };
            if i + 1 + n > d.len() { break; }
            let (u, s) = item_val(&d[i + 1..i + 1 + n]);
            let (ty, tag) = ((p >> 2) & 3, p >> 4);
            let full = |u: u32, page: u32| if n == 4 { u } else { page << 16 | (u & 0xFFFF) };
            match (ty, tag) {
                (1, 0) => g.page = u & 0xFFFF,
                (1, 1) => g.lmin = s,
                (1, 2) => g.lmax = if g.lmin < 0 { s } else { u as i32 },
                (1, 5) => g.exp = unit_exp(u),
                (1, 7) => g.size = u,
                (1, 8) => { g.id = u as u8; out.uses_ids = true; }
                (1, 9) => g.count = u,
                (1, 10) => stack.push(g),
                (1, 11) => if let Some(x) = stack.pop() { g = x },
                (2, 0) => if usages.len() < 256 { usages.push(full(u, g.page)) },
                (2, 1) => umin = Some(full(u, g.page)),
                (2, 2) => umax = Some(full(u, g.page)),
                (0, 10) => {
                    colls.push(usages.first().copied().unwrap_or(0));
                    usages.clear(); umin = None; umax = None;
                }
                (0, 12) => { colls.pop(); usages.clear(); umin = None; umax = None; }
                (0, 8) | (0, 9) | (0, 11) => {
                    let main = match tag { 8 => Main::Input, 9 => Main::Output, _ => Main::Feature };
                    if let (Some(a), Some(b)) = (umin, umax) { let mut x = a; while x <= b && usages.len() < 256 { usages.push(x); x += 1; } }
                    let k = match offs.iter().position(|o| o.0 == main && o.1 == g.id) { Some(k) => k, None => { offs.push((main, g.id, 0)); offs.len() - 1 } };
                    let base = offs[k].2;
                    let constant = u & 1 != 0;
                    let array = u & 2 == 0;
                    if !constant && out.fields.len() < MAX_FIELDS {
                        if array {
                            out.fields.push(Field { main, report_id: g.id, bit_off: base, size: g.size, count: g.count, lmin: g.lmin, lmax: g.lmax, exp: g.exp, usages: usages.clone(), array: true, colls: colls.clone() });
                        } else {
                            for e in 0..g.count {
                                let us = if usages.is_empty() { 0 } else { usages[(e as usize).min(usages.len() - 1)] };
                                out.fields.push(Field { main, report_id: g.id, bit_off: base + e * g.size, size: g.size, count: 1, lmin: g.lmin, lmax: g.lmax, exp: g.exp, usages: alloc::vec![us], array: false, colls: colls.clone() });
                            }
                        }
                    }
                    offs[k].2 = base + g.size * g.count;
                    usages.clear(); umin = None; umax = None;
                }
                _ => {}
            }
            i += 1 + n;
        }
        out
    }

    /// Tamanho em bytes de um relatório (com o byte do número, se o descritor usa números).
    pub fn report_len(&self, main: Main, id: u8) -> usize {
        let bits = self.fields.iter().filter(|f| f.main == main && f.report_id == id).map(|f| f.bit_off + f.size * f.count).max().unwrap_or(0);
        bits.div_ceil(8) as usize + self.uses_ids as usize
    }
}

/// Lê `size` bits a partir de `off` (bits) de `b`.
pub fn get_bits(b: &[u8], off: u32, size: u32) -> Option<u32> {
    if size == 0 || size > 32 || (off + size).div_ceil(8) as usize > b.len() { return None; }
    let mut v = 0u64;
    for k in 0..size { let bit = off + k; if b[(bit / 8) as usize] >> (bit % 8) & 1 != 0 { v |= 1 << k; } }
    Some(v as u32)
}
pub fn set_bits(b: &mut [u8], off: u32, size: u32, v: u32) -> bool {
    if size == 0 || size > 32 || (off + size).div_ceil(8) as usize > b.len() { return false; }
    for k in 0..size { let bit = off + k; let (i, m) = ((bit / 8) as usize, 1u8 << (bit % 8)); if v >> k & 1 != 0 { b[i] |= m; } else { b[i] &= !m; } }
    true
}
fn signed(v: u32, size: u32, lmin: i32) -> i32 { if lmin < 0 && size < 32 && v >> (size - 1) & 1 != 0 { (v | !((1u32 << size) - 1)) as i32 } else { v as i32 } }

/// Posição de um valor num relatório.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Val { pub bit_off: u32, pub size: u32, pub lmin: i32, pub lmax: i32, pub exp: i8 }
impl Val {
    fn of(f: &Field) -> Val { Val { bit_off: f.bit_off, size: f.size, lmin: f.lmin, lmax: f.lmax, exp: f.exp } }
    /// Valor real de um relatório (`data` já sem o byte do número).
    pub fn read(&self, data: &[u8]) -> Option<f32> {
        let raw = signed(get_bits(data, self.bit_off, self.size)?, self.size, self.lmin);
        Some(raw as f32 * libm::powf(10.0, self.exp as f32))
    }
    pub fn write_raw(&self, data: &mut [u8], v: i32) -> bool {
        let v = if self.lmin <= self.lmax { v.clamp(self.lmin, self.lmax) } else { v };
        set_bits(data, self.bit_off, self.size, v as u32)
    }
}

/// O acelerômetro 3D achado no descritor.
#[derive(Clone, Debug, PartialEq)]
pub struct Accel {
    pub report_id: u8,
    pub uses_ids: bool,
    pub x: Val,
    pub y: Val,
    pub z: Val,
    /// Número do relatório de propriedade (normalmente o mesmo) e seu tamanho em bytes (com o número).
    pub feature_id: u8,
    pub feature_len: usize,
    /// (posição, valor de "ligado") e (posição, valor de "todos os eventos").
    pub power: Option<(Val, i32)>,
    pub reporting: Option<(Val, i32)>,
    pub interval: Option<Val>,
    pub input_len: usize,
}

fn selector(fields: &[&Field], prop: u32, want: &[u32]) -> Option<(Val, i32)> {
    // seletor (vetor cujas opções são os usos)
    for f in fields.iter().filter(|f| f.array) {
        if let Some(k) = f.usages.iter().position(|u| want.contains(u)) { return Some((Val::of(f), f.lmin + k as i32)); }
    }
    // variante "valor" (sem as opções no descritor): a segunda opção (depois de "indefinido") é a que liga
    fields.iter().find(|f| !f.array && (f.usages.first() == Some(&prop) || f.colls.last() == Some(&prop))).map(|f| (Val::of(f), f.lmin + 1))
}

impl Accel {
    /// Acha o acelerômetro 3D: campos de entrada X/Y/Z (ou "aceleração" com 3 elementos) dentro da coleção 0x200073.
    pub fn find(d: &Desc) -> Option<Accel> {
        let in_accel = |f: &Field| f.colls.contains(&U_ACCEL_3D);
        let inputs: Vec<&Field> = d.fields.iter().filter(|f| f.main == Main::Input && in_accel(f)).collect();
        let by = |u: u32| inputs.iter().find(|f| f.usages.first() == Some(&u)).copied();
        let (x, y, z) = match (by(U_ACCEL_X), by(U_ACCEL_Y), by(U_ACCEL_Z)) {
            (Some(x), Some(y), Some(z)) => (x, y, z),
            _ => {
                let a: Vec<&&Field> = inputs.iter().filter(|f| f.usages.first() == Some(&U_ACCEL)).collect();
                if a.len() < 3 { return None; }
                (*a[0], *a[1], *a[2])
            }
        };
        let id = x.report_id;
        let feats: Vec<&Field> = d.fields.iter().filter(|f| f.main == Main::Feature && in_accel(f)).collect();
        let fid = feats.first().map_or(id, |f| f.report_id);
        let feats: Vec<&Field> = feats.into_iter().filter(|f| f.report_id == fid).collect();
        let interval = feats.iter().find(|f| !f.array && f.usages.first() == Some(&U_REPORT_INTERVAL)).map(|f| Val::of(f));
        let power_fields: Vec<&Field> = feats.iter().copied().filter(|f| f.colls.last() == Some(&U_POWER_STATE) || f.usages.contains(&U_POWER_D0) || f.usages.contains(&U_POWER_D0_OLD) || f.usages.first() == Some(&U_POWER_STATE)).collect();
        let rep_fields: Vec<&Field> = feats.iter().copied().filter(|f| f.colls.last() == Some(&U_REPORTING_STATE) || f.usages.contains(&U_REPORTING_ALL) || f.usages.contains(&U_REPORTING_ALL_OLD) || f.usages.first() == Some(&U_REPORTING_STATE)).collect();
        Some(Accel {
            report_id: id, uses_ids: d.uses_ids, x: Val::of(x), y: Val::of(y), z: Val::of(z),
            feature_id: fid, feature_len: d.report_len(Main::Feature, fid),
            power: selector(&power_fields, U_POWER_STATE, &[U_POWER_D0, U_POWER_D0_OLD]),
            reporting: selector(&rep_fields, U_REPORTING_STATE, &[U_REPORTING_ALL, U_REPORTING_ALL_OLD]),
            interval, input_len: d.report_len(Main::Input, id),
        })
    }

    /// Gravidade (x, y, z) de um relatório de entrada (com o número do relatório no primeiro byte, se houver).
    /// `None` se o relatório é de outro sensor ou curto demais.
    pub fn read(&self, report: &[u8]) -> Option<(f32, f32, f32)> {
        let data = if self.uses_ids { if report.first() != Some(&self.report_id) { return None; } &report[1..] } else { report };
        Some((self.x.read(data)?, self.y.read(data)?, self.z.read(data)?))
    }

    /// Relatório de propriedade com o sensor ligado, relatando tudo, a cada `interval_ms`. `current` é o que o
    /// firmware devolveu (os outros campos ficam como estão); vazio = começa do zero.
    pub fn configure(&self, current: &[u8], interval_ms: u32) -> Vec<u8> {
        let mut r = alloc::vec![0u8; self.feature_len.max(1 + self.uses_ids as usize)];
        let n = current.len().min(r.len());
        r[..n].copy_from_slice(&current[..n]);
        if self.uses_ids { r[0] = self.feature_id; }
        let skip = self.uses_ids as usize;
        let data = &mut r[skip..];
        if let Some((v, on)) = self.power { v.write_raw(data, on); }
        if let Some((v, all)) = self.reporting { v.write_raw(data, all); }
        if let Some(v) = self.interval {
            // o intervalo pode ter expoente (ms × 10^exp): o bruto é ms / 10^exp
            let raw = libm::roundf(interval_ms as f32 / libm::powf(10.0, v.exp as f32)) as i32;
            v.write_raw(data, raw);
        }
        r
    }
}
