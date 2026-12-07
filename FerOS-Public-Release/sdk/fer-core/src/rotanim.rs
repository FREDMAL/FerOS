//! **Animação de rotação da tela** (C3.182): quando a orientação muda (sensor, painel rápido ou ajustes), a imagem
//! antiga gira até a posição nova enquanto a nova aparece por cima, girando junto — como nos celulares.
//!
//! Tudo acontece no espaço FÍSICO do painel: a imagem antiga e a nova já vêm giradas para o framebuffer (as duas com
//! `pw`×`ph` pixels, no formato do framebuffer). O conteúdo antigo está na orientação `de` e o novo em `para`
//! (convenção de `present::rotate_point`: rotação 1 = conteúdo girado 90° no sentido horário). A diferença Δ (−90,
//! 90 ou 180 graus) é o quanto o conteúdo precisa girar:
//!
//! * a antiga é desenhada girada por θ = Δ·e(t) (de 0 até Δ) e a nova por θ − Δ (de −Δ até 0): as duas apontam o
//!   "para cima" do conteúdo para o mesmo lado o tempo todo, e cada uma termina exatamente onde a outra está;
//! * cada uma é reduzida o bastante para caber girada na tela (90° numa tela 3:2 = 2/3 do tamanho);
//! * a nova aparece por cima entre 20 % e 80 % do tempo;
//! * fundo preto, curva suave nas pontas (ease in-out cúbica), 420 ms (520 ms para 180°).
//!
//! Custo: uma passada pelo painel com amostragem incremental (ponto fixo 16.16, sem divisões por pixel). `passo` 2
//! calcula um pixel a cada 2×2 (a GUI usa quando um quadro passa de ~20 ms).
use alloc::vec::Vec;

pub const DUR_MS: u64 = 420;
pub const DUR_180_MS: u64 = 520;

/// Quanto o conteúdo gira (graus, sentido horário com y para baixo) para ir da rotação `de` para `para`.
pub fn delta_deg(de: u8, para: u8) -> f32 {
    match (para as i32 - de as i32).rem_euclid(4) { 0 => 0.0, 1 => 90.0, 2 => 180.0, _ => -90.0 }
}

fn ease(t: f32) -> f32 { let t = t.clamp(0.0, 1.0); if t < 0.5 { 4.0 * t * t * t } else { let u = -2.0 * t + 2.0; 1.0 - u * u * u / 2.0 } }
fn smoothstep(a: f32, b: f32, t: f32) -> f32 { let x = ((t - a) / (b - a)).clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) }

/// Escala para uma imagem `pw`×`ph` girada por `th` (rad) caber na tela `pw`×`ph`.
pub fn fit(th: f32, pw: f32, ph: f32) -> f32 {
    let (c, s) = (libm::fabsf(libm::cosf(th)), libm::fabsf(libm::sinf(th)));
    (pw / (pw * c + ph * s)).min(ph / (pw * s + ph * c)).min(1.0)
}

pub struct RotAnim {
    old: Vec<u32>,
    new: Vec<u32>,
    pub pw: usize,
    pub ph: usize,
    delta: f32,
    t0: u64,
    pub dur: u64,
}

/// Uma imagem posta na tela: girada por `th` (rad), na escala `s`, com peso `a` (0..=256).
#[derive(Clone, Copy)]
struct Place { th: f32, s: f32 }

impl RotAnim {
    /// `None` se não há o que animar (mesma rotação ou tamanhos errados).
    pub fn new(old: Vec<u32>, new: Vec<u32>, pw: usize, ph: usize, de: u8, para: u8, now: u64) -> Option<RotAnim> {
        let d = delta_deg(de, para);
        if d == 0.0 || pw == 0 || ph == 0 || old.len() != pw * ph || new.len() != pw * ph { return None; }
        Some(RotAnim { old, new, pw, ph, delta: d.to_radians(), t0: now, dur: if d.abs() > 135.0 { DUR_180_MS } else { DUR_MS } })
    }
    pub fn progress(&self, now: u64) -> f32 { (now.saturating_sub(self.t0) as f32 / self.dur as f32).clamp(0.0, 1.0) }
    pub fn done(&self, now: u64) -> bool { now.saturating_sub(self.t0) >= self.dur }
    /// A imagem nova (para trocar de verdade quando a animação acaba).
    pub fn take_new(self) -> Vec<u32> { self.new }

