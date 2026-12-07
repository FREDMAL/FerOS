//! C3.177 — **plano de vídeo NV12 por hardware** (overlay): o plano 2 do pipe A varre as superfícies NV12 do FerMedia
//! direto da memória, e o escalador do pipe põe o vídeo no retângulo do player. O processador não toca mais nos pixels
//! do vídeo: cada quadro novo é **uma escrita** (`PLANE_SURF`), trocada pelo hardware no vblank. É o "overlay" do BeOS.
//!
//! O que é preciso programar, na ordem do i915 (Gen9, KBL):
//! 1. **DDB** (buffer de dados da exibição): o plano 1 (a interface) fica com metade do que tinha; o plano 2 recebe dois
//!    pedaços, Y e UV (NV12 no Gen9 usa duas alocações: `PLANE_NV12_BUF_CFG` = Y, `PLANE_BUF_CFG` = UV). O plano 1
//!    encolhe primeiro (armado pelo próprio `PLANE_SURF`), e só no quadro seguinte o plano 2 usa o espaço liberado.
//! 2. **Watermarks**: o método simplificado que o driver já usa para o plano 1 (nível 0 com folga de linhas, os outros
//!    desligados: sem economia de energia da memória enquanto o vídeo está no plano, mas sem underrun). Os níveis do
//!    plano 1 que não cabem mais na alocação menor são desligados.
//! 3. **Escalador** livre do pipe A em modo NV12, preso ao plano 2, com a janela do player.
//! 4. **Plano 2**: NV12 linear, passo em 64 B, UV pelo `PLANE_AUX_DIST` (distância em 4 KiB), `PLANE_SURF` por último.
//!
//! Tudo é lista de escritas (puro, testado no simulador). Quem aplica (a GUI) escolhe o instante (logo depois de um
//! vblank), confere underrun nos quadros seguintes e, se houver, desfaz tudo exatamente como estava.
use crate::skl::*;
use crate::{ddb_blocks, Mmio};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub const PLANE_CTL_2A: usize = 0x7_0280;
pub const PLANE_STRIDE_2A: usize = 0x7_0288;
pub const PLANE_POS_2A: usize = 0x7_028C;
pub const PLANE_SIZE_2A: usize = 0x7_0290;
pub const PLANE_KEYMSK_2A: usize = 0x7_0298;
pub const PLANE_SURF_2A: usize = 0x7_029C;
pub const PLANE_OFFSET_2A: usize = 0x7_02A4;
pub const PLANE_AUX_DIST_2A: usize = 0x7_02C0;
pub const PLANE_AUX_OFFSET_2A: usize = 0x7_02C4;
pub const PLANE_WM_2A_0: usize = 0x7_0340;
pub const PLANE_WM_TRANS_2A: usize = 0x7_0368;
pub const PLANE_NV12_BUF_CFG_2A: usize = 0x7_0378;
pub const PLANE_BUF_CFG_2A: usize = 0x7_037C;
/// Escaladores do pipe A: 1 em 0x68180.., 2 em 0x68280.. (controle, janela, porta de energia).
pub const PS_CTRL: [usize; 2] = [0x6_8180, 0x6_8280];
pub const PS_WIN_POS: [usize; 2] = [0x6_8170, 0x6_8270];
pub const PS_WIN_SZ: [usize; 2] = [0x6_8174, 0x6_8274];
pub const PS_PWR_GATE: [usize; 2] = [0x6_8160, 0x6_8260];
/// Interrupções do pipe A no motor de exibição (Gen8+): status ao vivo e o registro que guarda o evento.
pub const DE_PIPE_ISR_A: usize = 0x4_4400;
pub const DE_PIPE_IIR_A: usize = 0x4_4408;
pub const PIPE_FIFO_UNDERRUN: u32 = 1 << 31;

const PLANE_CTL_FORMAT_NV12: u32 = 1 << 24;
/// Bits do plano 1 que o plano 2 copia: gama e CSC do pipe (a mesma cor da interface).
const PLANE_CTL_PIPE_GAMMA: u32 = 1 << 30;
const PLANE_CTL_PIPE_CSC: u32 = 1 << 23;
const PS_SCALER_MODE_NV12: u32 = 2 << 28;
/// `PS_PLANE_SEL(plano)`: (índice do plano + 1) << 25; o plano 2 é o índice 1.
const PS_PLANE_SEL_2: u32 = 2 << 25;

