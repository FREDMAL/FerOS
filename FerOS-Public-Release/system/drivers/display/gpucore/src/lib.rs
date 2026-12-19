//! Leitura do motor de exibicao da Intel HD Graphics 615 (Gen9 / Kaby Lake-Y, Surface Go) — **somente leitura**.
//!
//! Este crate NAO escreve em nenhum registrador. Ele le o que o firmware (UEFI/GOP) deixou configurado — temporizacao do pipe,
//! plano de imagem, escalador do pipe, painel eDP, tabela GGTT — e descreve em texto, para que o proximo passo (escalador de hardware
//! e troca de modo) seja escrito sobre valores REAIS do aparelho, nao sobre suposicoes. Os enderecos vem do mapa de registradores
//! Gen9 publicado pela Intel/Linux (i915); o decodificador esta coberto por testes com um arquivo de registradores simulado, mas
//! so o aparelho confirma que o hardware responde assim.
#![no_std]
extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::{format, string::String, vec::Vec};

pub mod panel;
// C3.173: driver de exibicao completo (AUX/eDP, EDID, enlace, modeset Gen9, troca de resolucao)
pub mod hw;
pub mod aux;
pub mod dpcd;
pub mod timing;
pub mod edid;
pub mod link;
pub mod skl;
pub mod scanout;
pub mod modeset;
pub mod driver;
/// C3.177: plano de video NV12 por hardware (overlay).
pub mod overlay;
#[cfg(test)]
mod sim;
#[cfg(test)]
mod e2e;

/// Acesso de leitura ao BAR0 (GTTMMADR) da GPU: registradores nos primeiros 8 MiB, tabela GGTT nos 8 MiB seguintes.
pub trait Mmio {
    fn rd(&mut self, off: usize) -> u32;
}

/// Escrita nos registradores. Só o controle da luz de fundo usa (`Backlight`); o resto do crate continua somente leitura.
pub trait MmioW: Mmio {
    fn wr(&mut self, off: usize, v: u32);
}

pub const BAR0_LEN: usize = 16 * 1024 * 1024;
pub const GTT_OFFSET: usize = 8 * 1024 * 1024;

// ───── mapa de registradores (Gen9) ─────
const PIPE_STRIDE: usize = 0x1000;
const TRANS_BASE: usize = 0x6_0000; // HTOTAL..PIPESRC do transcoder/pipe A; B = +0x1000; C = +0x2000
const PIPECONF: usize = 0x7_0008;
const PIPEDSL: usize = 0x7_0000;
const PLANE_CTL_1: usize = 0x7_0180;
const PLANE_STRIDE_1: usize = 0x7_0188;
const PLANE_POS_1: usize = 0x7_018C;
const PLANE_SIZE_1: usize = 0x7_0190;
const PLANE_SURF_1: usize = 0x7_019C;
const PS_WIN_POS_1: usize = 0x6_8170; // escalador 1 do pipe A; cada pipe = +0x800
const PS_WIN_SZ_1: usize = 0x6_8174;
const PS_CTRL_1: usize = 0x6_8180;
const TRANS_DDI_FUNC_CTL: usize = 0x6_0400;
const DDI_BUF_CTL_A: usize = 0x6_4000;
const PP_STATUS: usize = 0xC_7200;
const PP_CONTROL: usize = 0xC_7204;
const PWR_WELL_CTL1: usize = 0x4_5400;
const PWR_WELL_CTL2: usize = 0x4_5404;
// Painel eDP no Gen9: o pipe A alimenta o transcoder **EDP** (temporizacao em 0x6F000, controle do pipe em 0x7F000), NAO o transcoder A.
const EDP_TRANS: usize = 0x6_F000; // HTOTAL, +4 HBLANK, +8 HSYNC, +C VTOTAL, +10 VBLANK, +14 VSYNC
const EDP_DDI_FUNC_CTL: usize = 0x6_F400;
const EDP_PIPECONF: usize = 0x7_F008;
const EDP_DATA_M1: usize = 0x6_F030;
const EDP_DATA_N1: usize = 0x6_F034;
const EDP_LINK_M1: usize = 0x6_F040;
const EDP_LINK_N1: usize = 0x6_F044;
const PSR_CTL: usize = 0x6_4800;
const PSR_STATUS: usize = 0x6_4840;
const PSR2_CTL: usize = 0x6_0900;
const DC_STATE_EN: usize = 0x4_5504;
/// Contador de quadros do pipe A (confirmado no Surface Go 1: 0x70040 conta; o 0x7F040 do transcoder EDP vale 0). A linha de varredura e o PIPEDSL (0x70000).
const PIPE_A_FRMCOUNT: usize = 0x7_0040;
/// Paginas da GGTT amostradas (para saber que memoria alem do framebuffer atual esta mapeada).
const GGTT_SAMPLES: [usize; 8] = [0x000, 0x100, 0x300, 0x400, 0x800, 0x1000, 0x2000, 0x4000];
const DP_TP_CTL_A: usize = 0x6_4040;
/// Compressao de framebuffer (FBC): enquanto ligada ela le a imagem antiga; a etapa 3 exige desligada.
const FBC_CTL: usize = 0x4_3208;
const PLANE_BUF_CFG_1: usize = 0x7_027C;
const PLANE_WM_1_0: usize = 0x7_0240;
const WM_LINETIME_A: usize = 0x4_5270;
const DPLL_CTRL1: usize = 0x6_C058;
const PP_ON_DELAYS: usize = 0xC_7208;
const PP_OFF_DELAYS: usize = 0xC_720C;
const PP_DIVISOR: usize = 0xC_7210;
// Luz de fundo: PWM do PCH (CTL1: bit 31 liga, bit 29 polaridade; CTL2: periodo 31:16, ciclo de trabalho 15:0) e o PWM da CPU (so ate Haswell).
pub const BLC_PWM_PCH_CTL1: usize = 0xC_8250;
pub const BLC_PWM_PCH_CTL2: usize = 0xC_8254;
const SOUTH_CHICKEN2: usize = 0xC_2004;
const BLC_PWM_CPU_CTL2: usize = 0x4_8250;
const BLC_PWM_CPU_CTL: usize = 0x4_8254;

/// Um pipe (A, B ou C) como o firmware o deixou.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pipe {
    pub name: char,
    /// PIPECONF bit 31 (habilitado) e bit 30 (estado: realmente rodando).
    pub enabled: bool,
    pub running: bool,
    pub conf: u32,
    /// Ativo e total da temporizacao horizontal/vertical (o que o painel recebe).
    pub h_active: u32,
    pub h_total: u32,
    pub v_active: u32,
    pub v_total: u32,
    /// Tamanho da imagem de origem do pipe (PIPESRC).
    pub src: (u32, u32),
    /// Os dados de temporizacao vieram do transcoder EDP (o pipe A alimenta o painel interno por ele).
    pub via_edp: bool,
    pub trans_ddi: u32,
    pub plane_ctl: u32,
    pub plane_on: bool,
    /// Bits 27:24 do PLANE_CTL (4 = XRGB 8888 em Gen9).
    pub plane_format: u32,
    /// Bits 12:10 do PLANE_CTL: 0 linear, 1 X-tiled, 4 Y-tiled, 5 Yf.
    pub plane_tiling: u32,
    pub plane_stride: u32,
    pub plane_pos: (u32, u32),
    pub plane_size: (u32, u32),
    /// Endereco da imagem NO GGTT (nao e endereco fisico).
    pub plane_surf: u32,
    /// Entrada da GGTT que cobre `plane_surf` e o endereco fisico que ela aponta (`None` se invalida/ilegivel).
    pub pte: Option<u64>,
    pub phys: Option<u64>,
    pub scaler_ctl: u32,
    pub scaler_on: bool,
    pub scaler_pos: (u32, u32),
    pub scaler_size: (u32, u32),
}

/// O transcoder EDP (o que leva a imagem ao painel interno) como o firmware o deixou.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edp {
    pub enabled: bool,
    pub running: bool,
    pub h_active: u32,
    pub h_total: u32,
    pub v_active: u32,
    pub v_total: u32,
    pub func_ctl: u32,
    /// TRANS_DDI_FUNC_CTL: modo (2 = DP SST), bits por cor e pistas do enlace.
    pub mode: u32,
    pub bpc: u32,
    pub lanes: u32,
    /// Taxa do enlace DP em Mb/s por pista (DPLL0), 0 se nao reconhecida.
    pub link_mbps: u32,
    /// Quadros contados pelo pipe nas duas leituras (para medir a taxa de atualizacao).
    pub frames: (u32, u32),
    pub scanline: (u32, u32),
    /// Pixel clock em kHz calculado de htotal*vtotal*taxa (0 se nao medido).
    pub refresh_milli_hz: u32,
    /// Taxa medida lendo o contador de quadros (0 se o contador nao andou).
    pub measured_milli_hz: u32,
    /// M/N de dados e do enlace (TU/pixel); com o clock de simbolo dao o pixel clock sem depender do contador.
    pub data_mn: (u32, u32),
    pub link_mn: (u32, u32),
    pub pclk_khz: u32,
    pub psr_ctl: u32,
    pub psr_status: u32,
    pub psr2_ctl: u32,
    pub dc_state: u32,
}

