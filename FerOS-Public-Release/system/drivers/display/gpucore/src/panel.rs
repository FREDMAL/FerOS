//! C3.127: **apagar a luz de fundo** do painel eDP quando a tela é bloqueada/apagada, e acender de novo ao acordar.
//!
//! Antes, "tela apagada" era só preto por software: o painel e a luz continuavam acesos (o LED de fundo aparecia no
//! escuro e gastava bateria). Há três jeitos de a luz ser comandada num Gen9, e o firmware de cada aparelho usa um
//! ou mais; desligamos todos os que estiverem ligados, na ordem do i915, e guardamos os valores para voltar:
//!
//! 1. **`PP_CONTROL.EDP_BLC_ENABLE`** (bit 2, 0xC7204): o sinal BKLT_EN que o PCH manda ao painel;
//! 2. **PWM do PCH** (`BLC_PWM_PCH_CTL1/2`): ciclo de trabalho 0 e PWM desligado;
//! 3. **DPCD 0x720 bit 0** (`EDP_DISPLAY_CONTROL.BACKLIGHT_ENABLE`) pelo canal AUX do eDP, quando o painel anuncia em
//!    DPCD 0x701 que liga a luz por AUX (painéis com luz própria, como o "DPCD/EC" do diagnóstico).
//!
//! O painel em si (energia, enlace eDP, pipe) **continua ligado**: desligar a energia do painel exigiria treinar o enlace
//! eDP de novo ao acordar, e o Fer ainda não faz isso (a tela poderia não voltar). Com a luz apagada não se vê nada e o
//! grosso do consumo da tela some.
use crate::{MmioW, BLC_PWM_PCH_CTL1, BLC_PWM_PCH_CTL2};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub const PP_STATUS: usize = 0xC_7200;
pub const PP_CONTROL: usize = 0xC_7204;
pub const EDP_BLC_ENABLE: u32 = 1 << 2;
/// Chave de escrita do PP_CONTROL (bits 31:16) que o i915 usa fora do Broxton.
pub const PANEL_UNLOCK_REGS: u32 = 0xABCD << 16;
pub const BLM_PCH_PWM_ENABLE: u32 = 1 << 31;
pub const BLM_PCH_POLARITY: u32 = 1 << 29;

pub const DP_AUX_CH_CTL_A: usize = 0x6_4010;
pub const DP_AUX_CH_DATA_A: usize = 0x6_4014;
const AUX_SEND_BUSY: u32 = 1 << 31;
const AUX_DONE: u32 = 1 << 30;
const AUX_TIME_OUT_ERROR: u32 = 1 << 28;
const AUX_TIME_OUT_MAX: u32 = 3 << 26;
const AUX_RECEIVE_ERROR: u32 = 1 << 25;
const fn aux_sync_skl(c: u32) -> u32 { ((c - 1) << 5) | (c - 1) }

pub const DPCD_EDP_GENERAL_CAP_1: u32 = 0x701;
pub const DPCD_BACKLIGHT_AUX_ENABLE_CAP: u8 = 1 << 2;
pub const DPCD_EDP_DISPLAY_CONTROL: u32 = 0x720;
pub const DPCD_BACKLIGHT_ENABLE: u8 = 1 << 0;