/// Superfície NV12 linear do FerMedia (o que o plano 2 lê).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Src { pub width: u32, pub height: u32, pub pitch: u32, pub uv_off: u32 }

/// Plano pronto: as escritas de cada fase e os valores de antes (para voltar).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
    pub scaler: usize,
    pub src: Src,
    pub dst: (u32, u32, u32, u32),
    /// Fase A: o plano 1 encolhe (DDB e watermarks), armado pelo `PLANE_SURF_1A`.
    pub shrink: Vec<(usize, u32)>,
    /// Fase B: escalador e plano 2 (sem o `PLANE_SURF_2A`, que vai com o primeiro quadro).
    pub enable: Vec<(usize, u32)>,
    /// Valores de antes de tudo o que é escrito.
    pub saved: Vec<(usize, u32)>,
    pub ctl: u32,
    pub log: Vec<String>,
}

fn even(v: u32) -> bool { v % 2 == 0 }

/// Monta o overlay para mostrar `src` no retângulo `dst` (coordenadas da origem do pipe = as do framebuffer).
pub fn plan<M: Mmio + ?Sized>(m: &mut M, src: Src, dst: (u32, u32, u32, u32)) -> Result<Overlay, String> {
    let conf = m.rd(TRANSCONF_EDP);
    if conf == 0xFFFF_FFFF || conf & (TRANSCONF_ENABLE | TRANSCONF_STATE) != (TRANSCONF_ENABLE | TRANSCONF_STATE) { return Err("transcoder EDP desligado".into()); }
    let ctl1 = m.rd(PLANE_CTL_1A);
    if ctl1 & PLANE_CTL_ENABLE == 0 { return Err("plano 1 desligado".into()); }
    if m.rd(PLANE_CTL_2A) & PLANE_CTL_ENABLE != 0 { return Err("plano 2 ja esta ligado (pelo firmware ou outro dono)".into()); }
    let ps = m.rd(PIPESRC_A);
    let (pw, ph) = ((ps >> 16) + 1, (ps & 0xFFFF) + 1);
    let (x, y, w, h) = dst;
    if w < 16 || h < 16 || x + w > pw || y + h > ph { return Err(format!("retangulo {w}x{h}+{x}+{y} fora do pipe {pw}x{ph}")); }
    if src.width < 64 || src.height < 64 || src.width > 4096 || src.height > 4096 || !even(src.width) || !even(src.height) { return Err(format!("origem {}x{} fora do que o plano NV12 aceita", src.width, src.height)); }
    if src.pitch % 64 != 0 || src.pitch < src.width || src.uv_off % 4096 != 0 || src.uv_off < src.pitch * src.height { return Err("superficie fora do formato de varredura (passo/UV)".into()); }
    // o escalador do Gen9 reduz menos de 3x
    if src.width >= 3 * w || src.height >= 3 * h { return Err("reducao de 3x ou mais".into()); }
    let scaler = (0..2).rev().find(|&i| m.rd(PS_CTRL[i]) & PS_SCALER_EN == 0).ok_or_else(|| String::from("os dois escaladores do pipe A estao ocupados"))?;
    // DDB: metade do plano 1 fica com ele; do resto, 2/3 para o Y e 1/3 para o UV
    let p1 = m.rd(PLANE_BUF_CFG_1A);
    let total = ddb_blocks(p1);
    if total < 240 { return Err(format!("o plano 1 tem so {total} blocos de DDB")); }
    let s = p1 & 0x3FF;
    let e = (p1 >> 16) & 0x3FF;
    let p1_end = s + total / 2 - 1;
    let y_end = p1_end + (total - total / 2) * 2 / 3;
    let (y_cfg, uv_cfg) = ((y_end << 16) | (p1_end + 1), (e << 16) | (y_end + 1));
    let (p1_blocks, y_blocks, uv_blocks) = (p1_end - s + 1, ddb_blocks(y_cfg), ddb_blocks(uv_cfg));
    // watermarks do plano 1: niveis que nao cabem mais saem; o nivel 0 sempre vale
    let mut shrink = Vec::new();
    let mut saved = Vec::new();
    let stride1 = (m.rd(PLANE_STRIDE_1A) & 0x3FF) * 64;
    for lvl in 0..8 {
        let r = PLANE_WM_1A_0 + 4 * lvl;
        let v = m.rd(r);
        saved.push((r, v));
        let fits = v & PLANE_WM_EN != 0 && (v & 0x3FF) < p1_blocks;
        let nv = if fits { v } else if lvl == 0 {
            let bpl = stride1.max(64).div_ceil(512);
            PLANE_WM_EN | (4 << 14) | (bpl * 4 + 1).min(p1_blocks - 1)
        } else { 0 };
        shrink.push((r, nv));
    }
    let t1 = m.rd(PLANE_WM_TRANS_1A);
    saved.push((PLANE_WM_TRANS_1A, t1));
    shrink.push((PLANE_WM_TRANS_1A, if t1 & PLANE_WM_EN != 0 && (t1 & 0x3FF) < p1_blocks { t1 } else { 0 }));
    saved.push((PLANE_BUF_CFG_1A, p1));
    shrink.push((PLANE_BUF_CFG_1A, (p1_end << 16) | s));
    let surf1 = m.rd(PLANE_SURF_1A);
    saved.push((PLANE_SURF_1A, surf1));
    shrink.push((PLANE_SURF_1A, surf1)); // arma a DDB/WM nova do plano 1 no proximo vblank
    // plano 2: watermark nivel 0 com 8 linhas (a reducao le mais linhas da origem por linha da tela)
    let bpl2 = src.width.div_ceil(512).max(1);
    let wm0 = PLANE_WM_EN | (8 << 14) | (bpl2 * 8 + 1).min(y_blocks.min(uv_blocks) - 1);
    let ctl = (ctl1 & (PLANE_CTL_PIPE_GAMMA | PLANE_CTL_PIPE_CSC)) | PLANE_CTL_ENABLE | PLANE_CTL_FORMAT_NV12;
    let mut enable = alloc::vec![
        (PS_CTRL[scaler], PS_SCALER_EN | PS_SCALER_MODE_NV12 | PS_PLANE_SEL_2),
        (PS_PWR_GATE[scaler], 0),
        (PS_WIN_POS[scaler], (x << 16) | y),
        (PS_WIN_SZ[scaler], (w << 16) | h),
        (PLANE_WM_2A_0, wm0),
    ];
    for lvl in 1..8 { enable.push((PLANE_WM_2A_0 + 4 * lvl, 0)); }
    enable.extend([
        (PLANE_WM_TRANS_2A, 0),
        (PLANE_NV12_BUF_CFG_2A, y_cfg),
        (PLANE_BUF_CFG_2A, uv_cfg),
        (PLANE_STRIDE_2A, src.pitch / 64),
        (PLANE_POS_2A, 0),
        (PLANE_SIZE_2A, ((src.height - 1) << 16) | (src.width - 1)),
        (PLANE_OFFSET_2A, 0),
        (PLANE_AUX_DIST_2A, src.uv_off | (src.pitch / 64)),
        (PLANE_AUX_OFFSET_2A, 0),
        (PLANE_KEYMSK_2A, 0),
        (PLANE_CTL_2A, ctl),
    ]);
    for &(r, _) in &enable { saved.push((r, m.rd(r))); }
    saved.push((PLANE_SURF_2A, m.rd(PLANE_SURF_2A)));
    let log = alloc::vec![
        format!("overlay: escalador {} do pipe A, origem {}x{} (passo {}, UV em {:#x}) -> {}x{}+{}+{} no pipe {}x{}", scaler + 1, src.width, src.height, src.pitch, src.uv_off, w, h, x, y, pw, ph),
        format!("overlay: DDB plano 1 {} -> {} blocos; plano 2 Y {} blocos, UV {} blocos; WM0 plano 2 {:08x}", total, p1_blocks, y_blocks, uv_blocks, wm0),
    ];
    Ok(Overlay { scaler, src, dst, shrink, enable, saved, ctl, log })
}