/// Luz de fundo do painel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Backlight {
    /// PWM do PCH ligado pelo firmware (CTL1 bit 31).
    pub pch_on: bool,
    pub pch_inverted: bool,
    pub period: u32,
    pub duty: u32,
    pub cpu_on: bool,
    pub cpu_period: u32,
    pub cpu_duty: u32,
    pub granularity8: bool,
}

impl Backlight {
    /// Dá para controlar por este caminho: PWM do PCH ligado e com periodo util.
    pub fn controllable(&self) -> bool { self.pch_on && self.period >= 16 }
    /// Brilho atual em 0..=1 (com polaridade invertida o ciclo de trabalho e o inverso).
    pub fn level(&self) -> f32 {
        if self.period == 0 { return 0.0; }
        let f = self.duty.min(self.period) as f32 / self.period as f32;
        if self.pch_inverted { 1.0 - f } else { f }
    }
    /// Ciclo de trabalho para um brilho 0..=1. Piso de ~8 % (a tela nunca apaga por engano) e teto = periodo.
    pub fn duty_for(&self, level: f32) -> u32 {
        let l = if level.is_finite() { level.clamp(0.0, 1.0) } else { 1.0 };
        let l = l.max(0.08);
        let f = if self.pch_inverted { 1.0 - l } else { l };
        ((f * self.period as f32 + 0.5) as u32).min(self.period)
    }

    /// Le o estado atual.
    pub fn read<M: Mmio + ?Sized>(m: &mut M) -> Backlight {
        let (c1, c2) = (m.rd(BLC_PWM_PCH_CTL1), m.rd(BLC_PWM_PCH_CTL2));
        let (k2, k1) = (m.rd(BLC_PWM_CPU_CTL2), m.rd(BLC_PWM_CPU_CTL));
        let sc = m.rd(SOUTH_CHICKEN2);
        let bad = |v: u32| v == 0xFFFF_FFFF;
        if bad(c1) || bad(c2) { return Backlight::default(); }
        Backlight {
            pch_on: c1 & (1 << 31) != 0, pch_inverted: c1 & (1 << 29) != 0, period: c2 >> 16, duty: c2 & 0xFFFF,
            cpu_on: !bad(k2) && k2 & (1 << 31) != 0, cpu_period: if bad(k1) { 0 } else { k1 >> 16 }, cpu_duty: if bad(k1) { 0 } else { k1 & 0xFFFF },
            granularity8: !bad(sc) && sc & (1 << 5) != 0,
        }
    }

    /// Ajusta o brilho (0..=1) mexendo SO no ciclo de trabalho do PCH. Confere pela leitura de volta; se a leitura nao bater, devolve o valor
    /// original e responde `Err`. Nao liga PWM desligado nem muda o periodo.
    pub fn set<M: MmioW + ?Sized>(&self, m: &mut M, level: f32) -> Result<u32, &'static str> {
        if !self.controllable() { return Err("PWM do PCH desligado ou sem periodo: a luz de fundo nao e controlada por aqui"); }
        let cur = m.rd(BLC_PWM_PCH_CTL2);
        if cur == 0xFFFF_FFFF { return Err("CTL2 ilegivel"); }
        if cur >> 16 != self.period { return Err("o periodo do PWM mudou desde a leitura inicial; nao escrevi"); }
        let duty = self.duty_for(level);
        m.wr(BLC_PWM_PCH_CTL2, (cur & 0xFFFF_0000) | duty);
        let back = m.rd(BLC_PWM_PCH_CTL2);
        if back & 0xFFFF != duty || back >> 16 != self.period {
            m.wr(BLC_PWM_PCH_CTL2, cur);
            return Err("a leitura de volta nao bateu com o que escrevi; restaurei o valor anterior");
        }
        Ok(duty)
    }

    /// Devolve o ciclo de trabalho que o firmware tinha deixado.
    pub fn restore<M: MmioW + ?Sized>(&self, m: &mut M) {
        let cur = m.rd(BLC_PWM_PCH_CTL2);
        if cur != 0xFFFF_FFFF && cur >> 16 == self.period { m.wr(BLC_PWM_PCH_CTL2, (cur & 0xFFFF_0000) | self.duty); }
    }
}

/// Mede a taxa de atualizacao do painel: le o contador de quadros do pipe EDP, espera `wait_ms` e le de novo.
/// Devolve (quadros, ms medidos) ou `None` se o contador nao andou (pipe parado ou registrador nao responde).
// ───── C3.121: plano de video por hardware (preflight, SOMENTE LEITURA) ─────
// Plano 2 do pipe A (um plano "universal" do Gen9). Enderecos do mapa Gen9 do i915; plano 1 = 0x70180.., plano 2 = +0x100.
const PLANE_CTL_2: usize = 0x7_0280;
const PLANE_STRIDE_2: usize = 0x7_0288;
const PLANE_POS_2: usize = 0x7_028C;
const PLANE_SIZE_2: usize = 0x7_0290;
const PLANE_SURF_2: usize = 0x7_029C;
const PLANE_BUF_CFG_2: usize = 0x7_037C;
const PLANE_NV12_BUF_CFG_2: usize = 0x7_0378;
const PLANE_WM_2_0: usize = 0x7_0340;
const PS_CTRL_2: usize = 0x6_8280; // escalador 2 do pipe A

/// O que o plano 2 do pipe A tem hoje, lido sem escrever nada. Serve para decidir, com valores do aparelho, se um plano de
/// video NV12 por hardware e viavel e o que falta programar (DDB, watermarks, escalador). O Fer NAO liga este plano.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OverlayPreflight {
    pub ctl: u32, pub stride: u32, pub pos: u32, pub size: u32, pub surf: u32,
    pub buf_cfg: u32, pub nv12_buf_cfg: u32, pub wm0: u32, pub ps1_ctrl: u32, pub ps2_ctrl: u32, pub plane1_buf_cfg: u32,
}

/// Blocos da DDB (buffer de dados da exibicao) de um `PLANE_BUF_CFG`: inicio nos bits 9:0, fim nos bits 25:16 (inclusivo).
/// `0` quando nao ha alocacao.
pub fn ddb_blocks(cfg: u32) -> u32 {
    let (start, end) = (cfg & 0x3FF, (cfg >> 16) & 0x3FF);
    if cfg == 0 || end < start { 0 } else { end - start + 1 }
}

pub fn overlay_preflight<M: Mmio + ?Sized>(m: &mut M) -> OverlayPreflight {
    OverlayPreflight {
        ctl: m.rd(PLANE_CTL_2), stride: m.rd(PLANE_STRIDE_2), pos: m.rd(PLANE_POS_2), size: m.rd(PLANE_SIZE_2), surf: m.rd(PLANE_SURF_2),
        buf_cfg: m.rd(PLANE_BUF_CFG_2), nv12_buf_cfg: m.rd(PLANE_NV12_BUF_CFG_2), wm0: m.rd(PLANE_WM_2_0),
        ps1_ctrl: m.rd(PS_CTRL_1), ps2_ctrl: m.rd(PS_CTRL_2), plane1_buf_cfg: m.rd(PLANE_BUF_CFG_1),
    }
}

impl OverlayPreflight {
    fn regs(&self) -> [u32; 11] { [self.ctl, self.stride, self.pos, self.size, self.surf, self.buf_cfg, self.nv12_buf_cfg, self.wm0, self.ps1_ctrl, self.ps2_ctrl, self.plane1_buf_cfg] }
    /// O que falta para um plano de video NV12 por hardware, do mais basico ao mais especifico. Vazio = os pre-requisitos
    /// lidos estao presentes (ainda assim ligar o plano e outra etapa, com escrita, verificacao e volta).
    pub fn missing(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.regs().iter().any(|&r| r == 0xFFFF_FFFF) { v.push("leituras 0xFFFFFFFF: bloco de exibicao sem energia"); return v; }
        if self.ctl & (1 << 31) != 0 { v.push("plano 2 ja esta ligado pelo firmware: nao e nosso para usar"); }
        if ddb_blocks(self.buf_cfg) == 0 { v.push("plano 2 sem blocos na DDB: e preciso redistribuir a DDB do pipe A (tirar do plano 1)"); }
        if ddb_blocks(self.nv12_buf_cfg) == 0 { v.push("sem alocacao NV12 (PLANE_NV12_BUF_CFG): NV12 no Gen9 usa duas alocacoes de DDB"); }
        if self.wm0 & (1 << 31) == 0 { v.push("watermark nivel 0 do plano 2 desligado: e preciso calcular os watermarks"); }
        if self.ps1_ctrl & (1 << 31) != 0 && self.ps2_ctrl & (1 << 31) != 0 { v.push("os dois escaladores do pipe A estao ocupados"); }
        v
    }
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.push(format!("plano de video por hardware (C3.121, SOMENTE LEITURA): plano 2 do pipe A ctl {:08x} ({}), surf {:08x}, stride {:08x}, pos {:08x}, size {:08x}",
            self.ctl, if self.ctl & (1 << 31) != 0 { "ligado" } else { "desligado" }, self.surf, self.stride, self.pos, self.size));
        out.push(format!("DDB: plano 1 {} blocos ({:08x}); plano 2 {} blocos ({:08x}); plano 2 NV12 {} blocos ({:08x}); WM0 plano 2 {:08x}",
            ddb_blocks(self.plane1_buf_cfg), self.plane1_buf_cfg, ddb_blocks(self.buf_cfg), self.buf_cfg, ddb_blocks(self.nv12_buf_cfg), self.nv12_buf_cfg, self.wm0));
        out.push(format!("escaladores do pipe A: 1 {} ({:08x}), 2 {} ({:08x})",
            if self.ps1_ctrl & (1 << 31) != 0 { "ocupado" } else { "livre" }, self.ps1_ctrl, if self.ps2_ctrl & (1 << 31) != 0 { "ocupado" } else { "livre" }, self.ps2_ctrl));
        let miss = self.missing();
        if miss.is_empty() { out.push("plano de video NV12: pre-requisitos lidos presentes; ligar exige etapa propria (escrita, conferencia, volta)".into()); }
        else { for m in miss { out.push(format!("plano de video NV12 ainda nao: {m}")); } }
        out.push("em uso agora: plano de video por SOFTWARE (YUV direto no framebuffer linear, sem canvas)".into());
        out
    }
}