/// Uma transação AUX nativa no canal A (eDP). `msg` = cabeçalho de 4 bytes + dados; devolve os bytes da resposta
/// (o 1º é o código: 0x00 = ACK). Espera no máximo `timeout_ms`.
pub fn aux_xfer<M: MmioW + ?Sized>(m: &mut M, msg: &[u8], reply: &mut [u8], now: &mut dyn FnMut() -> u32, timeout_ms: u32) -> Result<usize, &'static str> {
    if msg.len() > 20 || reply.is_empty() { return Err("AUX: mensagem grande demais"); }
    let ctl0 = m.rd(DP_AUX_CH_CTL_A);
    if ctl0 == 0xFFFF_FFFF { return Err("AUX: registrador ilegível"); }
    if ctl0 & AUX_SEND_BUSY != 0 { return Err("AUX: canal ocupado (firmware/PSR usando)"); }
    for (k, c) in msg.chunks(4).enumerate() {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        m.wr(DP_AUX_CH_DATA_A + 4 * k, u32::from_be_bytes(w));
    }
    m.wr(DP_AUX_CH_CTL_A, AUX_SEND_BUSY | AUX_DONE | AUX_TIME_OUT_ERROR | AUX_TIME_OUT_MAX | AUX_RECEIVE_ERROR | ((msg.len() as u32) << 20) | aux_sync_skl(32));
    let t0 = now();
    let st = loop {
        let s = m.rd(DP_AUX_CH_CTL_A);
        if s & AUX_SEND_BUSY == 0 { break s; }
        if now().wrapping_sub(t0) > timeout_ms { return Err("AUX: sem resposta do painel"); }
    };
    // limpa os bits de estado (escrevendo 1)
    m.wr(DP_AUX_CH_CTL_A, st | AUX_DONE | AUX_TIME_OUT_ERROR | AUX_RECEIVE_ERROR);
    if st & AUX_TIME_OUT_ERROR != 0 { return Err("AUX: tempo esgotado"); }
    if st & AUX_RECEIVE_ERROR != 0 { return Err("AUX: erro de recepção"); }
    let n = (((st >> 20) & 0x1F) as usize).min(20).min(reply.len());
    for k in 0..n.div_ceil(4) {
        let w = m.rd(DP_AUX_CH_DATA_A + 4 * k).to_be_bytes();
        for (j, b) in w.iter().enumerate() { if 4 * k + j < n { reply[4 * k + j] = *b; } }
    }
    Ok(n)
}

/// Lê 1 byte do DPCD.
pub fn dpcd_read<M: MmioW + ?Sized>(m: &mut M, addr: u32, now: &mut dyn FnMut() -> u32) -> Result<u8, &'static str> {
    let msg = [0x90 | ((addr >> 16) & 0xF) as u8, (addr >> 8) as u8, addr as u8, 0];
    let mut r = [0u8; 4];
    let n = aux_xfer(m, &msg, &mut r, now, 10)?;
    if n < 2 || r[0] & 0x30 != 0 { return Err("AUX: painel recusou a leitura (NACK/DEFER)"); }
    Ok(r[1])
}

/// Escreve 1 byte no DPCD.
pub fn dpcd_write<M: MmioW + ?Sized>(m: &mut M, addr: u32, v: u8, now: &mut dyn FnMut() -> u32) -> Result<(), &'static str> {
    let msg = [0x80 | ((addr >> 16) & 0xF) as u8, (addr >> 8) as u8, addr as u8, 0, v];
    let mut r = [0u8; 4];
    let n = aux_xfer(m, &msg, &mut r, now, 10)?;
    if n < 1 || r[0] & 0x30 != 0 { return Err("AUX: painel recusou a escrita (NACK/DEFER)"); }
    Ok(())
}


/// Temporizacao preferida extraida do primeiro Detailed Timing Descriptor do EDID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EdidMode {
    pub width: u16,
    pub height: u16,
    pub h_total: u16,
    pub v_total: u16,
    pub pixel_clock_khz: u32,
    pub refresh_millihz: u32,
}

/// Identidade basica e modo preferido anunciado pelo painel eDP via DDC/AUX.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EdidInfo {
    pub manufacturer: [u8; 3],
    pub product_code: u16,
    pub serial: u32,
    pub width_mm: u16,
    pub height_mm: u16,
    pub extensions: u8,
    pub preferred: Option<EdidMode>,
}

