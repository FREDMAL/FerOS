//! **Orientação da tela** a partir da gravidade.
//!
//! Convenção dos sensores HID (a do Windows, que o firmware do ISH segue): X para a direita da tela, Y para cima, Z
//! saindo da tela, e o valor é a gravidade projetada em cada eixo. Em pé na orientação nativa (paisagem, borda de
//! baixo para baixo) a leitura é (0, -1, 0); deitado com a tela para cima, (0, 0, -1).
//!
//! O ângulo `atan2(x, -y)` é 0° em pé, +90° com a borda direita para baixo (tablet girado no sentido horário), -90°
//! com a esquerda para baixo e 180° de cabeça para baixo. A rotação do FerOS (`present::rotate_point`: 1 = conteúdo
//! girado 90° no sentido horário) que deixa o conteúdo em pé é a oposta: tablet girado +90° pede o conteúdo girado
//! -90° (rotação 3).
//!
//! Para não ficar trocando à toa: (1) tablet quase deitado (inclinação da tela menor que ~27°) não muda nada; (2) a
//! nova orientação só vale longe da divisa (até 30° do centro dela, histerese de 15° de cada lado); (3) ela precisa
//! se manter por 400 ms.
//!
//! Os eixos podem vir trocados ou invertidos num aparelho (o painel montado de outro jeito): [`AxisMap`] corrige, e o
//! valor bruto vai para o diagnóstico.

/// Correção dos eixos: cada eixo lógico (x, y) vem de qual eixo bruto (0 = x, 1 = y) e com qual sinal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisMap { pub x: (u8, i8), pub y: (u8, i8) }
impl Default for AxisMap { fn default() -> Self { AxisMap { x: (0, 1), y: (1, 1) } } }

impl AxisMap {
    /// Lê `"x,y"`, `"-y,x"`, `"y,-x"`... (eixo lógico x, eixo lógico y). `None` se não entendeu.
    pub fn parse(s: &str) -> Option<AxisMap> {
        let mut it = s.split(',').map(|p| p.trim());
        let one = |p: &str| -> Option<(u8, i8)> {
            let (sign, a) = match p.strip_prefix('-') { Some(r) => (-1, r), None => (1, p.strip_prefix('+').unwrap_or(p)) };
            match a { "x" | "X" => Some((0, sign)), "y" | "Y" => Some((1, sign)), _ => None }
        };
        let m = AxisMap { x: one(it.next()?)?, y: one(it.next()?)? };
        if it.next().is_some() || m.x.0 == m.y.0 { return None; }
        Some(m)
    }
    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let pick = |(i, s): (u8, i8)| if i == 0 { x * s as f32 } else { y * s as f32 };
        (pick(self.x), pick(self.y))
    }
    pub fn text(&self) -> alloc::string::String {
        let one = |(i, s): (u8, i8)| alloc::format!("{}{}", if s < 0 { "-" } else { "" }, if i == 0 { "x" } else { "y" });
        alloc::format!("{},{}", one(self.x), one(self.y))
    }
}

/// Inclinação mínima da tela (sin): abaixo disso o tablet está deitado e a orientação não muda.
pub const MIN_TILT: f32 = 0.45;
/// Quão perto do centro de uma orientação (graus) o ângulo precisa estar para valer.
pub const ZONE_DEG: f32 = 30.0;
pub const HOLD_MS: u64 = 400;

/// Rotação do FerOS que deixa o conteúdo em pé para o ângulo da gravidade (graus).
pub fn rotation_for(angle_deg: f32) -> u8 {
    let q = libm::roundf(angle_deg / 90.0) as i32;
    (4 - q.rem_euclid(4)).rem_euclid(4) as u8
}
/// Centro (graus) da orientação física que pede a rotação `rot`.
pub fn center_of(rot: u8) -> f32 { match rot % 4 { 0 => 0.0, 1 => -90.0, 2 => 180.0, _ => 90.0 } }
fn ang_dist(a: f32, b: f32) -> f32 { let d = libm::fabsf(a - b) % 360.0; if d > 180.0 { 360.0 - d } else { d } }

/// Detector de orientação.
#[derive(Clone, Debug)]
pub struct Orient {
    pub map: AxisMap,
    /// Orientação confirmada (rotação do FerOS) e a candidata (com desde quando).
    pub current: Option<u8>,
    cand: Option<(u8, u64)>,
    /// Último ângulo, inclinação e o motivo do último "não muda" (diagnóstico).
    pub angle: f32,
    pub tilt: f32,
    pub flat: bool,
}

impl Orient {
    pub fn new(map: AxisMap) -> Orient { Orient { map, current: None, cand: None, angle: 0.0, tilt: 0.0, flat: false } }

    /// Uma leitura do acelerômetro. Devolve `Some(rot)` quando a orientação confirmada muda.
    pub fn feed(&mut self, x: f32, y: f32, z: f32, now: u64) -> Option<u8> {
        let g = libm::sqrtf(x * x + y * y + z * z);
        if !(g > 1e-6) || !g.is_finite() { return None; }
        let (x, y) = self.map.apply(x, y);
        self.tilt = libm::sqrtf(x * x + y * y) / g;
        self.angle = libm::atan2f(x, -y).to_degrees();
        self.flat = self.tilt < MIN_TILT;
        if self.flat { self.cand = None; return None; }
        let r = rotation_for(self.angle);
        if ang_dist(self.angle, center_of(r)) > ZONE_DEG { self.cand = None; return None; }
        if self.current == Some(r) { self.cand = None; return None; }
        match self.cand {
            Some((c, since)) if c == r => {
                if now.saturating_sub(since) >= HOLD_MS { self.current = Some(r); self.cand = None; return Some(r); }
            }
            _ => self.cand = Some((r, now)),
        }
        None
    }
}