pub fn measure_refresh<M: Mmio + ?Sized>(m: &mut M, mut wait_ms: impl FnMut(u32) -> u32) -> Option<(u32, u32)> {
    let a = m.rd(PIPE_A_FRMCOUNT);
    if a == 0xFFFF_FFFF { return None; }
    let ms = wait_ms(100);
    let b = m.rd(PIPE_A_FRMCOUNT);
    let frames = b.wrapping_sub(a) & 0x00FF_FFFF;
    if frames == 0 || ms == 0 { None } else { Some((frames, ms)) }
}

/// Espera o proximo quadro do pipe A (o contador anda no inicio de cada vblank). `now` devolve milissegundos. `false` se estourou o tempo
/// (contador parado ou ilegivel): quem chama deve desistir do vsync em vez de travar.
/// C22.9: o contador de quadros do pipe A agora (anda no começo de cada vblank). `0xFFFF_FFFF` = ilegível.
pub fn frame_count<M: Mmio + ?Sized>(m: &mut M) -> u32 { m.rd(PIPE_A_FRMCOUNT) }

/// C22.10: linha do feixe do pipe A agora (PIPEDSL: `0..ativas` visível, depois o vblank). Uma leitura de MMIO (~1 µs).
pub fn scanline<M: Mmio + ?Sized>(m: &mut M) -> Option<u32> {
    let v = m.rd(PIPEDSL);
    if v == 0xFFFF_FFFF { None } else { Some(v & 0x1FFF) }
}

/// C22.10: temporização vertical do transcoder EDP `(linhas ativas, total)`, para converter a linha do feixe em tempo.
pub fn v_timing<M: Mmio + ?Sized>(m: &mut M) -> Option<(u32, u32)> {
    let vt = m.rd(EDP_TRANS + 0xC);
    if vt == 0xFFFF_FFFF || vt == 0 { return None; }
    let (a, t) = ((vt & 0xFFFF) + 1, (vt >> 16) + 1);
    (a > 0 && t > a && t < 8192).then_some((a, t))
}

pub fn wait_frame<M: Mmio + ?Sized>(m: &mut M, timeout_ms: u32, mut now: impl FnMut() -> u32) -> bool {
    let a = m.rd(PIPE_A_FRMCOUNT);
    if a == 0xFFFF_FFFF { return false; }
    let t0 = now();
    loop {
        if m.rd(PIPE_A_FRMCOUNT) != a { return true; }
        if now().wrapping_sub(t0) >= timeout_ms { return false; }
    }
}

// ───── etapa 3: resolucao nativa sem o escalador ─────
/// Endereco GGTT (= deslocamento na abertura) do buffer nativo: logo acima dos 4 MiB, onde o GRUB deixou 3 MiB de 1024x768.
pub const NATIVE_SURF: u32 = 0x40_0000;

/// Plano de troca do plano 1 do pipe A para o buffer nativo (a imagem vai direto ao painel, escalador desligado).
/// Puro: so calcula listas de escrita; quem aplica (`NativePlan::apply`/`revert`) escolhe o instante (dentro do vblank).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativePlan {
    pub width: u32,
    pub height: u32,
    /// Bytes por linha do buffer (multiplo de 64, exigencia do PLANE_STRIDE linear).
    pub stride_bytes: u32,
    /// Deslocamento do buffer na abertura (= endereco GGTT).
    pub surf: u32,
    /// Bytes ocupados a partir de `surf`.
    pub bytes: u64,
    /// Registradores a escrever, em ordem; o PLANE_SURF (que arma a troca) e sempre o ultimo.
    pub writes: Vec<(usize, u32)>,
    /// Os valores originais, na mesma ordem (SURF por ultimo), para voltar.
    pub revert: Vec<(usize, u32)>,
}

fn raw_of(r: &Report, off: usize) -> Option<u32> { r.raw.iter().find(|x| x.1 == off).map(|x| x.2) }

impl NativePlan {
    /// Confere TUDO antes de propor qualquer escrita. `window` = bytes da abertura que o processo enxerga (campo do FbDesc).
    /// `r` deve vir de `probe(m, true)` recem-feito.
    pub fn plan<M: Mmio + ?Sized>(m: &mut M, r: &Report, window: u64, pick: impl FnOnce((u32, u32)) -> (u32, u32)) -> Result<NativePlan, String> {
        let e = &r.edp;
        if !e.enabled || !e.running { return Err("transcoder EDP desligado".into()); }
        if r.all_ones > 0 { return Err("leituras 0xFFFFFFFF: bloco de exibicao sem energia".into()); }
        let (pw, ph) = (e.h_active, e.v_active);
        let (w, h) = pick((pw, ph));
        let (w, h, pw, ph) = (w, h, pw, ph);
        if !(640..=4096).contains(&pw) || !(480..=4096).contains(&ph) { return Err(format!("painel {pw}x{ph} fora do aceito")); }
        if w < 320 || h < 240 || w > pw || h > ph || w % 2 != 0 || h % 2 != 0 { return Err(format!("origem {w}x{h} invalida para o painel {pw}x{ph}")); }
        let scaled = (w, h) != (pw, ph); // origem menor que o painel: o escalador do hardware continua ligado e estica sem barras
        if e.psr_ctl & 1 != 0 || e.psr2_ctl & (1 << 31) != 0 { return Err("PSR ligado".into()); }
        if r.fbc_ctl & (1 << 31) != 0 { return Err("FBC (compressao do framebuffer) ligado".into()); }
        let a = r.pipes.first().ok_or("sem pipe A")?;
        if !a.plane_on { return Err("plano 1 do pipe A desligado".into()); }
        if a.plane_format != 4 { return Err(format!("formato do plano {} (so XRGB8888)", a.plane_format)); }
        if a.plane_tiling != 0 { return Err("plano nao e linear".into()); }
        if a.plane_surf != 0 { return Err(format!("plano em {:#x}, esperado 0 (GRUB)", a.plane_surf)); }
        if !a.scaler_on { return Err("escalador desligado: nada a trocar (ja nativo?)".into()); }
        if a.scaler_size != (pw, ph) || a.scaler_pos != (0, 0) { return Err("escalador nao cobre o painel inteiro".into()); }
        if a.src == (w, h) && a.plane_size == (w, h) { return Err("ja esta em resolucao nativa".into()); }
        let stride_bytes = (w * 4).div_ceil(64) * 64;
        let bytes = stride_bytes as u64 * h as u64;
        let end = NATIVE_SURF as u64 + bytes;
        if end > window { return Err(format!("janela da abertura de {} KiB e pequena (preciso de {} KiB)", window >> 10, end >> 10)); }
        let (ctl_end, stride_units) = (end.div_ceil(4096), stride_bytes / 64);
        if ctl_end * 8 + GTT_OFFSET as u64 > BAR0_LEN as u64 { return Err("GGTT fora do BAR0".into()); }
        // GGTT: todas as paginas de 0 ate o fim do buffer validas e contiguas a partir da pagina 0 (que o plano ja escaneia).
        let mut base = 0u64;
        for n in 0..ctl_end {
            let off = GTT_OFFSET + n as usize * 8;
            let pte = (m.rd(off + 4) as u64) << 32 | m.rd(off) as u64;
            let Some(ph) = pte_phys(pte) else { return Err(format!("pagina GGTT {n} invalida ({pte:#x})")) };
            if n == 0 { base = ph; }
            else if ph != base + n * 4096 { return Err(format!("pagina GGTT {n} nao e contigua ({ph:#x})")); }
        }
        let g = |off| raw_of(r, off).ok_or_else(|| format!("registrador {off:#x} nao lido"));
        let mut orig = std_vec(&[(PLANE_STRIDE_1, g(PLANE_STRIDE_1)?), (PLANE_SIZE_1, g(PLANE_SIZE_1)?), (TRANS_BASE + 0x1C, g(TRANS_BASE + 0x1C)?)]);
        let mut writes = std_vec(&[(PLANE_STRIDE_1, stride_units), (PLANE_SIZE_1, ((h - 1) << 16) | (w - 1)), (TRANS_BASE + 0x1C, ((w - 1) << 16) | (h - 1))]);
        if !scaled {
            orig.extend([(PS_CTRL_1, g(PS_CTRL_1)?), (PS_WIN_POS_1, g(PS_WIN_POS_1)?), (PS_WIN_SZ_1, g(PS_WIN_SZ_1)?)]);
            writes.extend([(PS_CTRL_1, 0), (PS_WIN_POS_1, 0), (PS_WIN_SZ_1, 0)]);
        }
        orig.push((PLANE_SURF_1, g(PLANE_SURF_1)?));
        writes.push((PLANE_SURF_1, NATIVE_SURF));
        Ok(NativePlan { width: w, height: h, stride_bytes, surf: NATIVE_SURF, bytes, writes, revert: orig })
    }
    /// Aplica a lista de escrita (chame logo apos `wait_frame`, para cair dentro do mesmo quadro).
    pub fn apply<M: MmioW + ?Sized>(&self, m: &mut M) { for &(o, v) in &self.writes { m.wr(o, v); } }
    /// Volta ao estado original.
    pub fn revert<M: MmioW + ?Sized>(&self, m: &mut M) { for &(o, v) in &self.revert { m.wr(o, v); } }
    /// Releitura: os registradores de fato estao com os valores do plano (depois de um quadro).
    pub fn applied<M: Mmio + ?Sized>(&self, m: &mut M) -> bool {
        self.writes.iter().all(|&(o, v)| if o == PLANE_SURF_1 { m.rd(o) & 0xFFFF_F000 == v } else { m.rd(o) == v })
    }
    /// Desfeito: de volta aos valores originais.
    pub fn reverted<M: Mmio + ?Sized>(&self, m: &mut M) -> bool {
        self.revert.iter().all(|&(o, v)| if o == PLANE_SURF_1 { m.rd(o) & 0xFFFF_F000 == v & 0xFFFF_F000 } else { m.rd(o) == v })
    }
}

