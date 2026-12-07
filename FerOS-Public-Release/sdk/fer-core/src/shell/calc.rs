//! C20: app **Calculadora**. Visual escuro com teclas arredondadas e operadores em roxo, como o modelo pedido: memória
//! (MC, MR, M+, M−), C, porcentagem, raiz, quadrado, inverso, as quatro operações, vírgula e igual. Números no formato
//! brasileiro (1.599,5). A conta é feita na hora (como numa calculadora de mesa): `1.250 + 349 =` mostra "1.250 + 349"
//! em cima, pequeno, e "1.599" grande.
use super::*;

const PURPLE: Color = rgb(0x7b, 0x5c, 0xff);
const PURPLE_DIM: Color = rgb(0x34, 0x2c, 0x5c);
const PURPLE_TXT: Color = rgb(0xb4, 0xa4, 0xff);
const KEY_BG: Color = rgb(0x2b, 0x2d, 0x33);
const KEY_FN: Color = rgb(0x23, 0x25, 0x2b);
const RED: Color = rgb(0xff, 0x55, 0x55);
/// Até quantos dígitos se digita.
const MAX_DIGITS: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op { Add, Sub, Mul, Div }
impl Op {
    fn sym(self) -> &'static str { match self { Op::Add => "+", Op::Sub => "−", Op::Mul => "×", Op::Div => "÷" } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CKey { Digit(u8), Comma, Op(Op), Equals, Clear, Back, Percent, Sqrt, Square, Inverse, MC, MR, MPlus, MMinus }

/// As teclas na ordem da tela: `(tecla, rótulo, coluna, linha, colunas ocupadas)`. A grade tem 5 colunas; as linhas de
/// números usam as 4 primeiras para três teclas largas e a 5ª para o operador.
pub const KEYS: [(CKey, &str); 25] = [
    (CKey::MC, "MC"), (CKey::MR, "MR"), (CKey::MPlus, "M+"), (CKey::MMinus, "M−"), (CKey::Clear, "C"),
    (CKey::Percent, "%"), (CKey::Sqrt, "√"), (CKey::Square, "x²"), (CKey::Inverse, "1/x"), (CKey::Op(Op::Div), "÷"),
    (CKey::Digit(7), "7"), (CKey::Digit(8), "8"), (CKey::Digit(9), "9"), (CKey::Op(Op::Mul), "×"),
    (CKey::Digit(4), "4"), (CKey::Digit(5), "5"), (CKey::Digit(6), "6"), (CKey::Op(Op::Sub), "−"),
    (CKey::Digit(1), "1"), (CKey::Digit(2), "2"), (CKey::Digit(3), "3"), (CKey::Op(Op::Add), "+"),
    (CKey::Digit(0), "0"), (CKey::Comma, ","), (CKey::Equals, "="),
];

#[derive(Default)]
pub struct CalcState {
    /// O que está sendo digitado (dígitos e, talvez, uma vírgula; sem separador de milhar). Vazio = mostra `value`.
    entry: String,
    /// Valor mostrado quando não há digitação (resultado da última conta).
    value: f64,
    acc: Option<f64>,
    op: Option<Op>,
    /// Linha pequena de cima ("1.250 + 349").
    pub expr: String,
    pub memory: f64,
    /// Mensagem de erro no lugar do número ("Não dá para dividir por zero").
    pub error: Option<&'static str>,
    /// Acabou de calcular (o próximo dígito começa um número novo).
    fresh: bool,
    /// Tecla apertada (destaque) até soltar.
    pub pressed: Option<usize>,
}

/// Número no formato brasileiro, com até 10 casas decimais (sem zeros sobrando) ou em notação científica se for
/// grande/pequeno demais para a tela.
pub fn fmt(x: f64) -> String {
    if x.is_nan() || x.is_infinite() { return "Erro".into(); }
    if x == 0.0 { return "0".into(); }
    let ax = libm::fabs(x);
    if !(1e-9..1e15).contains(&ax) {
        let e = libm::floor(libm::log10(ax)) as i32;
        let m = x / libm::pow(10.0, e as f64);
        let ms = fmt(libm::round(m * 1e8) / 1e8);
        return format!("{}e{}", ms, e);
    }
    let neg = x < 0.0;
    // arredonda para 10 casas e separa inteiro/fração sem passar por float de novo
    let scaled = libm::round(ax * 1e10);
    let int = libm::floor(scaled / 1e10);
    let frac = scaled - int * 1e10;
    let mut fs = format!("{:010}", frac as u64);
    while fs.ends_with('0') { fs.pop(); }
    let mut s = group(&format!("{}", int as u64));
    if !fs.is_empty() { s.push(','); s.push_str(&fs); }
    if neg { s.insert(0, '-'); }
    s
}

/// "1250000" → "1.250.000".
fn group(digits: &str) -> String {
    let b = digits.as_bytes();
    let mut out = String::new();
    for (i, c) in b.iter().enumerate() {
        if i > 0 && (b.len() - i) % 3 == 0 { out.push('.'); }
        out.push(*c as char);
    }
    out
}

impl CalcState {
    /// O número grande da tela.
    pub fn display(&self) -> String {
        if let Some(e) = self.error { return e.into(); }
        if self.entry.is_empty() { return fmt(self.value); }
        let neg = self.entry.starts_with('-');
        let e = self.entry.trim_start_matches('-');
        let (int, frac) = match e.find(',') { Some(i) => (&e[..i], Some(&e[i + 1..])), None => (e, None) };
        let mut s = group(if int.is_empty() { "0" } else { int });
        if let Some(f) = frac { s.push(','); s.push_str(f); }
        if neg { s.insert(0, '-'); }
        s
    }
    /// O valor atual (o que está digitado ou o último resultado).
    pub fn current(&self) -> f64 {
        if self.entry.is_empty() { return self.value; }
        let s: String = self.entry.chars().map(|c| if c == ',' { '.' } else { c }).collect();
        s.parse::<f64>().unwrap_or(0.0)
    }
    fn set_value(&mut self, v: f64) {
        self.entry.clear();
        if v.is_nan() || v.is_infinite() { self.error = Some("Erro"); self.value = 0.0; } else { self.value = v; }
    }
    fn compute(a: f64, op: Op, b: f64) -> Result<f64, &'static str> {
        match op {
            Op::Add => Ok(a + b),
            Op::Sub => Ok(a - b),
            Op::Mul => Ok(a * b),
            Op::Div => if b == 0.0 { Err("Não dá para dividir por zero") } else { Ok(a / b) },
        }
    }