/// Interpreta um bloco EDID base de 128 bytes; rejeita cabecalho e checksum invalidos.
pub fn parse_edid_base(b: &[u8; 128]) -> Result<EdidInfo, &'static str> {
    if b[..8] != [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00] { return Err("EDID: cabecalho invalido"); }
    if b.iter().fold(0u8, |a, v| a.wrapping_add(*v)) != 0 { return Err("EDID: checksum invalido"); }
    let m = u16::from_be_bytes([b[8], b[9]]);
    let manufacturer = [((m >> 10) & 31) as u8, ((m >> 5) & 31) as u8, (m & 31) as u8];
    let d = &b[54..72];
    let clock_10khz = u16::from_le_bytes([d[0], d[1]]) as u32;
    let preferred = if clock_10khz == 0 { None } else {
        let width = d[2] as u16 | (((d[4] & 0xF0) as u16) << 4);
        let hblank = d[3] as u16 | (((d[4] & 0x0F) as u16) << 8);
        let height = d[5] as u16 | (((d[7] & 0xF0) as u16) << 4);
        let vblank = d[6] as u16 | (((d[7] & 0x0F) as u16) << 8);
        let h_total = width.saturating_add(hblank);
        let v_total = height.saturating_add(vblank);
        if width == 0 || height == 0 || h_total < width || v_total < height { return Err("EDID: timing preferido invalido"); }
        let pixel_clock_khz = clock_10khz * 10;
        let refresh_millihz = (pixel_clock_khz as u64 * 1_000_000 / (h_total as u64 * v_total as u64)) as u32;
        Some(EdidMode { width, height, h_total, v_total, pixel_clock_khz, refresh_millihz })
    };
    Ok(EdidInfo {
        manufacturer,
        product_code: u16::from_le_bytes([b[10], b[11]]),
        serial: u32::from_le_bytes([b[12], b[13], b[14], b[15]]),
        width_mm: b[21] as u16 * 10,
        height_mm: b[22] as u16 * 10,
        extensions: b[126],
        preferred,
    })
}

/// Le o EDID base pelo DDC/CI sobre AUX I2C do eDP (endereco 0x50). Somente leitura.
/// Cada transacao le 16 bytes; MOT mantem a sessao ate o ultimo bloco.
pub fn read_edid<M: MmioW + ?Sized>(m: &mut M, now: &mut dyn FnMut() -> u32) -> Result<EdidInfo, &'static str> {
    let mut block = [0u8; 128];
    for chunk in 0..8usize {
        let offset = (chunk * 16) as u8;
        // I2C-over-AUX write com MOT: seleciona o offset DDC sem encerrar a sessao.
        let write_offset = [0x40, 0x00, 0x50, 0x00, offset];
        let mut ack = [0u8; 4];
        let n = aux_xfer(m, &write_offset, &mut ack, now, 20)?;
        if n < 1 || ack[0] & 0x30 != 0 { return Err("EDID: NACK ao selecionar offset DDC"); }
        // I2C-over-AUX read: 16 bytes; encerra MOT somente no ultimo bloco.
        let cmd = if chunk == 7 { 0x10 } else { 0x50 };
        let read = [cmd, 0x00, 0x50, 15];
        let mut data = [0u8; 17];
        let n = aux_xfer(m, &read, &mut data, now, 20)?;
        if n < 17 || data[0] & 0x30 != 0 { return Err("EDID: leitura DDC incompleta/NACK"); }
        block[chunk * 16..chunk * 16 + 16].copy_from_slice(&data[1..17]);
    }
    parse_edid_base(&block)
}

/// O que foi apagado (e como voltar).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightsOff {
    /// PP_CONTROL antes (só se o BLC_ENABLE estava ligado e foi desligado).
    pub pp: Option<u32>,
    /// (CTL1, CTL2) do PWM antes.
    pub pwm: Option<(u32, u32)>,
    /// DPCD 0x720 antes.
    pub dpcd: Option<u8>,
}

impl LightsOff {
    pub fn any(&self) -> bool { self.pp.is_some() || self.pwm.is_some() || self.dpcd.is_some() }
}