fn std_vec(a: &[(usize, u32)]) -> Vec<(usize, u32)> { a.to_vec() }

/// Tudo o que foi lido.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub ggtt_samples: Vec<(usize, u64)>,
    pub edp: Edp,
    pub backlight: Backlight,
    pub pp_on_delays: u32,
    pub pp_off_delays: u32,
    pub pp_divisor: u32,
    pub dp_tp_ctl: u32,
    pub fbc_ctl: u32,
    pub pipes: Vec<Pipe>,
    pub ddi_a_ctl: u32,
    pub pp_status: u32,
    pub pp_control: u32,
    pub pw1: u32,
    pub pw2: u32,
    /// Linha de varredura atual lida duas vezes (se mudar, o pipe esta mesmo exibindo).
    pub scanline: (u32, u32),
    /// Leituras cruas `(nome, deslocamento, valor)` para o arquivo de diagnostico.
    pub raw: Vec<(&'static str, usize, u32)>,
    /// Alguma leitura voltou 0xFFFFFFFF (bloco sem energia ou BAR errada).
    pub all_ones: u32,
}

fn xy(v: u32) -> (u32, u32) { (v & 0xFFFF, v >> 16) }

/// Decodifica uma entrada da GGTT Gen9: bit 0 = valida; endereco fisico = bits 31:12 + bits 10:4 como 38:32.
pub fn pte_phys(pte: u64) -> Option<u64> {
    if pte & 1 == 0 { return None; }
    Some((pte & 0xFFFF_F000) | ((pte & 0x7F0) << 28))
}

/// Le o estado de exibicao. `with_gtt`: tambem le a entrada da GGTT da primeira pagina de cada plano.
pub fn probe<M: Mmio + ?Sized>(m: &mut M, with_gtt: bool) -> Report {
    let mut r = Report::default();
    macro_rules! rd {
        ($name:expr, $off:expr) => {{
            let v = m.rd($off);
            if v == 0xFFFF_FFFF { r.all_ones += 1; }
            r.raw.push(($name, $off, v));
            v
        }};
    }
    // energia do bloco de exibicao primeiro: se estiver desligado, as leituras abaixo nao valem
    r.pw1 = rd!("PWR_WELL_CTL1", PWR_WELL_CTL1);
    r.pw2 = rd!("PWR_WELL_CTL2", PWR_WELL_CTL2);
    r.pp_status = rd!("PP_STATUS", PP_STATUS);
    r.pp_control = rd!("PP_CONTROL", PP_CONTROL);
    r.ddi_a_ctl = rd!("DDI_BUF_CTL_A", DDI_BUF_CTL_A);
    r.pp_on_delays = rd!("PP_ON_DELAYS", PP_ON_DELAYS);
    r.pp_off_delays = rd!("PP_OFF_DELAYS", PP_OFF_DELAYS);
    r.pp_divisor = rd!("PP_DIVISOR", PP_DIVISOR);
    r.dp_tp_ctl = rd!("DP_TP_CTL_A", DP_TP_CTL_A);
    r.fbc_ctl = rd!("FBC_CTL", FBC_CTL);
    rd!("PLANE_BUF_CFG_1", PLANE_BUF_CFG_1);
    rd!("PLANE_WM_1_0", PLANE_WM_1_0);
    rd!("PLANE_WM_1_1", PLANE_WM_1_0 + 4);
    rd!("WM_LINETIME_A", WM_LINETIME_A);
    {
        let conf = rd!("PIPECONF_EDP", EDP_PIPECONF);
        let ht = rd!("HTOTAL_EDP", EDP_TRANS);
        let vt = rd!("VTOTAL_EDP", EDP_TRANS + 0xC);
        let fc = rd!("TRANS_DDI_FUNC_CTL_EDP", EDP_DDI_FUNC_CTL);
        let dpll = rd!("DPLL_CTRL1", DPLL_CTRL1);
        let d1 = m.rd(PIPEDSL) & 0x1FFF;
        let (dm, dn) = (rd!("PIPE_DATA_M1_EDP", EDP_DATA_M1), rd!("PIPE_DATA_N1_EDP", EDP_DATA_N1));
        let (lm, ln) = (rd!("PIPE_LINK_M1_EDP", EDP_LINK_M1), rd!("PIPE_LINK_N1_EDP", EDP_LINK_N1));
        let psr_ctl = rd!("PSR_CTL", PSR_CTL);
        let psr_status = rd!("PSR_STATUS", PSR_STATUS);
        let psr2_ctl = rd!("PSR2_CTL", PSR2_CTL);
        let dc_state = rd!("DC_STATE_EN", DC_STATE_EN);
        let pa1 = rd!("FRMCOUNT_PIPE_A", PIPE_A_FRMCOUNT);
        let mut spin = 0u32;
        while spin < 4000 { spin += 1; }
        let d2 = m.rd(PIPEDSL) & 0x1FFF;
        let pa2 = m.rd(PIPE_A_FRMCOUNT);
        // DPLL0 e o do eDP: bits 3:1 = taxa (0 2700, 1 1350, 2 810, 3 1620, 4 1080, 5 2160 Mb/s por pista)
        let link_mbps = if dpll == 0xFFFF_FFFF { 0 } else { [5400, 2700, 1620, 3240, 2160, 4320].get(((dpll >> 1) & 7) as usize).copied().unwrap_or(0) };
        r.edp = Edp {
            enabled: conf & (1 << 31) != 0, running: conf & (1 << 30) != 0,
            h_active: (ht & 0xFFFF) + 1, h_total: (ht >> 16) + 1, v_active: (vt & 0xFFFF) + 1, v_total: (vt >> 16) + 1,
            func_ctl: fc, mode: (fc >> 24) & 7, bpc: [8, 10, 6, 12][((fc >> 20) & 3) as usize], lanes: ((fc >> 1) & 7) + 1, link_mbps,
            frames: (pa1, pa2), scanline: (d1, d2), refresh_milli_hz: 0, measured_milli_hz: 0,
            data_mn: (dm & 0xFF_FFFF, dn & 0xFF_FFFF), link_mn: (lm & 0xFF_FFFF, ln & 0xFF_FFFF), pclk_khz: 0,
            psr_ctl, psr_status, psr2_ctl, dc_state,
        };
        // pixel clock = clock de simbolo (taxa/10) * M/N do enlace; a taxa de atualizacao sai da temporizacao.
        if link_mbps != 0 && ln & 0xFF_FFFF != 0 && lm != 0xFFFF_FFFF && ln != 0xFFFF_FFFF {
            let sym_khz = link_mbps as u64 * 100; // Mb/s / 10 bits * 1000
            r.edp.pclk_khz = (sym_khz * (lm & 0xFF_FFFF) as u64 / (ln & 0xFF_FFFF) as u64) as u32;
            let total = r.edp.h_total as u64 * r.edp.v_total as u64;
            if total > 1 { r.edp.refresh_milli_hz = (r.edp.pclk_khz as u64 * 1_000_000 / total) as u32; }
        }
        r.backlight = Backlight::read(m);
        r.raw.push(("BLC_PWM_PCH_CTL1", BLC_PWM_PCH_CTL1, m.rd(BLC_PWM_PCH_CTL1)));
        r.raw.push(("BLC_PWM_PCH_CTL2", BLC_PWM_PCH_CTL2, m.rd(BLC_PWM_PCH_CTL2)));
        r.raw.push(("BLC_PWM_CPU_CTL2", BLC_PWM_CPU_CTL2, m.rd(BLC_PWM_CPU_CTL2)));
        r.raw.push(("BLC_PWM_CPU_CTL", BLC_PWM_CPU_CTL, m.rd(BLC_PWM_CPU_CTL)));
        r.raw.push(("SOUTH_CHICKEN2", SOUTH_CHICKEN2, m.rd(SOUTH_CHICKEN2)));
    }
    for (i, name) in ['A', 'B', 'C'].into_iter().enumerate() {
        let (tb, pb, sb) = (i * PIPE_STRIDE, i * PIPE_STRIDE, i * 0x800);
        let conf = rd!("PIPECONF", PIPECONF + pb);
        let htotal = rd!("HTOTAL", TRANS_BASE + tb);
        let vtotal = rd!("VTOTAL", TRANS_BASE + tb + 0xC);
        let src = rd!("PIPESRC", TRANS_BASE + tb + 0x1C);
        let trans_ddi = rd!("TRANS_DDI_FUNC_CTL", TRANS_DDI_FUNC_CTL + tb);
        let ctl = rd!("PLANE_CTL_1", PLANE_CTL_1 + pb);
        let stride = rd!("PLANE_STRIDE_1", PLANE_STRIDE_1 + pb);
        let pos = rd!("PLANE_POS_1", PLANE_POS_1 + pb);
        let size = rd!("PLANE_SIZE_1", PLANE_SIZE_1 + pb);
        let surf = rd!("PLANE_SURF_1", PLANE_SURF_1 + pb);
        let sctl = rd!("PS_CTRL_1", PS_CTRL_1 + sb);
        let spos = rd!("PS_WIN_POS_1", PS_WIN_POS_1 + sb);
        let ssz = rd!("PS_WIN_SZ_1", PS_WIN_SZ_1 + sb);
        let (ha, ht) = ((htotal & 0xFFFF) + 1, (htotal >> 16) + 1);
        let (va, vt) = ((vtotal & 0xFFFF) + 1, (vtotal >> 16) + 1);
        let mut p = Pipe {
            name, enabled: conf & (1 << 31) != 0, running: conf & (1 << 30) != 0, conf,
            h_active: ha, h_total: ht, v_active: va, v_total: vt,
            src: ((src >> 16) + 1, (src & 0xFFFF) + 1), trans_ddi,
            plane_ctl: ctl, plane_on: ctl & (1 << 31) != 0, plane_format: (ctl >> 24) & 0xF, plane_tiling: (ctl >> 10) & 7,
            plane_stride: stride & 0x3FF, plane_pos: xy(pos),
            plane_size: ((size & 0xFFFF) + 1, (size >> 16) + 1),
            plane_surf: surf & 0xFFFF_F000,
            scaler_ctl: sctl, scaler_on: sctl & (1 << 31) != 0, scaler_pos: (spos >> 16, spos & 0xFFFF), scaler_size: (ssz >> 16, ssz & 0xFFFF),
            ..Pipe::default()
        };
        if with_gtt && p.plane_on && p.plane_surf != 0 {
            let off = GTT_OFFSET + (p.plane_surf as usize >> 12) * 8;
            if off + 8 <= BAR0_LEN {
                let (lo, hi) = (m.rd(off) as u64, m.rd(off + 4) as u64);
                let pte = hi << 32 | lo;
                p.pte = Some(pte);
                p.phys = pte_phys(pte);
            }
        }
        r.pipes.push(p);
    }
    if r.edp.enabled && r.edp.h_active > 1 {
        if let Some(a) = r.pipes.first_mut() {
            if !a.enabled {
                a.enabled = true; a.running = r.edp.running; a.via_edp = true;
                a.h_active = r.edp.h_active; a.h_total = r.edp.h_total; a.v_active = r.edp.v_active; a.v_total = r.edp.v_total;
            }
        }
    }
    if with_gtt {
        for pg in GGTT_SAMPLES {
            let off = GTT_OFFSET + pg * 8;
            if off + 8 <= BAR0_LEN { let (lo, hi) = (m.rd(off) as u64, m.rd(off + 4) as u64); r.ggtt_samples.push((pg, hi << 32 | lo)); }
        }
    }
    let d1 = m.rd(PIPEDSL) & 0x1FFF;
    let mut spin = 0u32;
    while spin < 2000 { spin += 1; }
    r.scanline = (d1, m.rd(PIPEDSL) & 0x1FFF);
    r
}

