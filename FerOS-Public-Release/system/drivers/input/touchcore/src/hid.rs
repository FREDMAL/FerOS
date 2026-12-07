//! Descritor de relatorio HID (so o necessario para a tela de toque) e extracao do dedo primario.
use alloc::vec::Vec;

pub const PAGE_GENERIC: u16 = 0x01;
pub const PAGE_DIGITIZER: u16 = 0x0D;
pub const U_TOUCHSCREEN: u16 = 0x04;
pub const U_TOUCHPAD: u16 = 0x05;
pub const U_TIP: u16 = 0x42;
pub const U_INRANGE: u16 = 0x32;
pub const U_CONTACT_ID: u16 = 0x51;
pub const U_CONTACT_COUNT: u16 = 0x54;
pub const U_X: u16 = 0x30;
pub const U_Y: u16 = 0x31;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub report_id: u8,
    pub bit_off: u32,
    pub size: u32,
    pub page: u16,
    pub usage: u16,
    pub lmin: i32,
    pub lmax: i32,
    /// Usage (pagina, uso) da colecao de aplicacao onde o campo mora.
    pub app: (u16, u16),
}

#[derive(Debug, Default, Clone)]
pub struct Layout {
    pub fields: Vec<Field>,
    pub uses_ids: bool,
}

const MAX_FIELDS: usize = 256;

fn item_val(data: &[u8]) -> (u32, i32) {
    let mut u = 0u32;
    for (i, &b) in data.iter().enumerate() { u |= (b as u32) << (8 * i); }
    let s = match data.len() { 1 => u as u8 as i8 as i32, 2 => u as u16 as i16 as i32, 4 => u as i32, _ => 0 };
    (u, s)
}

#[derive(Clone, Copy, Default)]
struct Global { page: u16, lmin: i32, lmax: i32, size: u32, count: u32, id: u8 }

impl Layout {
    pub fn parse(d: &[u8]) -> Layout {
        let mut lay = Layout::default();
        let (mut g, mut stack) = (Global::default(), Vec::<Global>::new());
        let mut usages: Vec<u32> = Vec::new();
        let (mut umin, mut umax) = (None::<u32>, None::<u32>);
        let mut offs: Vec<(u8, u32)> = Vec::new();
        let mut coll: Vec<(u16, u16)> = Vec::new();
        let mut i = 0;
        while i < d.len() {
            let p = d[i];
            if p == 0xFE { i += 3 + *d.get(i + 1).unwrap_or(&0) as usize; continue; } // item longo: ignora
            let n = match p & 3 { 3 => 4, k => k as usize };
            if i + 1 + n > d.len() { break; }
            let (u, s) = item_val(&d[i + 1..i + 1 + n]);
            let (ty, tag) = ((p >> 2) & 3, p >> 4);
            match (ty, tag) {
                (1, 0) => g.page = u as u16,
                (1, 1) => g.lmin = s,
                (1, 2) => g.lmax = if g.lmin < 0 { s } else if n == 4 { u as i32 } else { u as i32 }, // max sem sinal quando min >= 0
                (1, 7) => g.size = u,
                (1, 8) => { g.id = u as u8; lay.uses_ids = true; }
                (1, 9) => g.count = u,
                (1, 10) => stack.push(g),
                (1, 11) => if let Some(x) = stack.pop() { g = x },
                (2, 0) => { if usages.len() < 128 { usages.push(if n == 4 { u } else { (g.page as u32) << 16 | u }); } }
                (2, 1) => umin = Some(u),
                (2, 2) => umax = Some(u),
                (0, 10) => { // collection
                    let us = usages.first().copied().unwrap_or(0);
                    coll.push(((us >> 16) as u16, us as u16));
                    usages.clear(); umin = None; umax = None;
                }
                (0, 12) => { coll.pop(); usages.clear(); umin = None; umax = None; }
                (0, 8) => { // input
                    let constant = u & 1 != 0;
                    let variable = u & 2 != 0;
                    let bits = g.size.saturating_mul(g.count);
                    let slot = match offs.iter().position(|e| e.0 == g.id) { Some(k) => k, None => { offs.push((g.id, 0)); offs.len() - 1 } };
                    let base = offs[slot].1;
                    if !constant && variable && g.size > 0 && g.size <= 32 && coll.len() > 0 {
                        let app = coll[0];
                        for k in 0..g.count {
                            let us = if let (Some(a), Some(b)) = (umin, umax) { let v = a + k.min(b.saturating_sub(a)); (g.page as u32) << 16 | v }
                                     else { usages.get(k as usize).or(usages.last()).copied().unwrap_or(0) };
                            let (pg, uu) = if us >> 16 != 0 { ((us >> 16) as u16, us as u16) } else { (g.page, us as u16) };
                            if lay.fields.len() < MAX_FIELDS {
                                lay.fields.push(Field { report_id: g.id, bit_off: base + k * g.size, size: g.size, page: pg, usage: uu, lmin: g.lmin, lmax: g.lmax, app });
                            }
                        }
                    }
                    offs[slot].1 = base.saturating_add(bits);
                    usages.clear(); umin = None; umax = None;
                }
                (0, 9) | (0, 11) => { usages.clear(); umin = None; umax = None; }
                _ => {}
            }
            i += 1 + n;
        }
        lay
    }

