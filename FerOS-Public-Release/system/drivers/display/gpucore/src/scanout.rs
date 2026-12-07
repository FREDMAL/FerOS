//! C3.173 — troca de resolucao SEM modeset: o painel eDP continua na temporizacao nativa e so muda o que o pipe varre
//! (PIPESRC, plano 1 e escalador do pipe). E assim que notebooks oferecem resolucoes menores no painel interno: o i915
//! chama isso de "panel fitting". Sem apagar a tela, sem retreinar o enlace.
//!
//! Generaliza a `NativePlan` da C3.121/etapa 3: qualquer origem `w x h` <= painel, com o escalador ligado (esticando ou
//! mantendo a proporcao com barras) ou desligado (1:1 no tamanho nativo), e volta exata ao estado do firmware.
use crate::skl::*;
use crate::{pte_phys, Mmio, MmioW, BAR0_LEN, NATIVE_SURF};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Registradores de varredura como o firmware deixou (para voltar exatamente).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Baseline {
    pub plane_ctl: u32, pub stride: u32, pub pos: u32, pub size: u32, pub offset: u32, pub surf: u32,
    pub pipesrc: u32, pub ps_ctrl: u32, pub ps_pos: u32, pub ps_sz: u32,
}

impl Baseline {
    pub fn capture<M: Mmio + ?Sized>(m: &mut M) -> Baseline {
        Baseline {
            plane_ctl: m.rd(PLANE_CTL_1A), stride: m.rd(PLANE_STRIDE_1A), pos: m.rd(PLANE_POS_1A), size: m.rd(PLANE_SIZE_1A),
            offset: m.rd(PLANE_OFFSET_1A), surf: m.rd(PLANE_SURF_1A), pipesrc: m.rd(PIPESRC_A),
            ps_ctrl: m.rd(PS_CTRL_1A), ps_pos: m.rd(PS_WIN_POS_1A), ps_sz: m.rd(PS_WIN_SZ_1A),
        }
    }
    /// Tamanho do buffer do firmware (largura, altura).
    pub fn plane_wh(&self) -> (u32, u32) { ((self.size & 0xFFFF) + 1, (self.size >> 16) + 1) }
    pub fn surf_addr(&self) -> u32 { self.surf & 0xFFFF_F000 }
    /// Escritas que devolvem tudo ao firmware (SURF por ultimo: e ele que arma a troca no proximo vblank).
    pub fn writes(&self) -> Vec<(usize, u32)> {
        alloc::vec![
            (PIPESRC_A, self.pipesrc), (PS_CTRL_1A, self.ps_ctrl), (PS_WIN_POS_1A, self.ps_pos), (PS_WIN_SZ_1A, self.ps_sz),
            (PLANE_STRIDE_1A, self.stride), (PLANE_POS_1A, self.pos), (PLANE_SIZE_1A, self.size), (PLANE_OFFSET_1A, self.offset),
            (PLANE_SURF_1A, self.surf),
        ]
    }
}

/// Como encaixar uma origem de proporcao diferente da do painel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit { Stretch, KeepAspect }

/// Janela do escalador (x, y, largura, altura) no painel.
pub fn scaler_window(src: (u32, u32), panel: (u32, u32), fit: Fit) -> (u32, u32, u32, u32) {
    if fit == Fit::Stretch || src.0 as u64 * panel.1 as u64 == src.1 as u64 * panel.0 as u64 { return (0, 0, panel.0, panel.1); }
    // largura cheia ou altura cheia, a que couber; tamanhos pares e centralizado
    let (w, h) = if src.0 as u64 * panel.1 as u64 > src.1 as u64 * panel.0 as u64 {
        (panel.0, ((panel.0 as u64 * src.1 as u64 / src.0 as u64) as u32) & !1)
    } else {
        (((panel.1 as u64 * src.0 as u64 / src.1 as u64) as u32) & !1, panel.1)
    };
    ((panel.0 - w) / 2, (panel.1 - h) / 2, w, h)
}

/// Plano de varredura pronto para aplicar (puro: so listas de escrita).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanoutPlan {
    pub width: u32,
    pub height: u32,
    pub stride_bytes: u32,
    /// Deslocamento do buffer na abertura grafica (= endereco GGTT).
    pub surf: u32,
    pub bytes: u64,
    /// Janela do escalador (`None` = 1:1, escalador desligado).
    pub window: Option<(u32, u32, u32, u32)>,
    /// E o proprio estado do firmware (volta ao buffer do GRUB).
    pub is_baseline: bool,
    pub writes: Vec<(usize, u32)>,
}