impl Report {
    /// O pipe que esta ligado e com plano ativo (o que mostra a tela), se houver.
    pub fn active(&self) -> Option<&Pipe> { self.pipes.iter().find(|p| p.enabled && p.plane_on).or_else(|| self.pipes.iter().find(|p| p.enabled)) }

    /// Uma linha de resumo (Configuracoes e tela de bloqueio).
    pub fn summary(&self) -> String {
        if self.all_ones as usize >= self.raw.len() / 2 && !self.raw.is_empty() { return "registradores ilegiveis (tudo 0xFFFFFFFF): bloco de video sem energia ou BAR errada".into(); }
        if self.edp.enabled && self.edp.h_active > 1 {
            let e = &self.edp;
            let pipe = self.pipes.first();
            return format!("painel eDP (transcoder EDP): {}x{} (total {}x{}), {} pistas {} Mb/s, {} bpc{}{}; plano {}; luz de fundo {}",
                e.h_active, e.v_active, e.h_total, e.v_total, e.lanes, e.link_mbps, e.bpc,
                if e.refresh_milli_hz > 0 { format!(", ~{}.{:02} Hz (pixel clock {} kHz)", e.refresh_milli_hz / 1000, (e.refresh_milli_hz % 1000) / 10, e.pclk_khz) } else { String::new() },
                if e.frames.0 != e.frames.1 { " (contando quadros)" } else { "" },
                pipe.map_or("?".into(), |p| format!("{}x{} {}, escalador {}", p.plane_size.0, p.plane_size.1, if p.plane_on { "ligado" } else { "desligado" }, if p.scaler_on { "LIGADO" } else { "desligado" })),
                if self.backlight.controllable() { format!("PWM do PCH {}% (periodo {})", (self.backlight.level() * 100.0 + 0.5) as u32, self.backlight.period) } else { "sem PWM do PCH (DPCD/EC?)".into() });
        }
        match self.active() {
            Some(p) => format!("pipe {}: painel {}x{} (total {}x{}), plano {}x{} {}, escalador {}", p.name, p.h_active, p.v_active, p.h_total, p.v_total, p.plane_size.0, p.plane_size.1,
                if p.plane_on { if p.plane_tiling == 0 { "linear" } else { "com tiling" } } else { "desligado" }, if p.scaler_on { "LIGADO" } else { "desligado" }),
            None => "nenhum pipe de exibicao ligado".into(),
        }
    }

