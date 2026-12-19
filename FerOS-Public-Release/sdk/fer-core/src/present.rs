//! Do canvas ARGB para o framebuffer do GRUB (32 bpp, ordem de cores informada pelo kernel).
use crate::gfx::Canvas;

/// Copia `min(dst.len(), src.len())` pixels com escritas de 128 bits. A memoria de video e lenta e cada escrita de 32 bits vira uma
/// transacao propria (sem cache) ou enche o buffer de combinacao de escrita aos poucos; 16 bytes por vez rendem ate 4x mais nos dois casos.
/// Resultado identico a `copy_from_slice` (testado).
#[inline]
pub fn copy_u32(dst: &mut [u32], src: &[u32]) {
    let n = dst.len().min(src.len());
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::{__m128i, _mm_loadu_si128, _mm_storeu_si128};
        let (d, s) = (dst.as_mut_ptr(), src.as_ptr());
        let mut i = 0;
        // SAFETY: `i + 4 <= n` e `n` nao passa de nenhum dos dois tamanhos; os acessos nao precisam de alinhamento (loadu/storeu).
        unsafe {
            while i + 4 <= n { _mm_storeu_si128(d.add(i) as *mut __m128i, _mm_loadu_si128(s.add(i) as *const __m128i)); i += 4; }
            while i < n { *d.add(i) = *s.add(i); i += 1; }
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    dst[..n].copy_from_slice(&src[..n]);
}

/// Hash de 64 bits de uma linha de pixels. Quatro faixas independentes (rapido) e cada passo e uma bijecao do estado: trocar UM pixel
/// SEMPRE muda o hash; so mudancas em varios pixels ao mesmo tempo poderiam, com probabilidade ~2^-64, se cancelar.
#[inline]
pub fn hash_row(row: &[u32]) -> u64 {
    const K: [u64; 4] = [0x9E37_79B9_7F4A_7C15, 0xC2B2_AE3D_27D4_EB4F, 0x1656_67B1_9E37_79F9, 0x27D4_EB2F_1656_67C5];
    let mut h: [u64; 4] = [0x243F_6A88_85A3_08D3, 0x1319_8A2E_0370_7344, 0xA409_3822_299F_31D0, 0x082E_FA98_EC4E_6C89];
    let mut chunks = row.chunks_exact(8);
    for c in &mut chunks {
        for l in 0..4 {
            let w = c[2 * l] as u64 | (c[2 * l + 1] as u64) << 32;
            h[l] = (h[l] ^ w).wrapping_mul(K[l]).rotate_left(31);
        }
    }
    let mut t = 0u64;
    for &p in chunks.remainder() { t = (t ^ p as u64).wrapping_mul(K[0]).rotate_left(29); }
    h[0].wrapping_add(h[1].wrapping_mul(K[1])).wrapping_add(h[2].wrapping_mul(K[2])).wrapping_add(h[3].wrapping_mul(K[3])).wrapping_add(t) ^ row.len() as u64
}

/// Copia `src` para `dst` (`pitch_px` pixels por linha de destino). Quando o formato do
/// framebuffer e o do canvas coincidem (R@16 G@8 B@0), copia linhas inteiras.
pub fn present(src: &Canvas, dst: &mut [u32], pitch_px: usize, red: u8, green: u8, blue: u8) {
    if pitch_px < src.w { return; }
    let rows = src.h.min(dst.len() / pitch_px.max(1));
    let native = (red, green, blue) == (16, 8, 0);
    for y in 0..rows {
        let s = &src.px[y * src.w..(y + 1) * src.w];
        let d = &mut dst[y * pitch_px..y * pitch_px + src.w];
        if native {
            copy_u32(d, s);
        } else {
            for (o, &p) in d.iter_mut().zip(s) {
                *o = (((p >> 16) & 255) << red) | (((p >> 8) & 255) << green) | ((p & 255) << blue);
            }
        }
    }
}

/// Formato do framebuffer: posicao (em bits) de R, G e B.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fmt { pub red: u8, pub green: u8, pub blue: u8 }

/// Escurece um pixel 0x00RRGGBB por `b` (0..=256, 256 = sem mudanca), canal a canal.
#[inline]
pub fn dim(p: u32, b: u32) -> u32 {
    if b >= 256 { return p; }
    (((p & 0x00FF_00FF) * b >> 8) & 0x00FF_00FF) | (((p & 0x0000_FF00) * b >> 8) & 0x0000_FF00)
}

/// Posicao FISICA (x, y) de um pixel logico (lx, ly) numa tela fisica `pw` x `ph`, para a rotacao `rot`
/// (0 = normal, 1 = 90 graus horario, 2 = 180, 3 = 270). O mouse usa a mesma convencao (ver `Shell`).
#[inline]
pub fn rotate_point(rot: u8, lx: usize, ly: usize, pw: usize, ph: usize) -> (usize, usize) {
    match rot % 4 {
        0 => (lx, ly),
        1 => (pw - 1 - ly, lx),
        2 => (pw - 1 - lx, ph - 1 - ly),
        _ => (ly, ph - 1 - lx),
    }
}

/// Como `present`, mas gira a imagem (`rot`) e aplica brilho por software (`brightness` 0..=1).
/// O canvas tem o tamanho LOGICO (trocado quando `rot` e impar); o destino tem `pitch_px` por linha.
pub fn present_ex(src: &Canvas, dst: &mut [u32], pitch_px: usize, fmt: Fmt, rot: u8, brightness: f32) {
    let b = ((if brightness.is_finite() { brightness } else { 1.0 }).clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
    let (pw, ph) = if rot % 2 == 1 { (src.h, src.w) } else { (src.w, src.h) };
    if pitch_px < pw || ph == 0 || pw == 0 { return; }
    let rows = ph.min(dst.len() / pitch_px);
    let native = (fmt.red, fmt.green, fmt.blue) == (16, 8, 0);
    let conv = |p: u32| -> u32 {
        let p = dim(p, b);
        if native { p } else { (((p >> 16) & 255) << fmt.red) | (((p >> 8) & 255) << fmt.green) | ((p & 255) << fmt.blue) }
    };
    if rot % 4 == 0 {
        for y in 0..rows {
            let s = &src.px[y * src.w..(y + 1) * src.w];
            let d = &mut dst[y * pitch_px..y * pitch_px + src.w];
            if native && b >= 256 { copy_u32(d, s); } else { for (o, &p) in d.iter_mut().zip(s) { *o = conv(p); } }
        }
        return;
    }
    // Rotacao em ladrilhos de 16x16: a leitura (por linhas) e a escrita (por colunas) ficam dentro de poucas linhas de
    // cache; varrer a imagem inteira linha a linha espalhava cada escrita por uma pagina diferente.
    const T: usize = 16;
    for ty in (0..src.h).step_by(T) {
        for tx in (0..src.w).step_by(T) {
            for ly in ty..(ty + T).min(src.h) {
                for lx in tx..(tx + T).min(src.w) {
                    let (x, y) = rotate_point(rot, lx, ly, pw, ph);
                    if y < rows { dst[y * pitch_px + x] = conv(src.px[ly * src.w + lx]); }
                }
            }
        }
    }
}

/// Apresentador incremental: guarda o ultimo quadro enviado e, a cada quadro novo, escreve no framebuffer SO o trecho
/// (da primeira a ultima coluna diferente, por linha) que mudou. O framebuffer do GRUB e memoria de video (sem cache,
/// escrita lenta): mover o mouse ou animar uma pequena regiao deixa de custar 3 MB de escrita por quadro.
/// O resultado e IDENTICO a `present_ex` quadro a quadro (testado); qualquer mudanca de tamanho, rotacao, brilho,
/// formato ou destino invalida o historico e manda o quadro inteiro.
#[derive(Default)]
pub struct Presenter {
    last: alloc::vec::Vec<u32>,
    key: Option<(usize, usize, usize, usize, Fmt, u8, u32)>,
}

impl Presenter {
    pub fn new() -> Presenter { Presenter::default() }
    /// Esquece o quadro anterior (ex.: outro processo escreveu no framebuffer): o proximo quadro vai inteiro.
    pub fn invalidate(&mut self) { self.key = None; }
    /// Esquece o quadro anterior E devolve a memoria dele (3 MiB a 1024x768): o heap de 32 MiB do Fer e apertado.
    pub fn release(&mut self) { self.key = None; self.last = alloc::vec::Vec::new(); }
    /// Bytes retidos pelo quadro anterior.
    pub fn retained_bytes(&self) -> usize { self.last.capacity() * 4 }

    /// Devolve quantos pixels foram escritos no destino.
    pub fn present(&mut self, src: &Canvas, dst: &mut [u32], pitch_px: usize, fmt: Fmt, rot: u8, brightness: f32) -> usize {
        let b = ((if brightness.is_finite() { brightness } else { 1.0 }).clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
        let key = (src.w, src.h, pitch_px, dst.len(), fmt, rot % 4, b);
        if self.key != Some(key) || self.last.len() != src.px.len() {
            self.last.clear();
            self.last.extend_from_slice(&src.px);
            self.key = Some(key);
            present_ex(src, dst, pitch_px, fmt, rot, brightness);
            return src.px.len();
        }
        let (pw, ph) = if rot % 2 == 1 { (src.h, src.w) } else { (src.w, src.h) };
        if pitch_px < pw || ph == 0 || pw == 0 { return 0; }
        let rows = ph.min(dst.len() / pitch_px);
        let native = (fmt.red, fmt.green, fmt.blue) == (16, 8, 0);
        let conv = |p: u32| -> u32 {
            let p = dim(p, b);
            if native { p } else { (((p >> 16) & 255) << fmt.red) | (((p >> 8) & 255) << fmt.green) | ((p & 255) << fmt.blue) }
        };
        let mut written = 0;
        for ly in 0..src.h {
            let (s, l) = (&src.px[ly * src.w..(ly + 1) * src.w], &mut self.last[ly * src.w..(ly + 1) * src.w]);
            if s == &*l { continue; }
            let a = s.iter().zip(l.iter()).position(|(x, y)| x != y).unwrap_or(0);
            let z = s.iter().zip(l.iter()).rposition(|(x, y)| x != y).unwrap_or(src.w - 1);
            if rot % 4 == 0 {
                if ly < rows {
                    let d = &mut dst[ly * pitch_px + a..ly * pitch_px + z + 1];
                    if native && b >= 256 { copy_u32(d, &s[a..=z]); } else { for (o, &p) in d.iter_mut().zip(&s[a..=z]) { *o = conv(p); } }
                }
            } else {
                for lx in a..=z {
                    let (x, y) = rotate_point(rot, lx, ly, pw, ph);
                    if y < rows { dst[y * pitch_px + x] = conv(s[lx]); }
                }
            }
            written += z + 1 - a;
            l[a..=z].copy_from_slice(&s[a..=z]);
        }
        written
    }
}

/// Apresentador por linhas: guarda so um hash de 64 bits por linha do quadro anterior (6 KiB a 768 linhas, contra os 4 MiB do `Presenter`,
/// que estouravam o heap de 32 MiB ao girar a tela) e escreve no framebuffer SO as linhas que mudaram. Uma passada so: le a linha do canvas
/// (que esta na RAM), calcula o hash e, se mudou, escreve a linha inteira com escritas de 128 bits. No pior caso (tudo mudou) custa so o
/// hash a mais (~0,5 ms a 1024x768) sobre a copia completa. Com rotacao nao ha historico: cada quadro vai inteiro.
/// O resultado e IDENTICO a `present_ex` quadro a quadro (testado); mudanca de tamanho, brilho, formato ou destino manda o quadro inteiro.
#[derive(Default)]
pub struct RowPresenter {
    hashes: alloc::vec::Vec<u64>,
    scratch: alloc::vec::Vec<u32>,
    key: Option<(usize, usize, usize, usize, Fmt, u8, u32)>,
    acc: (u64, u32),
    /// C3.121: o ultimo quadro foi inteiro (passou por cima do buraco do plano de video, que entao precisa ser redesenhado).
    last_full: bool,
    /// C3.176: linhas `(primeira, depois da ultima)` escritas no ultimo quadro (o dano que a GUI avisa ao App Server).
    rows: Option<(usize, usize)>,
    /// C22.8: compara cada linha mudada com o que o destino já tem e escreve só o trecho diferente (destino em memória
    /// comum: a camada do App Server; na tela, ler o framebuffer custaria caro). Dá também as colunas do dano.
    pub track_cols: bool,
    cols: Option<(usize, usize)>,
    /// C22.9: o último desenho só mudou estas linhas `(primeira, depois da última)` (redesenho parcial): as outras nem são
    /// lidas para o hash (a 1800x1200, varrer o quadro inteiro para achar uma faixa de 30 linhas custava milissegundos).
    /// C22.10: várias faixas (as passadas do redesenho parcial), ordenadas e sem sobreposição.
    damage: Option<alloc::vec::Vec<(usize, usize)>>,
}

impl RowPresenter {
    pub fn new() -> RowPresenter { RowPresenter::default() }
    /// C22.9: o próximo `present` só precisa olhar a área `(x0, y0, x1, y1)` que o desenho mudou (`None` = tudo).
    /// Vale para um `present` só. Fora da área o canvas é o mesmo do quadro anterior (o limite do canvas garante).
    pub fn set_damage(&mut self, d: Option<(i32, i32, i32, i32)>) {
        self.damage = d.map(|(_, y0, _, y1)| alloc::vec![(y0.max(0) as usize, y1.max(y0).max(0) as usize)]);
    }
    /// C22.10: o próximo `present` só olha estas áreas `(x0, y0, x1, y1)` (vazio = tudo). Vale para um `present` só.
    pub fn set_damage_rects(&mut self, rects: &[(i32, i32, i32, i32)]) {
        if rects.is_empty() { self.damage = None; return; }
        let mut f = alloc::vec::Vec::new();
        crate::compasso::faixas(rects, &mut f);
        self.damage = Some(f);
    }
    /// Esquece o quadro anterior (outro processo escreveu no framebuffer): o proximo quadro vai inteiro.
    pub fn invalidate(&mut self) { self.key = None; }
    pub fn incremental(&self) -> bool { true }
    /// Para o log do desempenho: (modo completo: sempre zero, (ms, quadros) do modo por linhas).
    pub fn stats(&self) -> [(u64, u32); 2] { [(0, 0), self.acc] }
    /// Bytes retidos (so os hashes e a linha de trabalho).
    pub fn retained_bytes(&self) -> usize { self.hashes.capacity() * 8 + self.scratch.capacity() * 4 }

    /// Apresenta um quadro; `now` devolve ms (so a diferenca importa). Devolve quantos pixels foram escritos no destino.
    pub fn present(&mut self, src: &Canvas, dst: &mut [u32], pitch_px: usize, fmt: Fmt, rot: u8, brightness: f32, now: impl FnMut() -> u64) -> usize {
        self.present_hole(src, dst, pitch_px, fmt, rot, brightness, now, None)
    }

    /// C3.121: como `present`, mas as linhas que mudaram NAO sao escritas dentro do retangulo `hole` (x, y, w, h; so sem
    /// rotacao): ali fica o plano de video, escrito direto do YUV. Um quadro inteiro (`last_was_full`) passa por cima.
    pub fn present_hole(&mut self, src: &Canvas, dst: &mut [u32], pitch_px: usize, fmt: Fmt, rot: u8, brightness: f32, mut now: impl FnMut() -> u64, hole: Option<(usize, usize, usize, usize)>) -> usize {
        let t0 = now();
        let n = self.present_inner(src, dst, pitch_px, fmt, rot, brightness, if rot % 4 == 0 { hole } else { None });
        self.acc.0 += now().saturating_sub(t0);
        self.acc.1 += 1;
        n
    }

    /// O ultimo `present` escreveu o quadro inteiro (inclusive o buraco do plano de video)?
    pub fn last_was_full(&self) -> bool { self.last_full }
    /// C3.176: faixa de linhas escritas no ultimo quadro (`None` = nada mudou).
    pub fn last_rows(&self) -> Option<(usize, usize)> { self.rows }
    /// C22.8: retângulo `(x0, y0, x1, y1)` escrito no último quadro (com `track_cols`; sem ele, linhas inteiras).
    pub fn last_rect(&self) -> Option<(usize, usize, usize, usize)> {
        let (y0, y1) = self.rows?;
        let (x0, x1) = self.cols?;
        Some((x0, y0, x1, y1))
    }

    fn present_inner(&mut self, src: &Canvas, dst: &mut [u32], pitch_px: usize, fmt: Fmt, rot: u8, brightness: f32, hole: Option<(usize, usize, usize, usize)>) -> usize {
        let b = ((if brightness.is_finite() { brightness } else { 1.0 }).clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
        let key = (src.w, src.h, pitch_px, dst.len(), fmt, rot % 4, b);
        let damage = self.damage.take();
        let full = self.key != Some(key) || self.hashes.len() != src.h || rot % 4 != 0;
        self.last_full = full;
        self.rows = None;
        self.cols = None;
        if full {
            self.rows = Some((0, src.h));
            self.cols = Some((0, src.w));
            self.hashes.clear();
            self.hashes.extend((0..src.h).map(|y| hash_row(&src.px[y * src.w..(y + 1) * src.w])));
            // com rotacao nao ha historico por linha: o proximo quadro tambem vai inteiro
            self.key = if rot % 4 == 0 { Some(key) } else { None };
            present_ex(src, dst, pitch_px, fmt, rot, brightness);
            return src.px.len();
        }
        if pitch_px < src.w || src.w == 0 { return 0; }
        let rows = src.h.min(dst.len() / pitch_px);
        let native = (fmt.red, fmt.green, fmt.blue) == (16, 8, 0) && b >= 256;
        let mut written = 0;
        let bands = damage.unwrap_or_else(|| alloc::vec![(0, src.h)]);
        for ly in bands.iter().flat_map(|&(a, z)| a.min(src.h)..z.min(src.h)) {
            let s = &src.px[ly * src.w..(ly + 1) * src.w];
            let h = hash_row(s);
            if h == self.hashes[ly] { continue; }
            self.hashes[ly] = h;
            if ly >= rows { continue; }
            let d = &mut dst[ly * pitch_px..ly * pitch_px + src.w];
            let cols = hole.and_then(|(hx, hy, hw, hh)| if ly >= hy && ly < hy + hh { Some((hx, hx + hw)) } else { None });
            let segs = crate::display::outside_hole(src.w, 0, cols);
            if !native {
                self.scratch.clear();
                self.scratch.extend(s.iter().map(|&p| {
                    let p = dim(p, b);
                    if (fmt.red, fmt.green, fmt.blue) == (16, 8, 0) { p } else { (((p >> 16) & 255) << fmt.red) | (((p >> 8) & 255) << fmt.green) | ((p & 255) << fmt.blue) }
                }));
            }
            let row: &[u32] = if native { s } else { &self.scratch };
            let mut changed = false;
            for (a, z) in segs {
                let (a, z) = if self.track_cols {
                    // só o trecho que difere do que o destino já tem
                    let Some(i0) = (a..z).find(|&i| d[i] != row[i]) else { continue };
                    let i1 = (i0..z).rev().find(|&i| d[i] != row[i]).unwrap_or(i0) + 1;
                    (i0, i1)
                } else { (a, z) };
                copy_u32(&mut d[a..z], &row[a..z]);
                written += z - a;
                changed = true;
                self.cols = Some(self.cols.map_or((a, z), |(x0, x1)| (x0.min(a), x1.max(z))));
            }
            if changed { self.rows = Some(self.rows.map_or((ly, ly + 1), |(a, _)| (a, ly + 1))); }
        }
        written
    }
}

/// Escolhe sozinho entre copiar a tela inteira e apresentar so o que mudou, medindo qual e mais RAPIDO NESTA MAQUINA.
///
/// Por que medir: no QEMU/TCG (medido: 0,9 ms contra 3,2 ms por quadro) comparar 3 MB custa mais que copia-los, mas numa
/// memoria de video real (sem cache, escrita lenta) escrever 3 MB custa muito mais que compara-los. Nao da para saber
/// de antemao, entao o apresentador testa: 20 quadros de cada modo, usa o melhor por 1500 quadros e testa de novo (a sondagem custa ~2% no pior caso).
/// Empate vai para a copia inteira (mais simples, sem tocar no historico).
pub struct AutoPresenter {
    inc: Presenter,
    /// Modo usado nos proximos quadros.
    incremental: bool,
    phase: Phase,
    left: u32,
    /// (ms acumulados, quadros) por modo: 0 = completo, 1 = incremental.
    acc: [(u64, u32); 2],
    /// Falso = nunca sonda o modo incremental (nao aloca o quadro anterior).
    allow_inc: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase { ProbeFull, ProbeInc, Run }

const PROBE_FRAMES: u32 = 20;
const RUN_FRAMES: u32 = 1500;

impl AutoPresenter {
    pub fn new() -> AutoPresenter { AutoPresenter { inc: Presenter::new(), incremental: false, phase: Phase::ProbeFull, left: PROBE_FRAMES, acc: [(0, 0); 2], allow_inc: true } }
    /// So apresentacao completa: nao reserva memoria para o modo incremental (usado quando o heap esta apertado).
    pub fn full_only() -> AutoPresenter { let mut a = AutoPresenter::new(); a.allow_inc = false; a.phase = Phase::Run; a.left = u32::MAX; a }
    /// Modo em uso agora (`true` = incremental).
    pub fn incremental(&self) -> bool { self.incremental }
    /// Esquece o quadro anterior (o framebuffer foi apagado por fora): o proximo quadro e copiado inteiro.
    pub fn invalidate(&mut self) { self.inc.invalidate(); }
    /// Total de ms gasto em cada modo (completo, incremental) e quadros, para o log.
    pub fn stats(&self) -> [(u64, u32); 2] { self.acc }

    /// Apresenta um quadro; `now` devolve ms (so a diferenca importa). Devolve os pixels escritos.
    pub fn present(&mut self, src: &Canvas, dst: &mut [u32], pitch_px: usize, fmt: Fmt, rot: u8, brightness: f32, mut now: impl FnMut() -> u64) -> usize {
        let t0 = now();
        let n = if self.incremental {
            self.inc.present(src, dst, pitch_px, fmt, rot, brightness)
        } else {
            present_ex(src, dst, pitch_px, fmt, rot, brightness);
            src.px.len()
        };
        let dt = now().saturating_sub(t0);
        let m = self.incremental as usize;
        self.acc[m].0 += dt;
        self.acc[m].1 += 1;
        self.left = self.left.saturating_sub(1);
        if self.left == 0 && !self.allow_inc { self.left = u32::MAX; }
        if self.left == 0 {
            match self.phase {
                Phase::ProbeFull => { self.phase = Phase::ProbeInc; self.incremental = true; self.inc.invalidate(); self.left = PROBE_FRAMES; self.acc[1] = (0, 0); }
                Phase::ProbeInc => {
                    let mean = |a: (u64, u32)| a.0 as f64 / a.1.max(1) as f64;
                    self.incremental = mean(self.acc[1]) < mean(self.acc[0]);
                    if !self.incremental { self.inc.release(); }
                    self.phase = Phase::Run;
                    self.left = RUN_FRAMES;
                }
                Phase::Run => { self.phase = Phase::ProbeFull; self.incremental = false; self.inc.release(); self.left = PROBE_FRAMES; self.acc[0] = (0, 0); }
            }
        }
        n
    }
}

impl Default for AutoPresenter { fn default() -> Self { Self::new() } }

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn presenter_release_gives_the_frame_memory_back_and_still_presents_correctly() {
        let mut c = Canvas::new(64, 48);
        c.fill(0xFF102030);
        let fmt = Fmt { red: 16, green: 8, blue: 0 };
        let mut p = Presenter::new();
        let mut a = vec![0u32; 64 * 48];
        p.present(&c, &mut a, 64, fmt, 0, 1.0);
        assert!(p.retained_bytes() >= 64 * 48 * 4);
        p.release();
        assert_eq!(p.retained_bytes(), 0);
        let mut b = vec![0u32; 64 * 48];
        p.present(&c, &mut b, 64, fmt, 0, 1.0);
        assert_eq!(a, b);
    }
    #[test]
    fn c228_dano_por_retangulo_so_o_que_mudou() {
        let (w, h) = (64usize, 40usize);
        let mut src = Canvas::new(w, h);
        for (i, p) in src.px.iter_mut().enumerate() { *p = i as u32 & 0xFFFFFF; }
        let mut dst = alloc::vec![0u32; w * h];
        let mut r = RowPresenter::new();
        r.track_cols = true;
        let fmt = Fmt { red: 16, green: 8, blue: 0 };
        r.present(&src, &mut dst, w, fmt, 0, 1.0, || 0);
        assert_eq!(r.last_rect(), Some((0, 0, w, h)), "primeiro quadro: tudo");
        // muda um retângulo 10..20 x 5..8
        for y in 5..8 { for x in 10..20 { src.px[y * w + x] = 0x00FF00FF; } }
        let n = r.present(&src, &mut dst, w, fmt, 0, 1.0, || 0);
        assert_eq!(r.last_rect(), Some((10, 5, 20, 8)));
        assert_eq!(n, 30, "escreveu só os 30 pixels mudados");
        assert!(dst == src.px, "o destino ficou igual à imagem");
        r.present(&src, &mut dst, w, fmt, 0, 1.0, || 0);
        assert_eq!(r.last_rect(), None, "nada mudou");
    }

    #[test]
    fn full_only_never_allocates_the_previous_frame() {
        let mut c = Canvas::new(32, 24);
        c.fill(0xFF203040);
        let fmt = Fmt { red: 16, green: 8, blue: 0 };
        let mut ap = AutoPresenter::full_only();
        let mut d = vec![0u32; 32 * 24];
        for i in 0..3000u64 {
            ap.present(&c, &mut d, 32, fmt, 0, 1.0, || i);
            assert!(!ap.incremental());
        }
        assert_eq!(ap.inc.retained_bytes(), 0);
        assert_eq!(d[0], 0xFF203040);
    }
    #[test]
    fn native_order_copies_rows_and_respects_pitch() {
        let mut c = Canvas::new(3, 2);
        c.px.copy_from_slice(&[0xFF010203, 0xFF040506, 0xFF070809, 0xFF0A0B0C, 0xFF0D0E0F, 0xFF101112]);
        let mut fb = vec![0xDEADBEEFu32; 10]; // pitch de 5 pixels
        present(&c, &mut fb, 5, 16, 8, 0);
        assert_eq!(&fb[0..3], &[0xFF010203, 0xFF040506, 0xFF070809]);
        assert_eq!(&fb[3..5], &[0xDEADBEEF; 2], "preenchimento da linha intacto");
        assert_eq!(&fb[5..8], &[0xFF0A0B0C, 0xFF0D0E0F, 0xFF101112]);
    }
    #[test]
    fn bgr_order_swaps_channels() {
        let mut c = Canvas::new(1, 1);
        c.px[0] = 0xFF112233;
        let mut fb = vec![0u32; 1];
        present(&c, &mut fb, 1, 0, 8, 16);
        assert_eq!(fb[0], 0x332211);
    }
    fn labeled(w: usize, h: usize) -> Canvas {
        let mut c = Canvas::new(w, h);
        for y in 0..h { for x in 0..w { c.px[y * w + x] = 0xFF00_0000 | ((x as u32) << 8) | y as u32; } }
        c
    }
    const NATIVE: Fmt = Fmt { red: 16, green: 8, blue: 0 };

    #[test]
    fn rotation_maps_every_pixel_to_the_right_corner() {
        // logico 4 x 2 -> fisico 2 x 4 para 90 e 270
        let c = labeled(4, 2);
        for (rot, corner_lt, corner_rb) in [(1u8, (1, 0), (0, 3)), (3u8, (0, 3), (1, 0)), (2u8, (3, 1), (0, 0))] {
            let (pw, ph) = if rot % 2 == 1 { (2, 4) } else { (4, 2) };
            let mut fb = vec![0u32; pw * ph];
            present_ex(&c, &mut fb, pw, NATIVE, rot, 1.0);
            // o pixel logico (0,0) vai para `corner_lt`; o (w-1,h-1) para `corner_rb`
            assert_eq!(fb[corner_lt.1 * pw + corner_lt.0] & 0xFFFF, 0, "rot {rot}: origem");
            assert_eq!(fb[corner_rb.1 * pw + corner_rb.0] & 0xFFFF, (3 << 8) | 1, "rot {rot}: fim");
            // bijecao: nenhum pixel perdido nem repetido
            let mut seen = fb.clone(); seen.sort(); seen.dedup();
            assert_eq!(seen.len(), pw * ph, "rot {rot}");
        }
    }

    #[test]
    fn four_quarter_turns_are_the_identity_and_zero_is_a_copy() {
        for (lw, lh) in [(5, 3), (3, 5), (4, 4)] {
            for rot in 0..4u8 {
                for (lx, ly) in [(0, 0), (lw - 1, 0), (0, lh - 1), (lw - 1, lh - 1), (lw / 2, lh / 2)] {
                    let (pw, ph) = if rot % 2 == 1 { (lh, lw) } else { (lw, lh) };
                    let (x, y) = rotate_point(rot, lx, ly, pw, ph);
                    assert!(x < pw && y < ph, "rot {rot} ({lx},{ly}) -> ({x},{y}) fora de {pw}x{ph}");
                }
            }
        }
        let c = labeled(3, 2);
        let mut fb = vec![0u32; 6];
        present_ex(&c, &mut fb, 3, NATIVE, 0, 1.0);
        assert_eq!(fb, c.px);
    }

    #[test]
    fn brightness_scales_each_channel_and_never_touches_alpha_or_order() {
        assert_eq!(dim(0x00FF_8040, 256), 0x00FF_8040);
        assert_eq!(dim(0x00FF_8040, 128), 0x007F_4020);
        assert_eq!(dim(0x00FF_FFFF, 0), 0);
        let mut c = Canvas::new(1, 1);
        c.px[0] = 0xFF11_2233;
        let mut fb = vec![0u32; 1];
        present_ex(&c, &mut fb, 1, Fmt { red: 0, green: 8, blue: 16 }, 0, 1.0);
        assert_eq!(fb[0], 0x0033_2211, "ordem BGR sem escurecer");
        present_ex(&c, &mut fb, 1, NATIVE, 0, 0.5);
        assert!(((fb[0] >> 16) & 255) <= 0x09 && ((fb[0] >> 16) & 255) >= 0x08, "{:#x}", fb[0]);
        present_ex(&c, &mut fb, 1, NATIVE, 0, f32::NAN);
        assert_eq!(fb[0] & 0xFF_FFFF, 0x11_2233, "NaN = sem escurecer");
    }

    #[test]
    fn rotated_present_never_overflows_a_short_destination() {
        let c = Canvas::new(8, 5);
        for rot in 0..4 {
            let mut fb = vec![0u32; 7];
            present_ex(&c, &mut fb, 5, NATIVE, rot, 0.7);
            present_ex(&c, &mut fb, 3, NATIVE, rot, 0.7); // pitch menor que a largura: ignora
        }
    }

    #[test]
    fn short_destination_never_overflows() {
        let c = Canvas::new(4, 4);
        let mut fb = vec![0u32; 6];
        present(&c, &mut fb, 4, 16, 8, 0); // so cabe uma linha
        present(&c, &mut fb, 3, 16, 8, 0); // pitch menor que a largura: ignora
    }

    fn rng(state: &mut u64) -> u32 { *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (*state >> 33) as u32 }

    #[test]
    fn incremental_presenter_is_identical_to_a_full_present_every_frame() {
        let fmts = [NATIVE, Fmt { red: 0, green: 8, blue: 16 }];
        for (w, h) in [(37usize, 23usize), (64, 40), (5, 9)] {
            for rot in 0..4u8 {
                for fmt in fmts {
                    for bright in [1.0f32, 0.5] {
                        let mut st = 0x1234_5678_9abc_def0u64 ^ (w * 131 + h * 7 + rot as usize) as u64;
                        let (pw, ph) = if rot % 2 == 1 { (h, w) } else { (w, h) };
                        let pitch = pw + 3;
                        let mut a = vec![0xDEAD_BEEFu32; pitch * ph];
                        let mut r = a.clone();
                        let mut c = Canvas::new(w, h);
                        let mut p = Presenter::new();
                        for frame in 0..30 {
                            match frame % 5 {
                                0 => for px in c.px.iter_mut() { *px = 0xFF00_0000 | rng(&mut st) & 0xFF_FFFF; },
                                1 => {}
                                _ => for _ in 0..(1 + rng(&mut st) % 6) { let i = rng(&mut st) as usize % c.px.len(); c.px[i] = 0xFF00_0000 | rng(&mut st) & 0xFF_FFFF; },
                            }
                            let n = p.present(&c, &mut a, pitch, fmt, rot, bright);
                            present_ex(&c, &mut r, pitch, fmt, rot, bright);
                            assert_eq!(a, r, "{w}x{h} rot {rot} {fmt:?} b {bright} quadro {frame}");
                            if frame % 5 == 1 { assert_eq!(n, 0, "quadro igual ao anterior nao escreve nada"); }
                            if frame % 5 >= 2 { assert!(n < c.px.len() / 2 + 8, "so o que mudou: {n}"); }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn presenter_resends_everything_when_anything_about_the_target_changes() {
        let mut c = Canvas::new(8, 4);
        for (i, px) in c.px.iter_mut().enumerate() { *px = 0xFF00_0000 | (i as u32 * 0x010203); }
        let mut fb = vec![0u32; 8 * 4];
        let mut p = Presenter::new();
        assert_eq!(p.present(&c, &mut fb, 8, NATIVE, 0, 1.0), 32, "primeiro quadro vai inteiro");
        assert_eq!(p.present(&c, &mut fb, 8, NATIVE, 0, 1.0), 0);
        fb.fill(0); // alguem apagou o framebuffer por fora
        p.invalidate();
        assert_eq!(p.present(&c, &mut fb, 8, NATIVE, 0, 1.0), 32);
        assert_eq!(fb, c.px);
        assert_eq!(p.present(&c, &mut fb, 8, NATIVE, 0, 0.5), 32, "brilho mudou");
        assert_eq!(p.present(&c, &mut fb, 8, Fmt { red: 0, green: 8, blue: 16 }, 0, 0.5), 32, "formato mudou");
        assert_eq!(p.present(&c, &mut fb, 8, Fmt { red: 0, green: 8, blue: 16 }, 0, 0.5), 0);
        let mut big = vec![0u32; 8 * 8];
        assert_eq!(p.present(&c, &mut big, 8, Fmt { red: 0, green: 8, blue: 16 }, 0, 0.5), 32, "destino mudou");
        c.px[9] ^= 0xFF;
        let n = p.present(&c, &mut big, 8, Fmt { red: 0, green: 8, blue: 16 }, 0, 0.5);
        assert_eq!(n, 1, "um pixel mudou, um pixel escrito");
    }

    fn run_auto(cost_full: u64, cost_inc: u64, frames: u32) -> (AutoPresenter, u32) {
        use core::cell::Cell;
        let mut c = Canvas::new(16, 8);
        let mut a = vec![0u32; 16 * 8];
        let mut r = a.clone();
        let mut p = AutoPresenter::new();
        let (base, calls) = (Cell::new(0u64), Cell::new(0u32));
        let mut inc_frames = 0;
        for f in 0..frames {
            c.px[(f as usize * 5) % 128] = 0xFF00_0000 | f * 977;
            let cost = if p.incremental() { inc_frames += 1; cost_inc } else { cost_full };
            calls.set(0);
            p.present(&c, &mut a, 16, NATIVE, 0, 1.0, || { let k = calls.get(); calls.set(k + 1); base.get() + if k == 1 { cost } else { 0 } });
            base.set(base.get() + cost + 1);
            present_ex(&c, &mut r, 16, NATIVE, 0, 1.0);
            assert_eq!(a, r, "quadro {f}: qualquer que seja o modo, a imagem e a mesma");
        }
        (p, inc_frames)
    }

    #[test]
    fn auto_presenter_picks_the_faster_mode_and_keeps_the_picture_identical() {
        let (p, inc) = run_auto(10, 2, 400);
        assert!(inc > 300, "incremental e 5x mais rapido: usou {inc} de 400 quadros");
        assert!(p.stats()[1].1 > 0);
        let (_, inc) = run_auto(1, 4, 400);
        assert!(inc < 70, "completo e mais rapido: o incremental so roda nas sondagens ({inc})");
        let (_, inc) = run_auto(3, 3, 400);
        assert!(inc < 70, "empate vai para o completo ({inc})");
    }

    #[test]
    fn auto_presenter_reprobes_so_it_can_change_its_mind() {
        use core::cell::Cell;
        let mut c = Canvas::new(8, 8);
        let mut a = vec![0u32; 64];
        let mut p = AutoPresenter::new();
        let (base, calls, cost_inc) = (Cell::new(0u64), Cell::new(0u32), Cell::new(2u64));
        let mut last_modes = std::vec::Vec::new();
        for f in 0..4000u32 {
            if f == 1000 { cost_inc.set(50); } // a maquina "ficou" ruim para o incremental
            c.px[(f % 64) as usize] = 0xFF00_0000 | f;
            let cost = if p.incremental() { cost_inc.get() } else { 10 };
            calls.set(0);
            p.present(&c, &mut a, 8, NATIVE, 0, 1.0, || { let k = calls.get(); calls.set(k + 1); base.get() + if k == 1 { cost } else { 0 } });
            base.set(base.get() + cost);
            if f % 100 == 99 { last_modes.push(p.incremental()); }
        }
        assert!(last_modes[3], "no comeco o incremental ganha");
        assert!(!last_modes[last_modes.len() - 1], "depois de piorar, a reavaliacao volta ao completo: {last_modes:?}");
    }

    #[test]
    fn copy_u32_equals_copy_from_slice_for_any_length_and_alignment() {
        let mut st = 0x0BAD_C0DE_u64;
        for len in 0..40usize {
            for off in 0..4usize {
                let src: alloc::vec::Vec<u32> = (0..len + off).map(|_| rng(&mut st) as u32).collect();
                let mut a = vec![0xAAAA_AAAAu32; len + off + 2];
                let mut b = a.clone();
                copy_u32(&mut a[off..off + len], &src[off..off + len]);
                b[off..off + len].copy_from_slice(&src[off..off + len]);
                assert_eq!(a, b, "len {len} off {off}");
            }
        }
        let mut d = [1u32; 3];
        copy_u32(&mut d, &[9u32; 8]);
        assert_eq!(d, [9; 3], "usa o menor dos dois tamanhos");
    }

    #[test]
    fn hash_row_detects_every_single_pixel_change_and_swaps() {
        let mut st = 7u64;
        for w in [1usize, 7, 8, 9, 64, 1024, 1800] {
            let row: alloc::vec::Vec<u32> = (0..w).map(|_| rng(&mut st) as u32).collect();
            let h0 = hash_row(&row);
            assert_eq!(h0, hash_row(&row));
            for i in 0..w {
                let mut r = row.clone();
                r[i] ^= 1 << (i % 32);
                assert_ne!(hash_row(&r), h0, "pixel {i} de {w}");
            }
            if w > 2 && row[0] != row[w - 1] { let mut r = row.clone(); r.swap(0, w - 1); assert_ne!(hash_row(&r), h0, "troca de pixels {w}"); }
        }
    }

    #[test]
    fn row_presenter_is_identical_to_a_full_present_every_frame() {
        let fmts = [NATIVE, Fmt { red: 0, green: 8, blue: 16 }];
        for (w, h) in [(37usize, 23usize), (64, 40), (5, 9), (1, 4)] {
            for rot in 0..4u8 {
                for fmt in fmts {
                    for bright in [1.0f32, 0.5] {
                        let mut st = 0x1234_5678_9abc_def0u64 ^ (w * 131 + h * 7 + rot as usize) as u64;
                        let (pw, ph) = if rot % 2 == 1 { (h, w) } else { (w, h) };
                        let pitch = pw + 3;
                        let mut a = vec![0xDEAD_BEEFu32; pitch * ph];
                        let mut r = a.clone();
                        let mut c = Canvas::new(w, h);
                        let mut p = RowPresenter::new();
                        for frame in 0..30 {
                            match frame % 5 {
                                0 => for px in c.px.iter_mut() { *px = 0xFF00_0000 | rng(&mut st) & 0xFF_FFFF; },
                                1 => {}
                                _ => for _ in 0..(1 + rng(&mut st) % 6) { let i = rng(&mut st) as usize % c.px.len(); c.px[i] = 0xFF00_0000 | rng(&mut st) & 0xFF_FFFF; },
                            }
                            let n = p.present(&c, &mut a, pitch, fmt, rot, bright, || 0);
                            present_ex(&c, &mut r, pitch, fmt, rot, bright);
                            assert_eq!(a, r, "{w}x{h} rot {rot} {fmt:?} b {bright} quadro {frame}");
                            if rot == 0 && frame % 5 == 1 && frame > 0 { assert_eq!(n, 0, "quadro igual ao anterior nao escreve nada"); }
                            if rot == 0 && frame % 5 >= 2 { assert!(n <= 6 * w, "so as linhas que mudaram: {n}"); }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn c3121_row_presenter_never_writes_inside_the_video_hole_after_the_first_frame() {
        for fmt in [NATIVE, Fmt { red: 0, green: 8, blue: 16 }] {
            let (w, h) = (64usize, 40usize);
            let hole = (10, 8, 30, 20);
            let inside = |x: usize, y: usize| x >= 10 && x < 40 && y >= 8 && y < 28;
            let mut c = Canvas::new(w, h);
            let mut st = 99u64;
            for px in c.px.iter_mut() { *px = 0xFF00_0000 | rng(&mut st) & 0xFF_FFFF; }
            let (mut fb, mut r) = (vec![0u32; w * h], vec![0u32; w * h]);
            let mut p = RowPresenter::new();
            p.present_hole(&c, &mut fb, w, fmt, 0, 1.0, || 0, Some(hole));
            assert!(p.last_was_full(), "o primeiro quadro vai inteiro (quem chama redesenha o plano)");
            // o "plano de video" pinta o buraco; depois a interface muda em linhas que cruzam o buraco
            for y in 8..28 { for x in 10..40 { fb[y * w + x] = 0x00AB_CDEF; } }
            for _ in 0..40 { let i = rng(&mut st) as usize % c.px.len(); c.px[i] = 0xFF00_0000 | rng(&mut st) & 0xFF_FFFF; }
            let n = p.present_hole(&c, &mut fb, w, fmt, 0, 1.0, || 0, Some(hole));
            assert!(!p.last_was_full());
            assert!(n > 0);
            present_ex(&c, &mut r, w, fmt, 0, 1.0);
            for y in 0..h { for x in 0..w {
                if inside(x, y) { assert_eq!(fb[y * w + x], 0x00AB_CDEF, "plano intacto em ({x},{y})"); }
                else { assert_eq!(fb[y * w + x], r[y * w + x], "interface correta em ({x},{y})"); }
            } }
        }
    }

    #[test]
    fn c229_damage_hint_scans_only_the_redrawn_rows_and_stays_identical() {
        let mut c = Canvas::new(64, 40);
        for (i, px) in c.px.iter_mut().enumerate() { *px = 0xFF00_0000 | (i as u32).wrapping_mul(2654435761) & 0xFF_FFFF; }
        let mut fb = vec![0u32; 64 * 40];
        let mut p = RowPresenter::new();
        p.present(&c, &mut fb, 64, NATIVE, 0, 1.0, || 0);
        // redesenho parcial das linhas 10..14: só elas mudam e só elas são olhadas
        for y in 10..14 { c.px[y * 64 + 5] ^= 0xFF; }
        p.set_damage(Some((0, 10, 64, 14)));
        assert_eq!(p.present(&c, &mut fb, 64, NATIVE, 0, 1.0, || 0), 4 * 64);
        assert_eq!(fb, c.px);
        assert_eq!(p.last_rows(), Some((10, 14)));
        // a dica vale para um quadro só: o seguinte volta a olhar tudo
        c.px[30 * 64] ^= 0xFF;
        assert_eq!(p.present(&c, &mut fb, 64, NATIVE, 0, 1.0, || 0), 64);
        assert_eq!(fb, c.px);
    }

    #[test]
    fn c2210_varias_faixas_de_dano_so_olham_as_linhas_delas() {
        let mut c = Canvas::new(64, 40);
        for (i, px) in c.px.iter_mut().enumerate() { *px = 0xFF00_0000 | (i as u32).wrapping_mul(2654435761) & 0xFF_FFFF; }
        let mut fb = vec![0u32; 64 * 40];
        let mut p = RowPresenter::new();
        p.present(&c, &mut fb, 64, NATIVE, 0, 1.0, || 0);
        for y in [2usize, 3, 30, 31] { c.px[y * 64 + 7] ^= 0xFF; }
        // uma linha fora das faixas também mudou: com a dica ela NÃO é olhada (o limite do canvas garante que não muda)
        c.px[20 * 64] ^= 0xFF;
        p.set_damage_rects(&[(0, 30, 64, 32), (0, 2, 64, 4)]);
        assert_eq!(p.present(&c, &mut fb, 64, NATIVE, 0, 1.0, || 0), 4 * 64);
        assert_eq!(p.last_rows(), Some((2, 32)));
        assert_ne!(fb[20 * 64], c.px[20 * 64]);
        p.set_damage_rects(&[]);
        assert_eq!(p.present(&c, &mut fb, 64, NATIVE, 0, 1.0, || 0), 64, "sem dica olha tudo");
        assert_eq!(fb, c.px);
    }

    #[test]
    fn row_presenter_writes_only_changed_rows_and_keeps_almost_no_memory() {
        let mut c = Canvas::new(1024, 768);
        for (i, px) in c.px.iter_mut().enumerate() { *px = 0xFF00_0000 | (i as u32).wrapping_mul(2654435761) & 0xFF_FFFF; }
        let mut fb = vec![0u32; 1024 * 768];
        let mut p = RowPresenter::new();
        assert_eq!(p.present(&c, &mut fb, 1024, NATIVE, 0, 1.0, || 0), 1024 * 768, "primeiro quadro vai inteiro");
        assert!(p.retained_bytes() < 64 * 1024, "guardou {} bytes", p.retained_bytes());
        assert_eq!(p.present(&c, &mut fb, 1024, NATIVE, 0, 1.0, || 0), 0);
        c.px[300 * 1024 + 17] ^= 0xFF;
        c.px[301 * 1024 + 900] ^= 0xFF;
        assert_eq!(p.present(&c, &mut fb, 1024, NATIVE, 0, 1.0, || 0), 2 * 1024, "so duas linhas");
        assert_eq!(fb, c.px);
        fb.fill(0); // alguem apagou o framebuffer por fora
        p.invalidate();
        assert_eq!(p.present(&c, &mut fb, 1024, NATIVE, 0, 1.0, || 0), 1024 * 768);
        assert_eq!(fb, c.px);
        assert_eq!(p.present(&c, &mut fb, 1024, NATIVE, 0, 0.5, || 0), 1024 * 768, "brilho mudou: tudo");
        assert_eq!(p.stats()[1].1, 5);
    }
}