impl Overlay {
    /// O quadro que o plano mostra: uma escrita (o hardware troca no vblank).
    pub fn flip(&self, surf: u32) -> [(usize, u32); 1] { [(PLANE_SURF_2A, surf & 0xFFFF_F000)] }
    /// O retângulo do player mudou: só a janela do escalador (armada de novo pelo `PLANE_SURF_2A`).
    pub fn move_to(&mut self, dst: (u32, u32, u32, u32), surf: u32) -> Vec<(usize, u32)> {
        self.dst = dst;
        let (x, y, w, h) = dst;
        alloc::vec![(PS_WIN_POS[self.scaler], (x << 16) | y), (PS_WIN_SZ[self.scaler], (w << 16) | h), (PLANE_SURF_2A, surf & 0xFFFF_F000)]
    }
    /// Cabe a mesma configuração para esta origem e este retângulo (só mexer na janela)?
    pub fn compatible(&self, src: Src, dst: (u32, u32, u32, u32)) -> bool {
        src == self.src && dst.2 >= 16 && dst.3 >= 16 && src.width < 3 * dst.2 && src.height < 3 * dst.3
    }
    /// Desligar, fase 1: plano 2 e escalador desligados (armado pelo `PLANE_SURF_2A`).
    pub fn disable(&self) -> Vec<(usize, u32)> {
        let s2 = self.saved_of(PLANE_SURF_2A).unwrap_or(0);
        alloc::vec![(PLANE_CTL_2A, 0), (PS_CTRL[self.scaler], 0), (PS_WIN_POS[self.scaler], 0), (PS_WIN_SZ[self.scaler], 0), (PLANE_SURF_2A, s2)]
    }
    /// Desligar, fase 2 (no quadro seguinte): tudo como estava, com o plano 1 de volta à DDB inteira.
    pub fn restore(&self) -> Vec<(usize, u32)> {
        let mut v: Vec<(usize, u32)> = self.saved.iter().copied().filter(|&(r, _)| r != PLANE_SURF_1A && r != PLANE_SURF_2A && r != PLANE_CTL_2A && !PS_CTRL.contains(&r)).collect();
        if let Some(s) = self.saved_of(PLANE_SURF_2A) { v.push((PLANE_SURF_2A, s)); }
        if let Some(s) = self.saved_of(PLANE_SURF_1A) { v.push((PLANE_SURF_1A, s)); }
        v
    }
    fn saved_of(&self, r: usize) -> Option<u32> { self.saved.iter().find(|x| x.0 == r).map(|x| x.1) }
}