    pub fn press(&mut self, k: CKey) {
        if self.error.is_some() && k != CKey::Clear && !matches!(k, CKey::Digit(_)) { return; }
        if self.error.is_some() { self.clear(); }
        match k {
            CKey::Digit(d) => {
                if self.fresh { self.entry.clear(); self.expr.clear(); self.fresh = false; }
                let digits = self.entry.chars().filter(|c| c.is_ascii_digit()).count();
                if digits >= MAX_DIGITS { return; }
                if self.entry == "0" { self.entry.clear(); }
                if self.entry == "-0" { self.entry = "-".into(); }
                self.entry.push((b'0' + d) as char);
            }
            CKey::Comma => {
                if self.fresh { self.entry.clear(); self.expr.clear(); self.fresh = false; }
                if !self.entry.contains(',') { if self.entry.is_empty() || self.entry == "-" { self.entry.push('0'); } self.entry.push(','); }
            }
            CKey::Back => { if !self.fresh { self.entry.pop(); if self.entry == "-" { self.entry.clear(); } } }
            CKey::Clear => self.clear(),
            CKey::Op(op) => {
                let v = self.current();
                match (self.acc, self.op, self.entry.is_empty()) {
                    // trocar de operador antes de digitar o segundo número
                    (Some(a), Some(_), true) if !self.fresh => { self.op = Some(op); self.expr = format!("{} {}", fmt(a), op.sym()); return; }
                    (Some(a), Some(o), _) => match Self::compute(a, o, v) {
                        Ok(r) => { self.acc = Some(r); self.set_value(r); }
                        Err(e) => { self.error = Some(e); return; }
                    },
                    _ => { self.acc = Some(v); self.set_value(v); }
                }
                self.op = Some(op);
                self.fresh = false;
                self.expr = format!("{} {}", fmt(self.acc.unwrap_or(v)), op.sym());
            }
            CKey::Equals => {
                let (Some(a), Some(o)) = (self.acc, self.op) else { self.fresh = true; return };
                let b = self.current();
                match Self::compute(a, o, b) {
                    Ok(r) => {
                        self.expr = format!("{} {} {}", fmt(a), o.sym(), fmt(b));
                        self.set_value(r);
                    }
                    Err(e) => { self.error = Some(e); }
                }
                self.acc = None;
                self.op = None;
                self.fresh = true;
            }
            CKey::Percent => {
                let v = self.current();
                // 200 + 10 % = 220 (10% de 200); sozinho, divide por 100
                let r = match (self.acc, self.op) { (Some(a), Some(Op::Add | Op::Sub)) => a * v / 100.0, _ => v / 100.0 };
                self.set_value(r);
                self.entry = fmt(r).replace('.', "");
            }
            CKey::Sqrt => {
                let v = self.current();
                if v < 0.0 { self.error = Some("Raiz de número negativo"); return; }
                self.expr = format!("raiz({})", fmt(v)); // a fonte não tem o "√"
                self.set_value(libm::sqrt(v));
                self.fresh = true;
            }
            CKey::Square => { let v = self.current(); self.expr = format!("({})²", fmt(v)); self.set_value(v * v); self.fresh = true; }
            CKey::Inverse => {
                let v = self.current();
                if v == 0.0 { self.error = Some("Não dá para dividir por zero"); return; }
                self.expr = format!("1/({})", fmt(v));
                self.set_value(1.0 / v);
                self.fresh = true;
            }
            CKey::MC => self.memory = 0.0,
            CKey::MR => { let m = self.memory; self.set_value(m); self.fresh = true; }
            CKey::MPlus => { self.memory += self.current(); self.fresh = true; }
            CKey::MMinus => { self.memory -= self.current(); self.fresh = true; }
        }
    }
    fn clear(&mut self) {
        let mem = self.memory;
        *self = CalcState { memory: mem, ..Default::default() };
    }
}