/// Monta o plano para varrer uma origem `src` no painel `panel`. `window_bytes` = quanto da abertura o processo enxerga.
/// `m` precisa estar com o pipe rodando (confere GGTT, PSR e FBC agora).
pub fn plan<M: Mmio + ?Sized>(m: &mut M, base: &Baseline, panel: (u32, u32), window_bytes: u64, src: (u32, u32), fit: Fit) -> Result<ScanoutPlan, String> {
    let conf = m.rd(TRANSCONF_EDP);
    if conf == 0xFFFF_FFFF || conf & (TRANSCONF_ENABLE | TRANSCONF_STATE) != (TRANSCONF_ENABLE | TRANSCONF_STATE) { return Err("transcoder EDP desligado".into()); }
    if m.rd(PSR_CTL) & (1 << 31) != 0 || m.rd(PSR2_CTL) & (1 << 31) != 0 { return Err("PSR ligado".into()); }
    if m.rd(FBC_CTL) & (1 << 31) != 0 { return Err("FBC (compressao do framebuffer) ligado".into()); }
    let ctl = m.rd(PLANE_CTL_1A);
    if ctl & PLANE_CTL_ENABLE == 0 { return Err("plano 1 do pipe A desligado".into()); }
    if ctl & PLANE_CTL_FORMAT_MASK != PLANE_CTL_FORMAT_XRGB8888 { return Err(format!("formato do plano {} (so XRGB8888)", (ctl >> 24) & 0xF)); }
    if ctl & (PLANE_CTL_TILED_MASK | PLANE_CTL_ROTATE_MASK) != 0 { return Err("plano com tiling ou rotacao".into()); }
    let (pw, ph) = panel;
    let (w, h) = src;
    if !(640..=4096).contains(&pw) || !(480..=4096).contains(&ph) { return Err(format!("painel {pw}x{ph} fora do aceito")); }
    if w < 320 || h < 240 || w > pw || h > ph || w % 2 != 0 || h % 2 != 0 { return Err(format!("origem {w}x{h} invalida para o painel {pw}x{ph}")); }
    // volta ao buffer do firmware
    if (w, h) == base.plane_wh() && base.surf_addr() != NATIVE_SURF {
        let stride_bytes = (base.stride & 0x3FF) * 64;
        let window = if base.ps_ctrl & PS_SCALER_EN != 0 { Some((base.ps_pos >> 16, base.ps_pos & 0xFFFF, base.ps_sz >> 16, base.ps_sz & 0xFFFF)) } else { None };
        return Ok(ScanoutPlan { width: w, height: h, stride_bytes, surf: base.surf_addr(), bytes: stride_bytes as u64 * h as u64, window, is_baseline: true, writes: base.writes() });
    }
    let stride_bytes = (w * 4).div_ceil(64) * 64;
    let bytes = stride_bytes as u64 * h as u64;
    let end = NATIVE_SURF as u64 + bytes;
    if end > window_bytes { return Err(format!("janela da abertura de {} KiB e pequena (preciso de {} KiB)", window_bytes >> 10, end >> 10)); }
    let pages = end.div_ceil(4096);
    if pages * 8 + GTT_OFFSET as u64 > BAR0_LEN as u64 { return Err("GGTT fora do BAR0".into()); }
    let mut first = 0u64;
    for n in 0..pages {
        let off = GTT_OFFSET + n as usize * 8;
        let pte = (m.rd(off + 4) as u64) << 32 | m.rd(off) as u64;
        let Some(ph) = pte_phys(pte) else { return Err(format!("pagina GGTT {n} invalida ({pte:#x})")) };
        if n == 0 { first = ph; } else if ph != first + n * 4096 { return Err(format!("pagina GGTT {n} nao e contigua ({ph:#x})")); }
    }
    let win = if (w, h) == (pw, ph) { None } else { Some(scaler_window((w, h), (pw, ph), fit)) };
    let mut writes = alloc::vec![(PIPESRC_A, ((w - 1) << 16) | (h - 1))];
    match win {
        None => writes.extend([(PS_CTRL_1A, 0), (PS_WIN_POS_1A, 0), (PS_WIN_SZ_1A, 0)]),
        Some((x, y, ww, hh)) => {
            // mantem o modo/filtro do firmware se ele ja usava o escalador; senao: ligado, dinamico, pipe, filtro medio
            let ctrl = if base.ps_ctrl & PS_SCALER_EN != 0 { base.ps_ctrl } else { PS_SCALER_EN };
            writes.extend([(PS_CTRL_1A, ctrl), (PS_WIN_POS_1A, (x << 16) | y), (PS_WIN_SZ_1A, (ww << 16) | hh)]);
        }
    }
    writes.extend([(PLANE_STRIDE_1A, stride_bytes / 64), (PLANE_POS_1A, 0), (PLANE_SIZE_1A, ((h - 1) << 16) | (w - 1)), (PLANE_OFFSET_1A, 0), (PLANE_SURF_1A, NATIVE_SURF)]);
    Ok(ScanoutPlan { width: w, height: h, stride_bytes, surf: NATIVE_SURF, bytes, window: win, is_baseline: false, writes })
}

impl ScanoutPlan {
    pub fn apply<M: MmioW + ?Sized>(&self, m: &mut M) { for &(o, v) in &self.writes { m.wr(o, v); } }
    /// Releitura depois de um quadro: o hardware aceitou tudo.
    pub fn applied<M: Mmio + ?Sized>(&self, m: &mut M) -> bool {
        self.writes.iter().all(|&(o, v)| if o == PLANE_SURF_1A { m.rd(o) & 0xFFFF_F000 == v & 0xFFFF_F000 } else { m.rd(o) == v })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaler_window_letterboxes_and_pillarboxes() {
        assert_eq!(scaler_window((1500, 1000), (1800, 1200), Fit::KeepAspect), (0, 0, 1800, 1200), "mesma proporcao 3:2");
        assert_eq!(scaler_window((1280, 720), (1800, 1200), Fit::KeepAspect), (0, 94, 1800, 1012), "16:9 com barras em cima/baixo");
        assert_eq!(scaler_window((1024, 768), (1800, 1200), Fit::KeepAspect), (100, 0, 1600, 1200), "4:3 com barras nas laterais");
        assert_eq!(scaler_window((1024, 768), (1800, 1200), Fit::Stretch), (0, 0, 1800, 1200));
    }
}