/// Apaga a luz de fundo por todos os caminhos ligados. Devolve o que foi feito (para `lights_on`) e o registro.
pub fn lights_off<M: MmioW + ?Sized>(m: &mut M, now: &mut dyn FnMut() -> u32) -> (LightsOff, Vec<String>) {
    let mut done = LightsOff::default();
    let mut log = Vec::new();
    // 1. BKLT_EN do painel
    let pp = m.rd(PP_CONTROL);
    if pp != 0xFFFF_FFFF && pp & EDP_BLC_ENABLE != 0 {
        m.wr(PP_CONTROL, ((pp & 0xFFFF) & !EDP_BLC_ENABLE) | PANEL_UNLOCK_REGS);
        let back = m.rd(PP_CONTROL);
        if back & EDP_BLC_ENABLE == 0 { done.pp = Some(pp); log.push(format!("PP_CONTROL {:08x} -> {:08x}: BKLT_EN desligado", pp, back)); }
        else { log.push(format!("PP_CONTROL não aceitou desligar BKLT_EN (lido {:08x})", back)); }
    } else {
        log.push(format!("PP_CONTROL {:08x}: BKLT_EN já desligado/ilegível (a luz não é comandada por aqui)", pp));
    }
    // 2. PWM do PCH
    let (c1, c2) = (m.rd(BLC_PWM_PCH_CTL1), m.rd(BLC_PWM_PCH_CTL2));
    if c1 != 0xFFFF_FFFF && c1 & BLM_PCH_PWM_ENABLE != 0 && c2 >> 16 >= 16 {
        let off = if c1 & BLM_PCH_POLARITY != 0 { c2 >> 16 } else { 0 };
        m.wr(BLC_PWM_PCH_CTL2, (c2 & 0xFFFF_0000) | off);
        m.wr(BLC_PWM_PCH_CTL1, c1 & !BLM_PCH_PWM_ENABLE);
        done.pwm = Some((c1, c2));
        log.push(format!("PWM do PCH: ciclo {} -> {} e desligado", c2 & 0xFFFF, off));
    } else {
        log.push("PWM do PCH desligado pelo firmware: nada a fazer nele".into());
    }
    // 3. luz própria do painel pelo AUX
    match dpcd_read(m, DPCD_EDP_GENERAL_CAP_1, now) {
        Ok(cap) if cap & DPCD_BACKLIGHT_AUX_ENABLE_CAP != 0 => match dpcd_read(m, DPCD_EDP_DISPLAY_CONTROL, now) {
            Ok(v) if v & DPCD_BACKLIGHT_ENABLE != 0 => match dpcd_write(m, DPCD_EDP_DISPLAY_CONTROL, v & !DPCD_BACKLIGHT_ENABLE, now) {
                Ok(()) => { done.dpcd = Some(v); log.push(format!("DPCD 0x720 {:#04x} -> {:#04x}: luz do painel desligada pelo AUX", v, v & !DPCD_BACKLIGHT_ENABLE)); }
                Err(e) => log.push(format!("DPCD 0x720: {}", e)),
            },
            Ok(v) => log.push(format!("DPCD 0x720 = {:#04x}: luz por AUX já desligada", v)),
            Err(e) => log.push(format!("DPCD 0x720: {}", e)),
        },
        Ok(cap) => log.push(format!("DPCD 0x701 = {:#04x}: o painel não liga a luz por AUX", cap)),
        Err(e) => log.push(format!("DPCD 0x701: {}", e)),
    }
    (done, log)
}