    /// Escolhe a aplicacao de toque: tela (0x0D:0x04) de preferencia; senao touchpad (0x0D:0x05).
    pub fn touch_app(&self) -> Option<(u16, u16)> {
        for want in [U_TOUCHSCREEN, U_TOUCHPAD] {
            if self.fields.iter().any(|f| f.app == (PAGE_DIGITIZER, want) && f.page == PAGE_GENERIC && f.usage == U_X) { return Some((PAGE_DIGITIZER, want)); }
        }
        None
    }

    /// Maior valor logico de X e de Y do primeiro contato do toque.
    pub fn xy_range(&self) -> Option<(i32, i32)> {
        let app = self.touch_app()?;
        let x = self.fields.iter().find(|f| f.app == app && f.page == PAGE_GENERIC && f.usage == U_X)?;
        let y = self.fields.iter().find(|f| f.app == app && f.page == PAGE_GENERIC && f.usage == U_Y)?;
        Some((x.lmax.max(1), y.lmax.max(1)))
    }

    /// Tamanho (bytes, sem o id) do relatorio com esse id.
    pub fn report_bytes(&self, id: u8) -> usize {
        let end = self.fields.iter().filter(|f| f.report_id == id).map(|f| f.bit_off + f.size).max().unwrap_or(0);
        end.div_ceil(8) as usize
    }
}