    /// Desenha o quadro do instante `now` em `dst` (linhas de `pitch` pixels).
    pub fn draw(&self, now: u64, dst: &mut [u32], pitch: usize, step: usize) {
        let p = self.progress(now);
        let e = ease(p);
        let (pw, ph) = (self.pw as f32, self.ph as f32);
        let th_old = self.delta * e;
        let th_new = th_old - self.delta;
        let a = (smoothstep(0.2, 0.8, p) * 256.0 + 0.5) as u32;
        let old = Place { th: th_old, s: fit(th_old, pw, ph) };
        let new = Place { th: th_new, s: fit(th_new, pw, ph) };
        compose(&self.old, &self.new, self.pw, self.ph, old, new, a, dst, pitch, step.clamp(1, 4));
    }
}

/// Mistura dois pixels (0..=256 do segundo), canal a canal (vale para qualquer ordem de cor de 8 bits).
#[inline]
fn mix(o: u32, n: u32, a: u32) -> u32 {
    if a == 0 { return o; }
    if a >= 256 { return n; }
    let b = 256 - a;
    let rb = ((o & 0x00FF_00FF) * b + (n & 0x00FF_00FF) * a) >> 8 & 0x00FF_00FF;
    let g = ((o & 0x0000_FF00) * b + (n & 0x0000_FF00) * a) >> 8 & 0x0000_FF00;
    rb | g
}

/// Amostragem incremental de uma imagem girada: posição (16.16) da imagem para o pixel (0, y) e o passo por x.
struct Walk { u: i64, v: i64, du: i64, dv: i64 }
fn walk(pl: Place, y: usize, pw: usize, ph: usize) -> Walk {
    let (cx, cy) = (pw as f32 * 0.5, ph as f32 * 0.5);
    let (c, s) = (libm::cosf(pl.th), libm::sinf(pl.th));
    let k = 1.0 / pl.s;
    // destino → imagem: rotação inversa (−θ) e escala 1/s em torno do centro; amostra no centro do pixel
    let (dx, dy) = (0.5 - cx, y as f32 + 0.5 - cy);
    let u = cx + (dx * c + dy * s) * k;
    let v = cy + (-dx * s + dy * c) * k;
    let f = 65536.0f64;
    Walk { u: (u as f64 * f) as i64, v: (v as f64 * f) as i64, du: ((c * k) as f64 * f) as i64, dv: ((-s * k) as f64 * f) as i64 }
}
#[inline]
fn sample(img: &[u32], pw: usize, ph: usize, u: i64, v: i64) -> u32 {
    if u < 0 || v < 0 { return 0; }
    let (x, y) = ((u >> 16) as usize, (v >> 16) as usize);
    if x >= pw || y >= ph { 0 } else { img[y * pw + x] }
}