    /// Linhas para o arquivo de diagnostico. `fb`: (endereco fisico, largura, altura, pitch) do framebuffer que o GRUB entregou e
    /// `bar2`: base da abertura grafica (BAR2), para conferir se o plano varre exatamente o framebuffer do GRUB.
    pub fn lines(&self, fb: Option<(u64, u32, u32, u32)>, bar2: Option<u64>) -> Vec<String> {
        let mut out = Vec::new();
        out.push(format!("resumo: {}", self.summary()));
        out.push(format!("energia: PWR_WELL_CTL1 {:08x} CTL2 {:08x} | painel eDP: PP_STATUS {:08x} ({}), PP_CONTROL {:08x} | DDI_BUF_CTL_A {:08x} ({})",
            self.pw1, self.pw2, self.pp_status, if self.pp_status & (1 << 31) != 0 { "ligado" } else { "desligado" }, self.pp_control,
            self.ddi_a_ctl, if self.ddi_a_ctl & (1 << 31) != 0 { "ativo" } else { "inativo" }));
        let e = &self.edp;
        out.push(format!("transcoder EDP: PIPECONF {} {} | temporizacao ativa {}x{}, total {}x{} | TRANS_DDI_FUNC_CTL {:08x} (modo {}{}; {} bpc; {} pistas) | DP_TP_CTL_A {:08x} | taxa do enlace {} Mb/s/pista (DPLL0)",
            if e.enabled { "HABILITADO" } else { "desabilitado" }, if e.running { "rodando" } else { "parado" }, e.h_active, e.v_active, e.h_total, e.v_total,
            e.func_ctl, e.mode, if e.mode == 2 { " = DP SST" } else { "" }, e.bpc, e.lanes, self.dp_tp_ctl, e.link_mbps));
        out.push(format!("  quadros do pipe A (FRMCOUNT 0x70040) {} -> {}, varredura {} -> {}{}", e.frames.0, e.frames.1, e.scanline.0, e.scanline.1,
            if e.measured_milli_hz > 0 { format!(" | taxa MEDIDA {}.{:03} Hz", e.measured_milli_hz / 1000, e.measured_milli_hz % 1000) } else { " | taxa nao medida (a leitura rapida nao serve: o contador 0x70040 so anda a cada ~16 ms)".into() }));
        out.push(format!("  M/N dados {}/{} enlace {}/{} -> pixel clock {} kHz -> {}.{:03} Hz pela temporizacao | PSR_CTL {:08x} PSR_STATUS {:08x} PSR2_CTL {:08x} | DC_STATE_EN {:08x}",
            e.data_mn.0, e.data_mn.1, e.link_mn.0, e.link_mn.1, e.pclk_khz, e.refresh_milli_hz / 1000, e.refresh_milli_hz % 1000, e.psr_ctl, e.psr_status, e.psr2_ctl, e.dc_state));
        for (pg, pte) in &self.ggtt_samples {
            out.push(format!("  GGTT pagina {:#x} (endereco grafico {:#x}): PTE {:016x} {}", pg, pg << 12, pte, match pte_phys(*pte) { Some(ph) => format!("valida -> fisico {:#x}", ph), None => "invalida".into() }));
        }
        let b = &self.backlight;
        out.push(format!("luz de fundo: PWM do PCH {} (polaridade {}, periodo {}, ciclo {} = {}%, granularidade {}) | PWM da CPU {} (periodo {}, ciclo {}) | {}",
            if b.pch_on { "LIGADO" } else { "desligado" }, if b.pch_inverted { "invertida" } else { "normal" }, b.period, b.duty, (b.level() * 100.0 + 0.5) as u32,
            if b.granularity8 { "8" } else { "128" }, if b.cpu_on { "LIGADO" } else { "desligado" }, b.cpu_period, b.cpu_duty,
            if b.controllable() { "controlavel pelo PWM do PCH" } else { "NAO controlavel por aqui (provavelmente DPCD pelo canal AUX ou pelo EC)" }));
        out.push(format!("sequenciador do painel: PP_ON_DELAYS {:08x} PP_OFF_DELAYS {:08x} PP_DIVISOR {:08x}", self.pp_on_delays, self.pp_off_delays, self.pp_divisor));
        out.push(format!("linha de varredura (PIPEDSL) lida 2x: {} -> {} ({})", self.scanline.0, self.scanline.1, if self.scanline.0 != self.scanline.1 { "esta varrendo: o pipe exibe" } else { "parada ou leitura rapida demais" }));
        for p in &self.pipes {
            if p.via_edp { out.push(format!("pipe {} alimenta o painel pelo transcoder EDP (o PIPECONF/HTOTAL do transcoder A abaixo valem 0 por isso)", p.name)); }
            out.push(format!("pipe {}: {} {} | temporizacao ativa {}x{}, total {}x{} | PIPESRC {}x{} | TRANS_DDI {:08x} | conf {:08x}",
                p.name, if p.enabled { "HABILITADO" } else { "desabilitado" }, if p.running { "rodando" } else { "parado" },
                p.h_active, p.v_active, p.h_total, p.v_total, p.src.0, p.src.1, p.trans_ddi, p.conf));
            out.push(format!("  plano 1: {} formato {} tiling {} stride {} (x64 B = {} B/linha) pos {},{} tamanho {}x{} surf {:#x} ctl {:08x}",
                if p.plane_on { "LIGADO" } else { "desligado" }, p.plane_format, p.plane_tiling, p.plane_stride, p.plane_stride * 64, p.plane_pos.0, p.plane_pos.1, p.plane_size.0, p.plane_size.1, p.plane_surf, p.plane_ctl));
            out.push(format!("  escalador 1: {} pos {},{} tamanho {}x{} ctl {:08x}", if p.scaler_on { "LIGADO" } else { "desligado" }, p.scaler_pos.0, p.scaler_pos.1, p.scaler_size.0, p.scaler_size.1, p.scaler_ctl));
            if let Some(pte) = p.pte {
                out.push(format!("  GGTT[{:#x}] = {:#x} -> fisico {}", p.plane_surf, pte, p.phys.map_or("INVALIDA".into(), |a| format!("{:#x}", a))));
            }
            if p.plane_on {
                if let (Some((fa, fw, fh, fpitch)), Some(b2)) = (fb, bar2) {
                    let via_aperture = b2.wrapping_add(p.plane_surf as u64);
                    out.push(format!("  GRUB entregou o framebuffer em {:#x} ({}x{} pitch {}); BAR2 {:#x} + surf {:#x} = {:#x} -> {}",
                        fa, fw, fh, fpitch, b2, p.plane_surf, via_aperture,
                        if via_aperture == fa { "o plano varre EXATAMENTE o framebuffer do GRUB (confirmado)" } else { "NAO coincide: o framebuffer esta em outro lugar" }));
                    if p.plane_stride * 64 != fpitch && p.plane_tiling == 0 { out.push(format!("  aviso: stride do plano ({} B) != pitch do GRUB ({} B)", p.plane_stride * 64, fpitch)); }
                }
            }
        }
        out.push("registradores crus (nome @deslocamento = valor):".into());
        let mut line = String::new();
        for (n, o, v) in &self.raw {
            line.push_str(&format!(" {}@{:#x}={:08x};", n, o, v));
            if line.len() > 100 { out.push(core::mem::take(&mut line)); }
        }
        if !line.is_empty() { out.push(line); }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Arquivo de registradores simulado de um Surface Go 1: pipe A ligado, painel 1800x1200, plano linear XRGB8888, sem escalador.
    struct Fake { regs: HashMap<usize, u32>, scan: u32 }
    impl Mmio for Fake {
        fn rd(&mut self, off: usize) -> u32 {
            if off == PIPEDSL { self.scan += 37; return self.scan; }
            *self.regs.get(&off).unwrap_or(&0)
        }
    }
    fn surface() -> Fake {
        let mut r = HashMap::new();
        r.insert(PIPECONF, 0xC000_0000);
        r.insert(TRANS_BASE, (1999 << 16) | 1799);       // htotal: ativo 1800, total 2000
        r.insert(TRANS_BASE + 0xC, (1259 << 16) | 1199);  // vtotal: ativo 1200, total 1260
        r.insert(TRANS_BASE + 0x1C, (1799 << 16) | 1199); // PIPESRC 1800x1200
        r.insert(PLANE_CTL_1, (1 << 31) | (4 << 24));
        r.insert(PLANE_STRIDE_1, 113);                    // 7232 B/linha (1800 px * 4 B arredondado a 64 B)
        r.insert(PLANE_SIZE_1, (1199 << 16) | 1799);
        r.insert(PLANE_SURF_1, 0x0010_0000);
        r.insert(PP_STATUS, 1 << 31);
        r.insert(DDI_BUF_CTL_A, 1 << 31);
        // GGTT: pagina 0x100 -> fisico 0x7B80_0000, valida
        r.insert(GTT_OFFSET + 0x100 * 8, 0x7B80_0001);
        r.insert(GTT_OFFSET + 0x100 * 8 + 4, 0);
        Fake { regs: r, scan: 100 }
    }

    #[test]
    fn decodes_the_active_pipe_plane_and_gtt() {
        let mut m = surface();
        let r = probe(&mut m, true);
        let p = r.active().unwrap();
        assert_eq!((p.name, p.enabled, p.running), ('A', true, true));
        assert_eq!((p.h_active, p.h_total, p.v_active, p.v_total), (1800, 2000, 1200, 1260));
        assert_eq!(p.src, (1800, 1200));
        assert!(p.plane_on && p.plane_format == 4 && p.plane_tiling == 0);
        assert_eq!((p.plane_stride, p.plane_size, p.plane_surf), (113, (1800, 1200), 0x10_0000));
        assert_eq!(p.phys, Some(0x7B80_0000));
        assert!(!p.scaler_on);
        assert!(r.summary().contains("painel 1800x1200") && r.summary().contains("escalador desligado"), "{}", r.summary());
        assert_eq!(r.pipes.len(), 3);
        assert!(!r.pipes[1].enabled && !r.pipes[2].enabled);
        assert!(r.scanline.0 != r.scanline.1);
    }

    #[test]
    fn confirms_that_the_plane_scans_the_grub_framebuffer_through_the_aperture() {
        let mut m = surface();
        let r = probe(&mut m, true);
        let bar2 = 0xC000_0000u64;
        let ok = r.lines(Some((bar2 + 0x10_0000, 1800, 1200, 7232)), Some(bar2)).join("\n");
        assert!(ok.contains("EXATAMENTE o framebuffer do GRUB"), "{ok}");
        let bad = r.lines(Some((0xD000_0000, 1800, 1200, 7232)), Some(bar2)).join("\n");
        assert!(bad.contains("NAO coincide"), "{bad}");
        assert!(!ok.contains("aviso: stride"));
        let off = r.lines(Some((bar2 + 0x10_0000, 1800, 1200, 8192)), Some(bar2)).join("\n");
        assert!(off.contains("aviso: stride do plano (7232 B)"), "{off}");
    }

    #[test]
    fn unreadable_registers_are_reported_not_trusted() {
        struct Dead;
        impl Mmio for Dead { fn rd(&mut self, _: usize) -> u32 { 0xFFFF_FFFF } }
        let r = probe(&mut Dead, true);
        assert!(r.summary().contains("ilegiveis"), "{}", r.summary());
        assert!(r.all_ones > 20);
    }

    #[test]
    fn gtt_entries_decode_the_validity_bit_and_the_high_address_bits() {
        assert_eq!(pte_phys(0x7B80_0000), None, "bit 0 = invalida");
        assert_eq!(pte_phys(0x7B80_0001), Some(0x7B80_0000));
        assert_eq!(pte_phys(0x7B80_0011), Some(0x1_7B80_0000), "bits 10:4 sao 38:32 do endereco");
    }

    #[test]
    fn no_pipe_enabled_is_described_honestly() {
        struct Zero;
        impl Mmio for Zero { fn rd(&mut self, _: usize) -> u32 { 0 } }
        let r = probe(&mut Zero, false);
        assert_eq!(r.summary(), "nenhum pipe de exibicao ligado");
        assert!(r.lines(None, None).iter().any(|l| l.contains("registradores crus")));
    }

    // ---- transcoder EDP e luz de fundo ----
    struct Dev { regs: HashMap<usize, u32>, frm: u32, writes: std::vec::Vec<(usize, u32)>, ignore_writes: bool }
    impl Mmio for Dev {
        fn rd(&mut self, off: usize) -> u32 {
            if off == PIPE_A_FRMCOUNT { self.frm += 6; return self.frm; }
            *self.regs.get(&off).unwrap_or(&0)
        }
    }
    impl MmioW for Dev {
        fn wr(&mut self, off: usize, v: u32) {
            self.writes.push((off, v));
            if !self.ignore_writes { self.regs.insert(off, v); }
        }
    }
    #[test]
    fn c3121_overlay_preflight_only_reads_and_lists_what_is_missing() {
        let mut d = go1();
        d.regs.insert(PLANE_BUF_CFG_1, (891 << 16) | 0); // firmware deu a DDB inteira ao plano 1
        d.regs.insert(PS_CTRL_1, 1 << 31);               // escalador 1 ligado (1024x768 esticado no painel)
        let p = overlay_preflight(&mut d);
        assert!(d.writes.is_empty(), "preflight nao escreve");
        assert_eq!(ddb_blocks(p.plane1_buf_cfg), 892);
        let miss = p.missing();
        assert!(miss.iter().any(|m| m.contains("sem blocos na DDB")) && miss.iter().any(|m| m.contains("watermark")), "{miss:?}");
        assert!(!miss.iter().any(|m| m.contains("escaladores")), "escalador 2 livre");
        assert!(p.lines().iter().any(|l| l.contains("plano 2 do pipe A") && l.contains("desligado")));
        // tudo presente: nada falta (mas o Fer continua sem ligar o plano)
        d.regs.insert(PLANE_BUF_CFG_2, (999 << 16) | 892);
        d.regs.insert(PLANE_NV12_BUF_CFG_2, (1015 << 16) | 1000);
        d.regs.insert(PLANE_WM_2_0, 1 << 31 | 0x20);
        assert!(overlay_preflight(&mut d).missing().is_empty());
        // sem energia: so isso
        d.regs.insert(PLANE_CTL_2, 0xFFFF_FFFF);
        assert_eq!(overlay_preflight(&mut d).missing().len(), 1);
        assert_eq!(ddb_blocks(0), 0);
        assert_eq!(ddb_blocks((5 << 16) | 9), 0, "fim antes do inicio = invalido");
    }

    fn go1() -> Dev {
        let mut r = HashMap::new();
        r.insert(EDP_PIPECONF, 0xC000_0000);
        r.insert(EDP_TRANS, (1999 << 16) | 1799);
        r.insert(EDP_TRANS + 0xC, (1259 << 16) | 1199);
        r.insert(EDP_DDI_FUNC_CTL, (1 << 31) | (2 << 24) | (3 << 1)); // DP SST, 8 bpc, 4 pistas
        r.insert(DPLL_CTRL1, 0x0000_0000);
        r.insert(BLC_PWM_PCH_CTL1, 1 << 31);
        r.insert(BLC_PWM_PCH_CTL2, (1000 << 16) | 600);
        Dev { regs: r, frm: 10, writes: std::vec::Vec::new(), ignore_writes: false }
    }

    #[test]
    fn decodes_the_edp_transcoder_not_transcoder_a() {
        let mut m = go1();
        let r = probe(&mut m, false);
        let e = &r.edp;
        assert!(e.enabled && e.running);
        assert_eq!((e.h_active, e.h_total, e.v_active, e.v_total), (1800, 2000, 1200, 1260));
        assert_eq!((e.mode, e.bpc, e.lanes), (2, 8, 4));
        assert_eq!(e.link_mbps, 5400);
        assert!(e.frames.1 > e.frames.0, "o contador de quadros anda");
        assert!(r.summary().contains("1800x1200") && r.summary().contains("PWM do PCH 60%"), "{}", r.summary());
        let t = r.lines(None, None).join("\n");
        assert!(t.contains("transcoder EDP") && t.contains("luz de fundo") && t.contains("DP SST"), "{t}");
    }

    #[test]
    fn backlight_reads_and_maps_levels() {
        let mut m = go1();
        let b = Backlight::read(&mut m);
        assert!(b.controllable());
        assert_eq!((b.period, b.duty), (1000, 600));
        assert!((b.level() - 0.6).abs() < 1e-3);
        assert_eq!(b.duty_for(1.0), 1000);
        assert_eq!(b.duty_for(0.5), 500);
        assert_eq!(b.duty_for(0.0), 80, "piso de 8 %");
        assert_eq!(b.duty_for(f32::NAN), 1000);
        let inv = Backlight { pch_inverted: true, ..b };
        assert_eq!(inv.duty_for(1.0), 0);
        assert_eq!(inv.duty_for(0.0), 920);
    }

    #[test]
    fn backlight_set_writes_only_the_duty_and_restores() {
        let mut m = go1();
        let b = Backlight::read(&mut m);
        assert_eq!(b.set(&mut m, 0.25), Ok(250));
        assert_eq!(m.regs[&BLC_PWM_PCH_CTL2], (1000 << 16) | 250);
        assert_eq!(m.regs[&BLC_PWM_PCH_CTL1], 1 << 31, "CTL1 intocado");
        assert!(m.writes.iter().all(|w| w.0 == BLC_PWM_PCH_CTL2));
        b.restore(&mut m);
        assert_eq!(m.regs[&BLC_PWM_PCH_CTL2], (1000 << 16) | 600);
    }

    #[test]
    fn backlight_refuses_unsafe_cases() {
        // PWM desligado: nao escreve
        let mut m = go1();
        m.regs.insert(BLC_PWM_PCH_CTL1, 0);
        let b = Backlight::read(&mut m);
        assert!(!b.controllable());
        assert!(b.set(&mut m, 0.5).is_err());
        assert!(m.writes.is_empty());
        // periodo mudou
        let mut m = go1();
        let b = Backlight::read(&mut m);
        m.regs.insert(BLC_PWM_PCH_CTL2, (500 << 16) | 100);
        assert!(b.set(&mut m, 0.5).is_err());
        assert!(m.writes.is_empty());
        // leitura de volta nao bate: restaura
        let mut m = go1();
        let b = Backlight::read(&mut m);
        m.ignore_writes = true;
        assert!(b.set(&mut m, 0.5).is_err());
        assert_eq!(m.writes.len(), 2, "escreveu e restaurou");
        assert_eq!(m.writes[1].1, (1000 << 16) | 600);
        // BAR sem resposta (0xFFFFFFFF)
        let mut m = go1();
        m.regs.insert(BLC_PWM_PCH_CTL1, 0xFFFF_FFFF);
        assert!(!Backlight::read(&mut m).controllable());
    }

    #[test]
    fn refresh_is_measured_from_the_frame_counter() {
        let mut m = go1();
        let (f, ms) = measure_refresh(&mut m, |w| w).unwrap();
        assert_eq!((f, ms), (6, 100)); // fake: 6 quadros por leitura
        let mut stuck = go1();
        stuck.regs.insert(PIPE_A_FRMCOUNT, 5);
        struct S(Dev);
        impl Mmio for S { fn rd(&mut self, o: usize) -> u32 { *self.0.regs.get(&o).unwrap_or(&0) } }
        assert!(measure_refresh(&mut S(stuck), |w| w).is_none());
    }

    #[test]
    fn refresh_comes_from_link_mn_and_pipe_a_is_marked_as_fed_by_edp() {
        let mut m = go1();
        m.regs.insert(EDP_TRANS, (1959 << 16) | 1799);
        m.regs.insert(EDP_TRANS + 0xC, (1234 << 16) | 1199);
        m.regs.insert(DPLL_CTRL1, 0x545); // enlace 1620 Mb/s por pista
        m.regs.insert(EDP_LINK_M1, 8963);
        m.regs.insert(EDP_LINK_N1, 10000);
        m.regs.insert(GTT_OFFSET + 0x300 * 8, 0x8E30_0001);
        let r = probe(&mut m, true);
        assert_eq!(r.edp.link_mbps, 1620);
        assert_eq!(r.edp.pclk_khz, 145_200);
        assert!((59_900..60_100).contains(&r.edp.refresh_milli_hz), "{}", r.edp.refresh_milli_hz);
        assert!(r.pipes[0].via_edp && r.pipes[0].enabled && r.pipes[0].h_total == 1960);
        assert_eq!(r.ggtt_samples.len(), 8);
        assert!(r.ggtt_samples.iter().any(|&(pg, pte)| pg == 0x300 && pte_phys(pte).is_some()));
        let t = r.lines(None, None).join("\n");
        assert!(t.contains("145200 kHz") && t.contains("alimenta o painel pelo transcoder EDP") && t.contains("GGTT pagina 0x300"), "{t}");
        // sem M/N nao inventa taxa
        let r2 = probe(&mut go1(), false);
        assert_eq!(r2.edp.refresh_milli_hz, 0);
    }

    #[test]
    fn wait_frame_returns_on_a_new_frame_and_gives_up_on_a_stuck_counter() {
        let mut m = go1();
        let mut t = 0;
        assert!(wait_frame(&mut m, 40, || { t += 1; t }));
        struct S(std::collections::HashMap<usize, u32>);
        impl Mmio for S { fn rd(&mut self, o: usize) -> u32 { *self.0.get(&o).unwrap_or(&0) } }
        let mut stuck = S(std::collections::HashMap::new());
        stuck.0.insert(PIPE_A_FRMCOUNT, 1127);
        let mut t = 0;
        assert!(!wait_frame(&mut stuck, 40, || { t += 1; t }), "contador parado: desiste no tempo limite");
        assert!(t >= 40 && t < 100);
        stuck.0.insert(PIPE_A_FRMCOUNT, 0xFFFF_FFFF);
        assert!(!wait_frame(&mut stuck, 40, || 0), "ilegivel: desiste logo");
    }

    // ---- etapa 3: plano nativo ----
    fn native_go1() -> Dev {
        let mut m = go1();
        let r = &mut m.regs;
        r.insert(EDP_TRANS, (1959 << 16) | 1799);
        r.insert(EDP_TRANS + 0xC, (1234 << 16) | 1199);
        r.insert(PLANE_CTL_1, 0x8400_0000);
        r.insert(PLANE_STRIDE_1, 64);
        r.insert(PLANE_SIZE_1, 0x02ff_03ff);
        r.insert(PLANE_SURF_1, 0);
        r.insert(TRANS_BASE + 0x1C, 0x03ff_02ff);
        r.insert(PS_CTRL_1, 0x9080_0000);
        r.insert(PS_WIN_SZ_1, (1800 << 16) | 1200);
        for n in 0..3200usize {
            let phys = 0x8E00_0000u64 + n as u64 * 4096;
            r.insert(GTT_OFFSET + n * 8, ((phys & 0xFFFF_F000) | 1) as u32);
            r.insert(GTT_OFFSET + n * 8 + 4, (phys >> 32) as u32);
        }
        m
    }
    const WIN: u64 = 16 << 20;

    #[test]
    fn native_plan_for_the_surface_go_programs_what_the_notes_say() {
        let mut m = native_go1();
        let r = probe(&mut m, true);
        let p = NativePlan::plan(&mut m, &r, WIN, |p| p).unwrap();
        assert_eq!((p.width, p.height, p.stride_bytes, p.surf), (1800, 1200, 7232, 0x40_0000));
        assert_eq!(p.bytes, 7232 * 1200);
        assert_eq!(p.writes, std::vec![
            (PLANE_STRIDE_1, 113), (PLANE_SIZE_1, (1199 << 16) | 1799), (TRANS_BASE + 0x1C, 0x0707_04AF),
            (PS_CTRL_1, 0), (PS_WIN_POS_1, 0), (PS_WIN_SZ_1, 0), (PLANE_SURF_1, 0x40_0000)]);
        assert_eq!(p.writes.last().unwrap().0, PLANE_SURF_1, "SURF arma e vai por ultimo");
        assert_eq!(p.revert.last().unwrap(), &(PLANE_SURF_1, 0));
        assert_eq!(p.revert[0], (PLANE_STRIDE_1, 64));
        assert_eq!(p.revert[3], (PS_CTRL_1, 0x9080_0000));
        assert!(m.writes.is_empty(), "planejar nao escreve nada");
    }

    #[test]
    fn scaled_plan_keeps_the_hardware_scaler_and_only_shrinks_the_source() {
        let mut m = native_go1();
        let r = probe(&mut m, true);
        let p = NativePlan::plan(&mut m, &r, WIN, |_| (1224, 816)).unwrap();
        assert_eq!((p.width, p.height, p.stride_bytes), (1224, 816, 4928)); // 4896 B arredondado a 64
        assert_eq!(p.writes, std::vec![
            (PLANE_STRIDE_1, 77), (PLANE_SIZE_1, (815 << 16) | 1223), (TRANS_BASE + 0x1C, (1223 << 16) | 815), (PLANE_SURF_1, 0x40_0000)]);
        assert_eq!(p.revert, std::vec![(PLANE_STRIDE_1, 64), (PLANE_SIZE_1, 0x02ff_03ff), (TRANS_BASE + 0x1C, 0x03ff_02ff), (PLANE_SURF_1, 0)]);
        p.apply(&mut m);
        assert_eq!(m.regs[&PS_CTRL_1], 0x9080_0000, "escalador intacto");
        assert_eq!(m.regs[&PS_WIN_SZ_1], (1800 << 16) | 1200);
        assert!(p.applied(&mut m));
        p.revert(&mut m);
        assert!(p.reverted(&mut m));
        // origens absurdas sao recusadas
        let r = probe(&mut m, true);
        for bad in [(100, 100), (1801, 1200), (1224, 817), (1900, 1300)] {
            assert!(NativePlan::plan(&mut m, &r, WIN, |_| bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn native_plan_applies_verifies_and_reverts_exactly() {
        let mut m = native_go1();
        let before = m.regs.clone();
        let r = probe(&mut m, true);
        let p = NativePlan::plan(&mut m, &r, WIN, |p| p).unwrap();
        assert!(!p.applied(&mut m) && p.reverted(&mut m));
        p.apply(&mut m);
        assert!(p.applied(&mut m) && !p.reverted(&mut m));
        assert_eq!(m.regs[&PS_CTRL_1], 0);
        p.revert(&mut m);
        assert!(p.reverted(&mut m));
        for (o, v) in &before { if *o != PIPE_A_FRMCOUNT { assert_eq!(m.regs[o], *v, "{o:#x}"); } }
        let allowed = [PLANE_STRIDE_1, PLANE_SIZE_1, TRANS_BASE + 0x1C, PS_CTRL_1, PS_WIN_POS_1, PS_WIN_SZ_1, PLANE_SURF_1];
        assert!(m.writes.iter().all(|w| allowed.contains(&w.0)), "so escreve nos registradores do plano/escalador");
    }

    #[test]
    fn native_plan_refuses_every_unsafe_precondition() {
        let case = |f: &dyn Fn(&mut Dev), win: u64| {
            let mut m = native_go1();
            f(&mut m);
            let r = probe(&mut m, true);
            NativePlan::plan(&mut m, &r, win, |p| p).unwrap_err()
        };
        assert!(case(&|_| {}, 8 << 20).contains("janela"));
        assert!(case(&|m| { m.regs.insert(EDP_PIPECONF, 0); }, WIN).contains("EDP"));
        assert!(case(&|m| { m.regs.insert(PSR_CTL, 1); }, WIN).contains("PSR"));
        assert!(case(&|m| { m.regs.insert(FBC_CTL, 1 << 31); }, WIN).contains("FBC"));
        assert!(case(&|m| { m.regs.insert(PLANE_CTL_1, 0x0400_0000); }, WIN).contains("desligado"));
        assert!(case(&|m| { m.regs.insert(PLANE_CTL_1, 0x8100_0000); }, WIN).contains("formato"));
        assert!(case(&|m| { m.regs.insert(PLANE_CTL_1, 0x8400_0400); }, WIN).contains("linear"));
        assert!(case(&|m| { m.regs.insert(PLANE_SURF_1, 0x1000); }, WIN).contains("esperado 0"));
        assert!(case(&|m| { m.regs.insert(PS_CTRL_1, 0); }, WIN).contains("escalador"));
        assert!(case(&|m| { m.regs.insert(PS_WIN_SZ_1, (1000 << 16) | 700); }, WIN).contains("escalador"));
        assert!(case(&|m| { m.regs.remove(&(GTT_OFFSET + 0x500 * 8)); }, WIN).contains("invalida"));
        assert!(case(&|m| { m.regs.insert(GTT_OFFSET + 0x500 * 8, 0x9000_0001); }, WIN).contains("contigua"));
        assert!(case(&|m| { m.regs.remove(&(GTT_OFFSET + 3142 * 8)); }, WIN).contains("invalida"), "ate a ultima pagina do buffer");
        assert!(case(&|m| { m.regs.insert(PS_CTRL_1, 0x9080_0000); m.regs.insert(PLANE_SIZE_1, (1199 << 16) | 1799); m.regs.insert(TRANS_BASE + 0x1C, 0x0707_04AF); }, WIN).contains("nativa"));
    }
}