fn extract(data: &[u8], bit_off: u32, size: u32, signed: bool) -> Option<i64> {
    let end = bit_off + size;
    if end as usize > data.len() * 8 { return None; }
    let mut v = 0u64;
    for b in 0..size { let bit = bit_off + b; if data[(bit / 8) as usize] >> (bit % 8) & 1 != 0 { v |= 1 << b; } }
    Some(if signed && size < 64 && v >> (size - 1) & 1 != 0 { (v | !0u64 << size) as i64 } else { v as i64 })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contact { pub id: i64, pub tip: bool, pub x: i64, pub y: i64 }

/// Saida para o shell: posicao normalizada 0..=65535 (nos eixos do painel) e se ha dedo encostado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointer { pub down: bool, pub x: u16, pub y: u16 }

pub struct Tracker {
    lay: Layout,
    app: (u16, u16),
    xmax: i32,
    ymax: i32,
    primary: Option<i64>,
    remaining: i64,
    frame: Vec<Contact>,
    last: Option<Pointer>,
    pub reports: u32,
}

impl Tracker {
    pub fn new(lay: Layout) -> Option<Tracker> {
        let app = lay.touch_app()?;
        let (xmax, ymax) = lay.xy_range()?;
        Some(Tracker { lay, app, xmax, ymax, primary: None, remaining: 0, frame: Vec::new(), last: None, reports: 0 })
    }
    pub fn layout(&self) -> &Layout { &self.lay }
    /// Esquece o dedo atual (o chamador soltou por tempo esgotado): o proximo relatorio recomeca do zero.
    pub fn reset(&mut self) { self.primary = None; self.remaining = 0; self.frame.clear(); self.last = None; }
    pub fn range(&self) -> (i32, i32) { (self.xmax, self.ymax) }

    /// Contatos (agrupados pela repeticao do uso) e contagem de contatos de UM relatorio. `data` comeca no id (se o descritor usa ids).
    fn contacts(&self, data: &[u8]) -> Option<(Vec<Contact>, Option<i64>)> {
        let (id, body) = if self.lay.uses_ids { (*data.first()?, &data[1..]) } else { (0, data) };
        if !self.lay.fields.iter().any(|f| f.report_id == id && f.app == self.app) { return None; } // outro relatorio (caneta, etc.)
        let mut groups: Vec<Vec<&Field>> = Vec::new();
        let mut count = None;
        let mut seen: Vec<(u16, u16)> = Vec::new();
        for f in self.lay.fields.iter().filter(|f| f.report_id == id && f.app == self.app) {
            if f.page == PAGE_DIGITIZER && f.usage == U_CONTACT_COUNT { count = extract(body, f.bit_off, f.size, false); continue; }
            if f.page != PAGE_GENERIC && f.page != PAGE_DIGITIZER { continue; }
            let key = (f.page, f.usage);
            if groups.is_empty() || seen.contains(&key) { groups.push(Vec::new()); seen.clear(); }
            seen.push(key);
            groups.last_mut().unwrap().push(f);
        }
        let mut out = Vec::new();
        for g in groups {
            let get = |page: u16, usage: u16| g.iter().find(|f| f.page == page && f.usage == usage).and_then(|f| extract(body, f.bit_off, f.size, f.lmin < 0));
            let (Some(x), Some(y)) = (get(PAGE_GENERIC, U_X), get(PAGE_GENERIC, U_Y)) else { continue };
            let tip = match (get(PAGE_DIGITIZER, U_TIP), get(PAGE_DIGITIZER, U_INRANGE)) { (Some(t), _) => t != 0, (None, Some(r)) => r != 0, _ => true };
            out.push(Contact { id: get(PAGE_DIGITIZER, U_CONTACT_ID).unwrap_or(0), tip, x, y });
        }
        Some((out, count))
    }

    /// Alimenta com um relatorio de entrada. Devolve um ponteiro NOVO (so quando o quadro termina e algo mudou).
    pub fn feed(&mut self, data: &[u8]) -> Option<Pointer> {
        let (cs, count) = self.contacts(data)?;
        self.reports += 1;
        let real = match count {
            Some(c) if c > 0 => { self.remaining = c; self.frame.clear(); cs.len().min(c as usize) }
            Some(_) if self.remaining == 0 => { self.frame.clear(); 0 }
            Some(_) => cs.len().min(self.remaining as usize),
            None => { self.frame.clear(); cs.len() }
        };
        if count.is_some() { self.remaining = (self.remaining - real as i64).max(0); }
        for c in cs.into_iter().take(real) { self.frame.push(c); }
        if count.is_some() && self.remaining > 0 { return None; } // faltam pacotes do mesmo quadro
        let tips: Vec<Contact> = self.frame.iter().copied().filter(|c| c.tip).collect();
        let pick = self.primary.and_then(|p| tips.iter().find(|c| c.id == p)).or(tips.first()).copied();
        let ev = match pick {
            Some(c) => {
                self.primary = Some(c.id);
                let sx = (c.x.clamp(0, self.xmax as i64) * 65535 / self.xmax as i64) as u16;
                let sy = (c.y.clamp(0, self.ymax as i64) * 65535 / self.ymax as i64) as u16;
                Pointer { down: true, x: sx, y: sy }
            }
            None => {
                // O relatorio de "soltou" costuma trazer a ULTIMA posicao do dedo (tip = 0): usa-a, para o toque terminar onde o dedo
                // realmente saiu e nao na ultima amostra (que, com quadros lentos, pode estar bem atras).
                let lifted = self.primary.and_then(|p| self.frame.iter().find(|c| c.id == p)).copied();
                self.primary = None;
                let (x, y) = match lifted {
                    Some(c) => ((c.x.clamp(0, self.xmax as i64) * 65535 / self.xmax as i64) as u16, (c.y.clamp(0, self.ymax as i64) * 65535 / self.ymax as i64) as u16),
                    None => self.last.map_or((0, 0), |l| (l.x, l.y)),
                };
                Pointer { down: false, x, y }
            }
        };
        if self.last == Some(ev) { return None; }
        if self.last.is_none() && !ev.down { self.last = Some(ev); return None; }
        self.last = Some(ev);
        Some(ev)
    }
}