#[allow(clippy::too_many_arguments)]
fn compose(old: &[u32], new: &[u32], pw: usize, ph: usize, po: Place, pn: Place, a: u32, dst: &mut [u32], pitch: usize, step: usize) {
    if pitch < pw { return; }
    let rows = ph.min(dst.len() / pitch);
    let st = step as i64;
    let mut y = 0;
    while y < rows {
        let (mut wo, mut wn) = (walk(po, y, pw, ph), walk(pn, y, pw, ph));
        let r0 = y * pitch;
        {
            let row = &mut dst[r0..r0 + pw];
            let mut x = 0;
            // três laços (só a antiga, só a nova, as duas): sem testar o peso a cada pixel
            match a {
                0 => while x < pw { let px = sample(old, pw, ph, wo.u, wo.v); row[x] = px; for k in x + 1..(x + step).min(pw) { row[k] = px; } wo.u += wo.du * st; wo.v += wo.dv * st; x += step; },
                256.. => while x < pw { let px = sample(new, pw, ph, wn.u, wn.v); row[x] = px; for k in x + 1..(x + step).min(pw) { row[k] = px; } wn.u += wn.du * st; wn.v += wn.dv * st; x += step; },
                _ => while x < pw {
                    let px = mix(sample(old, pw, ph, wo.u, wo.v), sample(new, pw, ph, wn.u, wn.v), a);
                    row[x] = px;
                    for k in x + 1..(x + step).min(pw) { row[k] = px; }
                    wo.u += wo.du * st; wo.v += wo.dv * st;
                    wn.u += wn.du * st; wn.v += wn.dv * st;
                    x += step;
                },
            }
        }
        for yy in y + 1..(y + step).min(rows) { dst.copy_within(r0..r0 + pw, yy * pitch); }
        y += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(pw: usize, ph: usize, base: u32) -> Vec<u32> { (0..pw * ph).map(|i| base + i as u32 % 200).collect() }

    #[test]
    fn deltas_follow_the_rotate_point_convention() {
        assert_eq!((delta_deg(0, 1), delta_deg(0, 3), delta_deg(1, 3), delta_deg(3, 0), delta_deg(2, 2)), (90.0, -90.0, 180.0, 90.0, 0.0));
        assert!(RotAnim::new(alloc::vec![0; 6], alloc::vec![0; 6], 3, 2, 1, 1, 0).is_none(), "mesma rotação: nada a animar");
        assert!(RotAnim::new(alloc::vec![0; 5], alloc::vec![0; 6], 3, 2, 0, 1, 0).is_none());
        assert!((fit(core::f32::consts::FRAC_PI_2, 300.0, 200.0) - 2.0 / 3.0).abs() < 1e-4, "90° numa tela 3:2");
        assert!((fit(core::f32::consts::PI, 300.0, 200.0) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn starts_exactly_on_the_old_frame_and_ends_exactly_on_the_new_one() {
        let (pw, ph) = (60, 40);
        let (o, n) = (img(pw, ph, 0x10_0000), img(pw, ph, 0x20_0000));
        for (de, para) in [(0u8, 1u8), (0, 3), (1, 3), (2, 0)] {
            let a = RotAnim::new(o.clone(), n.clone(), pw, ph, de, para, 1000).unwrap();
            let mut d = alloc::vec![7u32; (pw + 4) * ph];
            a.draw(1000, &mut d, pw + 4, 1);
            for y in 0..ph { assert_eq!(&d[y * (pw + 4)..y * (pw + 4) + pw], &o[y * pw..(y + 1) * pw], "começo {de}->{para} linha {y}"); }
            assert!(d.chunks(pw + 4).all(|r| r[pw..] == [7; 4]), "o resto do passo da linha não é tocado");
            a.draw(1000 + a.dur, &mut d, pw + 4, 1);
            for y in 0..ph { assert_eq!(&d[y * (pw + 4)..y * (pw + 4) + pw], &n[y * pw..(y + 1) * pw], "fim {de}->{para} linha {y}"); }
            assert!(a.done(1000 + a.dur) && !a.done(1000 + a.dur - 1));
        }
    }

    #[test]
    #[ignore]
    fn bench_full_panel() {
        let (pw, ph) = (1800, 1200);
        let (o, n) = (img(pw, ph, 0x10_0000), img(pw, ph, 0x20_0000));
        let a = RotAnim::new(o, n, pw, ph, 0, 1, 0).unwrap();
        let mut d = alloc::vec![0u32; pw * ph];
        for step in [1usize, 2] {
            let t = std::time::Instant::now();
            for k in 0..20 { a.draw(k * 21, &mut d, pw, step); }
            std::println!("passo {step}: {:.2} ms por quadro", t.elapsed().as_secs_f64() * 1000.0 / 20.0);
        }
    }

    #[test]
    fn halfway_through_a_quarter_turn_both_images_are_tilted_shrunk_and_mixed() {
        let (pw, ph) = (300, 200);
        let (o, n) = (alloc::vec![0x0000_00C8u32; pw * ph], alloc::vec![0x00C8_0000u32; pw * ph]);
        let a = RotAnim::new(o, n, pw, ph, 0, 1, 0).unwrap();
        let mut d = alloc::vec![0u32; pw * ph];
        a.draw(a.dur / 2, &mut d, pw, 1);
        let c = d[100 * pw + 150];
        assert!(c & 0xFF > 40 && (c >> 16) & 0xFF > 40, "meio: as duas misturadas ({c:#08x})");
        assert_eq!(d[0], 0, "cantos pretos: a imagem girada e reduzida não chega lá");
        assert_eq!(d[pw * ph - 1], 0);
        // passo 2: mesma imagem em blocos 2x2
        let mut d2 = alloc::vec![0u32; pw * ph];
        a.draw(a.dur / 2, &mut d2, pw, 2);
        assert_eq!(d2[100 * pw + 150], d2[100 * pw + 151]);
        assert_eq!(d2[0], 0);
    }
}