/// Houve underrun no pipe A desde a última limpeza? (lê o registro de eventos e o status ao vivo)
pub fn underrun<M: Mmio + ?Sized>(m: &mut M) -> bool { (m.rd(DE_PIPE_IIR_A) | m.rd(DE_PIPE_ISR_A)) & PIPE_FIFO_UNDERRUN != 0 }
/// Escrita que limpa o evento de underrun (escrever 1 limpa).
pub const CLEAR_UNDERRUN: (usize, u32) = (DE_PIPE_IIR_A, PIPE_FIFO_UNDERRUN);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Sim;
    use crate::MmioW;

    fn sim() -> Sim {
        let mut s = Sim::blank();
        for (r, v) in [
            (TRANSCONF_EDP, TRANSCONF_ENABLE | TRANSCONF_STATE), (PLANE_CTL_1A, PLANE_CTL_ENABLE | PLANE_CTL_FORMAT_XRGB8888 | (1 << 30) | (1 << 23)),
            (PIPESRC_A, ((1800 - 1) << 16) | (1200 - 1)), (PLANE_BUF_CFG_1A, (863 << 16) | 0), (PLANE_STRIDE_1A, 7232 / 64),
            (PLANE_WM_1A_0, PLANE_WM_EN | (2 << 14) | 40), (PLANE_WM_1A_0 + 4, PLANE_WM_EN | (4 << 14) | 300), (PLANE_WM_1A_0 + 28, PLANE_WM_EN | (25 << 14) | 700),
            (PLANE_SURF_1A, 0x40_0000), (PS_CTRL[0], PS_SCALER_EN), (PLANE_SURF_2A, 0x1234_5000),
        ] { s.regs.insert(r, v); }
        s
    }
    const SRC: Src = Src { width: 1920, height: 1080, pitch: 1920, uv_off: 1920 * 1080 / 4096 * 4096 + 4096 };

    #[test]
    fn plan_splits_ddb_without_overlap_keeps_valid_watermarks_and_restores_exactly() {
        let mut s = sim();
        let before = s.regs.clone();
        let o = plan(&mut s, SRC, (0, 94, 1800, 1012)).unwrap();
        assert_eq!(o.scaler, 1, "o escalador 1 esta ocupado (panel fitter): usa o 2");
        let get = |v: &[(usize, u32)], r: usize| v.iter().find(|x| x.0 == r).unwrap().1;
        let (p1, y, uv) = (get(&o.shrink, PLANE_BUF_CFG_1A), get(&o.enable, PLANE_NV12_BUF_CFG_2A), get(&o.enable, PLANE_BUF_CFG_2A));
        let range = |c: u32| (c & 0x3FF, (c >> 16) & 0x3FF);
        assert_eq!(range(p1).0, 0);
        assert_eq!(range(y).0, range(p1).1 + 1, "Y logo depois do plano 1");
        assert_eq!(range(uv).0, range(y).1 + 1, "UV logo depois do Y");
        assert_eq!(range(uv).1, 863, "termina onde o plano 1 terminava (cursor intacto)");
        assert_eq!(ddb_blocks(p1) + ddb_blocks(y) + ddb_blocks(uv), 864);
        // niveis do plano 1 que nao cabem saem; o nivel 0 continua
        assert_eq!(get(&o.shrink, PLANE_WM_1A_0), PLANE_WM_EN | (2 << 14) | 40);
        assert_eq!(get(&o.shrink, PLANE_WM_1A_0 + 4), PLANE_WM_EN | (4 << 14) | 300, "300 < 432 blocos: fica");
        assert_eq!(get(&o.shrink, PLANE_WM_1A_0 + 28), 0, "700 blocos nao cabem em 432");
        assert_eq!(o.shrink.last(), Some(&(PLANE_SURF_1A, 0x40_0000)), "o PLANE_SURF arma a troca, por ultimo");
        let wm0 = get(&o.enable, PLANE_WM_2A_0);
        assert!(wm0 & PLANE_WM_EN != 0 && (wm0 & 0x3FF) < ddb_blocks(uv).min(ddb_blocks(y)));
        assert_eq!(o.enable.last().unwrap().0, PLANE_CTL_2A);
        assert_eq!(get(&o.enable, PLANE_CTL_2A), PLANE_CTL_ENABLE | PLANE_CTL_FORMAT_NV12 | (1 << 30) | (1 << 23));
        assert_eq!(get(&o.enable, PLANE_AUX_DIST_2A), SRC.uv_off | 30);
        assert_eq!(get(&o.enable, PS_CTRL[1]), PS_SCALER_EN | PS_SCALER_MODE_NV12 | PS_PLANE_SEL_2);
        // aplica, troca quadros, muda o retangulo, desliga e volta: tudo exatamente como antes
        for &(r, v) in o.shrink.iter().chain(&o.enable) { s.wr(r, v); }
        for &(r, v) in &o.flip(0x8000_0000) { s.wr(r, v); }
        assert_eq!(s.regs[&PLANE_SURF_2A], 0x8000_0000);
        let mut o2 = o.clone();
        for (r, v) in o2.move_to((100, 100, 1280, 720), 0x8040_0000) { s.wr(r, v); }
        for (r, v) in o.disable() { s.wr(r, v); }
        assert_eq!(s.regs[&PLANE_CTL_2A], 0);
        for (r, v) in o.restore() { s.wr(r, v); }
        for (r, v) in before { assert_eq!(s.regs.get(&r).copied().unwrap_or(0), v, "{r:#x} voltou"); }
        assert_eq!(s.regs.get(&PS_CTRL[1]).copied().unwrap_or(0), 0);
        assert_eq!(s.regs.get(&PLANE_BUF_CFG_2A).copied().unwrap_or(0), 0);
    }

    #[test]
    fn refuses_what_the_hardware_cannot_do() {
        let mut s = sim();
        assert!(plan(&mut s, SRC, (0, 0, 600, 300)).is_err(), "reducao de 3x");
        assert!(plan(&mut s, Src { uv_off: 1920 * 1080, ..SRC }, (0, 0, 1800, 1012)).is_err(), "UV fora de 4 KiB");
        assert!(plan(&mut s, SRC, (0, 300, 1800, 1012)).is_err(), "passa da tela");
        s.regs.insert(PS_CTRL[1], PS_SCALER_EN);
        assert!(plan(&mut s, SRC, (0, 94, 1800, 1012)).is_err(), "sem escalador livre");
        s.regs.insert(PS_CTRL[1], 0);
        s.regs.insert(PLANE_CTL_2A, PLANE_CTL_ENABLE);
        assert!(plan(&mut s, SRC, (0, 94, 1800, 1012)).is_err(), "plano 2 ja ocupado");
        s.regs.insert(PLANE_CTL_2A, 0);
        s.regs.insert(PLANE_BUF_CFG_1A, (100 << 16) | 0);
        assert!(plan(&mut s, SRC, (0, 94, 1800, 1012)).is_err(), "DDB pequena demais para dividir");
        s.regs.insert(DE_PIPE_IIR_A, PIPE_FIFO_UNDERRUN);
        assert!(underrun(&mut s));
    }
}