/// Geometria: painel centralizado, visor e as 25 teclas.
pub struct CalcLay { pub panel: Rect, pub screen: Rect, pub keys: [Rect; 25] }
pub fn lay(body: Rect, u: f32) -> CalcLay {
    let w = (body.w - 32.0 * u).min(460.0 * u);
    let h = (body.h - 32.0 * u).min(640.0 * u);
    let panel = Rect::new(body.cx() - w / 2.0, body.y + (body.h - h) / 2.0, w, h);
    let pad = 14.0 * u;
    let screen = Rect::new(panel.x + pad, panel.y + pad, panel.w - 2.0 * pad, (panel.h * 0.22).max(96.0 * u));
    let gap = 9.0 * u;
    let top = screen.y + screen.h + 14.0 * u;
    let rows = 6.0;
    let kh = ((panel.y + panel.h - pad - top) - gap * (rows - 1.0)) / rows;
    let gx = panel.x + pad;
    let gw = panel.w - 2.0 * pad;
    let cw = (gw - 4.0 * gap) / 5.0; // coluna da grade de 5
    let col = |c: f32| gx + c * (cw + gap);
    let row = |r: f32| top + r * (kh + gap);
    let mut keys = [Rect::new(0.0, 0.0, 0.0, 0.0); 25];
    for i in 0..10 { keys[i] = Rect::new(col((i % 5) as f32), row((i / 5) as f32), cw, kh); }
    // linhas de números: 3 teclas nas 4 primeiras colunas + operador na 5ª
    let left = 4.0 * cw + 3.0 * gap;
    let dw = (left - 2.0 * gap) / 3.0;
    for r in 0..3 {
        for c in 0..3 { keys[10 + r * 4 + c] = Rect::new(gx + c as f32 * (dw + gap), row(2.0 + r as f32), dw, kh); }
        keys[10 + r * 4 + 3] = Rect::new(col(4.0), row(2.0 + r as f32), cw, kh);
    }
    // última linha: 0 (2 colunas), vírgula, igual (2 colunas)
    keys[22] = Rect::new(col(0.0), row(5.0), 2.0 * cw + gap, kh);
    keys[23] = Rect::new(col(2.0), row(5.0), cw, kh);
    keys[24] = Rect::new(col(3.0), row(5.0), 2.0 * cw + gap, kh);
    CalcLay { panel, screen, keys }
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &CalcState) {
    let l = lay(body, u);
    cv.rrect(body, 0.0, Paint::Solid(rgb(0x10, 0x11, 0x14)), 1.0);
    cv.shadow(l.panel, 22.0 * u, 26.0 * u, 8.0 * u, argb(160, 0, 0, 0));
    cv.rrect(l.panel, 22.0 * u, Paint::VGrad(rgb(0x1e, 0x20, 0x26), rgb(0x16, 0x17, 0x1c)), 1.0);
    cv.rrect_stroke(l.panel, 22.0 * u, 1.0 * u, argb(40, 255, 255, 255));
    // visor
    let sc = l.screen;
    cv.rrect(sc, 14.0 * u, Paint::VGrad(rgb(0x26, 0x28, 0x2f), rgb(0x1c, 0x1d, 0x23)), 1.0);
    cv.rrect_stroke(sc, 14.0 * u, 1.0 * u, argb(30, 255, 255, 255));
    if st.memory != 0.0 { cv.text(fonts, Weight::Semi, 13.0 * u, "M", sc.x + 14.0 * u, sc.y + 12.0 * u, Align::Left, PURPLE_TXT); }
    let ex = fonts.fit(Weight::Regular, 16.0 * u, &st.expr, sc.w - 50.0 * u);
    cv.text(fonts, Weight::Regular, 16.0 * u, &ex, sc.x + sc.w - 16.0 * u, sc.y + 12.0 * u, Align::Right, rgb(0x9a, 0x9c, 0xa8));
    let d = st.display();
    let mut px = if st.error.is_some() { 26.0 * u } else { (sc.h * 0.46).min(54.0 * u) };
    while px > 18.0 * u && fonts.width(Weight::Semi, px, &d) > sc.w - 32.0 * u { px -= 2.0 * u; }
    let d = fonts.fit(Weight::Semi, px, &d, sc.w - 32.0 * u);
    cv.text(fonts, Weight::Semi, px, &d, sc.x + sc.w - 16.0 * u, sc.y + sc.h - px * 1.25 - 8.0 * u, Align::Right, if st.error.is_some() { RED } else { WHITE });
    // teclas
    for (i, (k, lab)) in KEYS.iter().enumerate() {
        let r = l.keys[i];
        let (bg, fg, weight) = match k {
            CKey::Equals => (PURPLE, WHITE, Weight::Semi),
            CKey::Op(_) => (PURPLE_DIM, PURPLE_TXT, Weight::Semi),
            CKey::Clear => (KEY_FN, RED, Weight::Semi),
            CKey::MC | CKey::MR | CKey::MPlus | CKey::MMinus => (KEY_FN, rgb(0xc8, 0xca, 0xd4), Weight::Regular),
            CKey::Percent | CKey::Sqrt | CKey::Square | CKey::Inverse => (KEY_FN, WHITE, Weight::Regular),
            _ => (KEY_BG, WHITE, Weight::Regular),
        };
        let down = st.pressed == Some(i);
        cv.shadow(r, 10.0 * u, 6.0 * u, 2.0 * u, argb(90, 0, 0, 0));
        cv.rrect(r, 10.0 * u, Paint::VGrad(lerp_color(bg, WHITE, if down { 0.18 } else { 0.06 }), bg), 1.0);
        cv.rrect_stroke(r, 10.0 * u, 1.0 * u, argb(if down { 70 } else { 28 }, 255, 255, 255));
        let fs = if matches!(k, CKey::MC | CKey::MR | CKey::MPlus | CKey::MMinus) { (r.h * 0.30).min(15.0 * u) } else if matches!(k, CKey::Op(_) | CKey::Equals) { (r.h * 0.46).min(28.0 * u) } else { (r.h * 0.38).min(22.0 * u) };
        if *k == CKey::Sqrt {
            // a fonte não tem "√": desenhado com traços (gancho + traço longo + barra em cima)
            let (cx, cy, a) = (r.cx(), r.cy(), fs * 0.5);
            cv.polyline(&[(cx - a * 1.1, cy + a * 0.05), (cx - a * 0.75, cy - a * 0.15), (cx - a * 0.3, cy + a * 0.85), (cx + a * 0.15, cy - a * 0.9), (cx + a * 1.1, cy - a * 0.9)], 1.8 * u, fg);
        } else {
            cv.text(fonts, weight, fs, lab, r.cx(), r.cy() - fs * 0.62, Align::Center, fg);
        }
    }
}