/// Acende de novo, na ordem inversa: luz do painel por AUX, PWM (ciclo antes de ligar, como o i915), BKLT_EN.
pub fn lights_on<M: MmioW + ?Sized>(m: &mut M, off: &LightsOff, now: &mut dyn FnMut() -> u32) -> Vec<String> {
    let mut log = Vec::new();
    if let Some(v) = off.dpcd {
        match dpcd_write(m, DPCD_EDP_DISPLAY_CONTROL, v, now) { Ok(()) => log.push(format!("DPCD 0x720 <- {:#04x}", v)), Err(e) => log.push(format!("DPCD 0x720: {}", e)) }
    }
    if let Some((c1, c2)) = off.pwm {
        m.wr(BLC_PWM_PCH_CTL1, c1 & !BLM_PCH_PWM_ENABLE);
        m.wr(BLC_PWM_PCH_CTL2, c2);
        m.wr(BLC_PWM_PCH_CTL1, c1);
        log.push(format!("PWM do PCH religado (ciclo {})", c2 & 0xFFFF));
    }
    if let Some(pp) = off.pp {
        let cur = m.rd(PP_CONTROL);
        let base = if cur == 0xFFFF_FFFF { pp } else { cur };
        m.wr(PP_CONTROL, ((base & 0xFFFF) | EDP_BLC_ENABLE) | PANEL_UNLOCK_REGS);
        log.push(format!("PP_CONTROL: BKLT_EN religado ({:08x})", m.rd(PP_CONTROL)));
    }
    log
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mmio;
    use std::collections::HashMap;

    /// Registradores + um painel eDP que responde no AUX (DPCD em memória).
    struct Panel { r: HashMap<usize, u32>, dpcd: HashMap<u32, u8>, aux_ok: bool }
    impl Mmio for Panel { fn rd(&mut self, o: usize) -> u32 { *self.r.get(&o).unwrap_or(&0) } }
    impl MmioW for Panel {
        fn wr(&mut self, o: usize, v: u32) {
            if o == DP_AUX_CH_CTL_A && v & AUX_SEND_BUSY != 0 {
                let len = ((v >> 20) & 0x1F) as usize;
                let mut msg = Vec::new();
                for k in 0..len.div_ceil(4) { msg.extend_from_slice(&self.rd(DP_AUX_CH_DATA_A + 4 * k).to_be_bytes()); }
                msg.truncate(len);
                if !self.aux_ok { self.r.insert(o, AUX_DONE | AUX_TIME_OUT_ERROR); return; }
                let addr = ((msg[0] as u32 & 0xF) << 16) | (msg[1] as u32) << 8 | msg[2] as u32;
                let reply: Vec<u8> = if msg[0] & 0xF0 == 0x90 { std::vec![0, *self.dpcd.get(&addr).unwrap_or(&0)] } else { self.dpcd.insert(addr, msg[4]); std::vec![0] };
                let mut w = [0u8; 4];
                w[..reply.len()].copy_from_slice(&reply);
                self.r.insert(DP_AUX_CH_DATA_A, u32::from_be_bytes(w));
                self.r.insert(o, AUX_DONE | ((reply.len() as u32) << 20));
                return;
            }
            if o == PP_CONTROL { assert_eq!(v >> 16, 0xABCD, "PP_CONTROL sem a chave de escrita"); self.r.insert(o, v & 0xFFFF); return; }
            self.r.insert(o, v);
        }
    }

    #[test]
    fn lights_go_off_by_every_active_path_and_come_back_exactly() {
        let mut p = Panel { r: HashMap::new(), dpcd: HashMap::new(), aux_ok: true };
        p.r.insert(PP_CONTROL, 0b0111); // energia + reset + BLC
        p.r.insert(BLC_PWM_PCH_CTL1, BLM_PCH_PWM_ENABLE);
        p.r.insert(BLC_PWM_PCH_CTL2, (1000 << 16) | 640);
        p.dpcd.insert(DPCD_EDP_GENERAL_CAP_1, DPCD_BACKLIGHT_AUX_ENABLE_CAP);
        p.dpcd.insert(DPCD_EDP_DISPLAY_CONTROL, 0x01);
        let mut t = 0u32;
        let mut now = || { t += 1; t };
        let (off, log) = lights_off(&mut p, &mut now);
        assert!(off.pp.is_some() && off.pwm.is_some() && off.dpcd.is_some(), "{log:?}");
        assert_eq!(p.r[&PP_CONTROL] & EDP_BLC_ENABLE, 0, "BKLT_EN desligado");
        assert_eq!(p.r[&PP_CONTROL] & 1, 1, "a energia do painel continua (o enlace eDP não cai)");
        assert_eq!(p.r[&BLC_PWM_PCH_CTL1] & BLM_PCH_PWM_ENABLE, 0);
        assert_eq!(p.r[&BLC_PWM_PCH_CTL2] & 0xFFFF, 0);
        assert_eq!(p.dpcd[&DPCD_EDP_DISPLAY_CONTROL], 0);
        let _ = lights_on(&mut p, &off, &mut now);
        assert_eq!(p.r[&PP_CONTROL], 0b0111);
        assert_eq!(p.r[&BLC_PWM_PCH_CTL1], BLM_PCH_PWM_ENABLE);
        assert_eq!(p.r[&BLC_PWM_PCH_CTL2], (1000 << 16) | 640, "o brilho de antes volta");
        assert_eq!(p.dpcd[&DPCD_EDP_DISPLAY_CONTROL], 0x01);
    }

    #[test]
    fn inverted_pwm_and_panels_without_aux_backlight() {
        let mut p = Panel { r: HashMap::new(), dpcd: HashMap::new(), aux_ok: false };
        p.r.insert(PP_CONTROL, 0b0101);
        p.r.insert(BLC_PWM_PCH_CTL1, BLM_PCH_PWM_ENABLE | BLM_PCH_POLARITY);
        p.r.insert(BLC_PWM_PCH_CTL2, (500 << 16) | 100);
        let mut t = 0u32;
        let mut now = || { t += 1; t };
        let (off, log) = lights_off(&mut p, &mut now);
        assert_eq!(p.r[&BLC_PWM_PCH_CTL2] & 0xFFFF, 500, "polaridade invertida: apagado = ciclo cheio");
        assert!(off.dpcd.is_none());
        assert!(log.iter().any(|l| l.contains("tempo esgotado")), "{log:?}");
        // nada ligado: nada feito, nada a desfazer
        let mut q = Panel { r: HashMap::new(), dpcd: HashMap::new(), aux_ok: true };
        let (o2, _) = lights_off(&mut q, &mut now);
        assert!(!o2.any());
    }

    #[test]
    fn edid_parser_reads_surface_go_1800x1200_preferred_timing_and_rejects_bad_checksum() {
        let mut b = [0u8; 128];
        b[..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        // Manufacturer code (3 letters encoded in 5-bit fields), product and physical size.
        b[8..10].copy_from_slice(&0x4C2Du16.to_be_bytes());
        b[10..12].copy_from_slice(&0x1234u16.to_le_bytes());
        b[21] = 22; b[22] = 15;
        // DTD: 145.2 MHz, 1800 active + 160 blank, 1200 active + 35 blank.
        let d = &mut b[54..72];
        d[0..2].copy_from_slice(&14520u16.to_le_bytes());
        d[2] = 0x08; d[3] = 160; d[4] = 0x70;
        d[5] = 0xB0; d[6] = 35; d[7] = 0x40;
        let sum = b[..127].iter().fold(0u8, |a, v| a.wrapping_add(*v));
        b[127] = 0u8.wrapping_sub(sum);
        let info = parse_edid_base(&b).unwrap();
        let mode = info.preferred.unwrap();
        assert_eq!((mode.width, mode.height), (1800, 1200));
        assert_eq!(mode.pixel_clock_khz, 145200);
        // C3.173: 145,2 MHz / (1960 x 1235) = 59,985 Hz (a faixa antiga 60..70 Hz nunca passou: o teste nao era compilado)
        assert!(mode.refresh_millihz > 59_000 && mode.refresh_millihz < 61_000);
        b[20] ^= 1;
        assert_eq!(parse_edid_base(&b), Err("EDID: checksum invalido"));
    }

}