impl Shell {
    pub(super) fn calc_active(&self) -> bool { self.foreground() == Some(AppId::Calc) }
    fn calc_hit(&self, x: f32, y: f32) -> Option<usize> {
        let l = lay(win::body_rect(self.w as f32, self.h as f32, self.u), self.u);
        l.keys.iter().position(|r| r.contains(x, y))
    }
    pub(super) fn calc_press(&mut self, x: f32, y: f32) { self.calc.pressed = self.calc_hit(x, y); self.dirty = true; }
    pub(super) fn calc_release(&mut self) { if self.calc.pressed.take().is_some() { self.dirty = true; } }
    pub(super) fn calc_tap(&mut self, x: f32, y: f32) {
        if let Some(i) = self.calc_hit(x, y) { self.calc.press(KEYS[i].0); self.sound(Sound::Click); }
        self.calc.pressed = None;
        self.dirty = true;
    }
    /// Teclado: dígitos, `,`/`.`, `+ - * x /`, `%`, Enter ou `=`, Backspace; `c` limpa. Esc continua minimizando.
    pub(super) fn calc_key(&mut self, k: Key) -> bool {
        let ck = match k {
            Key::Char(c @ '0'..='9') => CKey::Digit(c as u8 - b'0'),
            Key::Char(',' | '.') => CKey::Comma,
            Key::Char('+') => CKey::Op(Op::Add),
            Key::Char('-') => CKey::Op(Op::Sub),
            Key::Char('*' | 'x' | 'X') => CKey::Op(Op::Mul),
            Key::Char('/') => CKey::Op(Op::Div),
            Key::Char('%') => CKey::Percent,
            Key::Char('=') | Key::Enter => CKey::Equals,
            Key::Backspace => CKey::Back,
            Key::Char('c' | 'C') => CKey::Clear,
            _ => return false,
        };
        self.calc.press(ck);
        self.dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(keys: &[CKey]) -> CalcState { let mut c = CalcState::default(); for k in keys { c.press(*k); } c }
    fn num(c: &mut CalcState, s: &str) { for ch in s.chars() { c.press(if ch == ',' { CKey::Comma } else { CKey::Digit(ch as u8 - b'0') }); } }

    #[test]
    fn the_example_from_the_picture_1250_plus_349() {
        let mut c = CalcState::default();
        num(&mut c, "1250");
        assert_eq!(c.display(), "1.250");
        c.press(CKey::Op(Op::Add));
        assert_eq!(c.expr, "1.250 +");
        num(&mut c, "349");
        c.press(CKey::Equals);
        assert_eq!((c.expr.as_str(), c.display().as_str()), ("1.250 + 349", "1.599"));
    }

    #[test]
    fn brazilian_number_format() {
        assert_eq!(fmt(1599.0), "1.599");
        assert_eq!(fmt(-1234567.5), "-1.234.567,5");
        assert_eq!(fmt(0.1 + 0.2), "0,3", "sem o 0,30000000000000004");
        assert_eq!(fmt(1.0 / 3.0), "0,3333333333");
        assert_eq!(fmt(2.5e20), "2,5e20");
        assert_eq!(fmt(0.0), "0");
        let mut c = CalcState::default();
        num(&mut c, "1234,50");
        assert_eq!(c.display(), "1.234,50", "o que se digita aparece como digitado");
    }

    #[test]
    fn chained_operations_and_changing_the_operator() {
        let mut c = CalcState::default();
        num(&mut c, "2"); c.press(CKey::Op(Op::Add)); num(&mut c, "3"); c.press(CKey::Op(Op::Mul));
        assert_eq!(c.display(), "5", "conta na hora: 2 + 3 já mostra 5");
        num(&mut c, "4"); c.press(CKey::Equals);
        assert_eq!(c.display(), "20");
        let mut c = CalcState::default();
        num(&mut c, "9"); c.press(CKey::Op(Op::Add)); c.press(CKey::Op(Op::Sub)); num(&mut c, "4"); c.press(CKey::Equals);
        assert_eq!((c.display().as_str(), c.expr.as_str()), ("5", "9 − 4"));
        // depois do igual, um dígito começa uma conta nova; um operador continua do resultado
        c.press(CKey::Digit(7));
        assert_eq!((c.display().as_str(), c.expr.as_str()), ("7", ""));
        let mut c = run(&[CKey::Digit(6), CKey::Op(Op::Div), CKey::Digit(4), CKey::Equals, CKey::Op(Op::Mul), CKey::Digit(2), CKey::Equals]);
        assert_eq!(c.display(), "3");
        c.press(CKey::Clear);
        assert_eq!(c.display(), "0");
    }

    #[test]
    fn functions_memory_and_errors() {
        assert_eq!(run(&[CKey::Digit(8), CKey::Digit(1), CKey::Sqrt]).display(), "9");
        assert_eq!(run(&[CKey::Digit(1), CKey::Digit(2), CKey::Square]).display(), "144");
        assert_eq!(run(&[CKey::Digit(4), CKey::Inverse]).display(), "0,25");
        assert_eq!(run(&[CKey::Digit(2), CKey::Digit(0), CKey::Digit(0), CKey::Op(Op::Add), CKey::Digit(1), CKey::Digit(0), CKey::Percent, CKey::Equals]).display(), "220");
        let mut c = run(&[CKey::Digit(5), CKey::Op(Op::Div), CKey::Digit(0), CKey::Equals]);
        assert_eq!(c.display(), "Não dá para dividir por zero");
        c.press(CKey::Op(Op::Add));
        assert!(c.error.is_some(), "com erro só C ou um dígito");
        c.press(CKey::Digit(3));
        assert_eq!(c.display(), "3");
        let mut c = run(&[CKey::Digit(5), CKey::MPlus, CKey::Digit(3), CKey::MPlus, CKey::Clear]);
        assert_eq!(c.memory, 8.0, "C não apaga a memória");
        c.press(CKey::MR);
        assert_eq!(c.display(), "8");
        c.press(CKey::Digit(2)); c.press(CKey::MMinus); c.press(CKey::MR);
        assert_eq!(c.display(), "6");
        c.press(CKey::MC);
        assert_eq!(c.memory, 0.0);
        let mut c = run(&[CKey::Digit(1), CKey::Digit(2), CKey::Digit(3), CKey::Back]);
        assert_eq!(c.display(), "12");
        for _ in 0..30 { c.press(CKey::Digit(9)); }
        assert_eq!(c.entry.len(), MAX_DIGITS);
        assert_eq!(run(&[CKey::Comma, CKey::Digit(5)]).display(), "0,5");
        assert_eq!(run(&[CKey::Digit(9), CKey::Op(Op::Sub), CKey::Digit(9), CKey::Equals, CKey::Digit(0), CKey::Digit(0)]).display(), "0");
    }

    #[test]
    fn keys_are_laid_out_like_the_picture_and_taps_type() {
        let body = Rect::new(0.0, 60.0, 900.0, 1100.0);
        let l = lay(body, 1.0);
        // 5 colunas em cima; 0 e = ocupam duas colunas; os operadores na mesma coluna do C
        let (c, div, mul, plus, zero, comma, eq) = (l.keys[4], l.keys[9], l.keys[13], l.keys[21], l.keys[22], l.keys[23], l.keys[24]);
        assert!((div.x - c.x).abs() < 0.5 && (mul.x - c.x).abs() < 0.5 && (plus.x - c.x).abs() < 0.5);
        assert!(zero.w > comma.w * 1.9 && eq.w > comma.w * 1.9 && (eq.x + eq.w - (c.x + c.w)).abs() < 0.5);
        assert!(l.keys.iter().all(|k| l.panel.contains(k.cx(), k.cy())));
        for i in 0..25 { for j in 0..i { let (a, b) = (l.keys[i], l.keys[j]); assert!(!(a.x < b.x + b.w - 0.5 && b.x < a.x + a.w - 0.5 && a.y < b.y + b.h - 0.5 && b.y < a.y + a.h - 0.5), "teclas {i} e {j} se sobrepõem"); } }
    }
}

#[cfg(test)]
mod shot {
    use super::*;
    use crate::icons::{draw_icon, IconCtx};
    fn save(cv: &Canvas, path: &str) {
        let mut out = std::format!("P6\n{} {}\n255\n", cv.w, cv.h).into_bytes();
        for p in &cv.px { out.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
        std::fs::write(path, out).unwrap();
    }
    /// Captura para conferir o visual (não roda no `cargo test`): `cargo test -p fer-core calc_screenshot -- --ignored`.
    #[test]
    #[ignore]
    fn calc_screenshot() {
        let mut s = Shell::new(800, 1280);
        s.set_unix_time(1_793_795_415);
        s.key(Key::Enter);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        s.open_app(AppId::Calc);
        for _ in 0..400 { s.update(1.0 / 60.0); }
        for k in ['1', '2', '5', '0', '+', '3', '4', '9', '='] { s.key(Key::Char(k)); }
        s.calc.memory = 0.0;
        let cv = s.render();
        save(cv, "/tmp/calc.ppm");
        let mut c = Canvas::new(300, 300);
        c.fill(rgb(0, 0, 0));
        let mut f = Fonts::new();
        let ic = IconCtx { hour: 10.0, min: 0.0, sec: 0.0, day: 3, wday: "qui" };
        draw_icon(&mut c, &mut f, AppId::Calc, Rect::new(40.0, 40.0, 220.0, 220.0), 1.0, 0.0, &ic);
        save(&c, "/tmp/calc-icon.ppm");
    }
}
