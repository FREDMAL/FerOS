//! C3.173 — temporizacao de video (raster) e a conversao para/de os registradores do transcoder Gen9.
//!
//! Convencao do i915: todos os campos dos registradores sao "valor - 1"; o apagamento horizontal comeca no fim da area
//! ativa e termina no total (sem bordas).

/// Uma temporizacao completa. Contagens em pixels/linhas; `*_sync_start`/`*_sync_end` contados desde o inicio da linha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timing {
    pub clock_khz: u32,
    pub h_active: u32,
    pub h_sync_start: u32,
    pub h_sync_end: u32,
    pub h_total: u32,
    pub v_active: u32,
    pub v_sync_start: u32,
    pub v_sync_end: u32,
    pub v_total: u32,
    pub hsync_pos: bool,
    pub vsync_pos: bool,
    pub interlaced: bool,
}

/// Registradores `HTOTAL, HBLANK, HSYNC, VTOTAL, VBLANK, VSYNC` (nessa ordem, a partir de +0x00 do transcoder, passo 4).
pub type TransRegs = [u32; 6];

impl Timing {
    pub fn refresh_millihz(&self) -> u32 {
        let total = self.h_total as u64 * self.v_total as u64;
        if total == 0 { 0 } else { (self.clock_khz as u64 * 1_000_000 / total) as u32 }
    }

    /// Coerencia: ativo < inicio do sincronismo < fim < total, tudo dentro dos 13 bits do Gen9 e clock plausivel.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.interlaced { return Err("temporizacao entrelacada nao suportada no eDP"); }
        if self.h_active < 320 || self.v_active < 200 { return Err("area ativa pequena demais"); }
        if !(self.h_active < self.h_sync_start && self.h_sync_start < self.h_sync_end && self.h_sync_end <= self.h_total) { return Err("sincronismo horizontal incoerente"); }
        if !(self.v_active < self.v_sync_start && self.v_sync_start < self.v_sync_end && self.v_sync_end <= self.v_total) { return Err("sincronismo vertical incoerente"); }
        if self.h_total > 8192 || self.v_total > 8192 { return Err("total acima do limite de 13 bits do transcoder"); }
        if !(10_000..=700_000).contains(&self.clock_khz) { return Err("pixel clock fora do aceito (10..700 MHz)"); }
        Ok(())
    }

    pub fn trans_regs(&self) -> TransRegs {
        let p = |a: u32, b: u32| ((b - 1) << 16) | (a - 1);
        [
            p(self.h_active, self.h_total),
            p(self.h_active, self.h_total),
            p(self.h_sync_start, self.h_sync_end),
            p(self.v_active, self.v_total),
            p(self.v_active, self.v_total),
            p(self.v_sync_start, self.v_sync_end),
        ]
    }

    /// Reconstroi a temporizacao a partir dos registradores do transcoder; polaridade vem de `TRANS_DDI_FUNC_CTL` (bits 17/16).
    pub fn from_trans_regs(r: TransRegs, clock_khz: u32, ddi_func_ctl: u32) -> Timing {
        let lo = |v: u32| (v & 0x1FFF) + 1;
        let hi = |v: u32| ((v >> 16) & 0x1FFF) + 1;
        Timing {
            clock_khz,
            h_active: lo(r[0]), h_total: hi(r[0]), h_sync_start: lo(r[2]), h_sync_end: hi(r[2]),
            v_active: lo(r[3]), v_total: hi(r[3]), v_sync_start: lo(r[5]), v_sync_end: hi(r[5]),
            hsync_pos: ddi_func_ctl & (1 << 16) != 0, vsync_pos: ddi_func_ctl & (1 << 17) != 0, interlaced: false,
        }
    }

    /// Mesmo raster (tamanhos e sincronismos) e clock dentro de 0,5 %: trocar entre elas nao muda nada para o painel.
    pub fn same_raster(&self, o: &Timing) -> bool {
        let r = (self.h_active, self.h_sync_start, self.h_sync_end, self.h_total, self.v_active, self.v_sync_start, self.v_sync_end, self.v_total);
        let s = (o.h_active, o.h_sync_start, o.h_sync_end, o.h_total, o.v_active, o.v_sync_start, o.v_sync_end, o.v_total);
        let d = self.clock_khz.abs_diff(o.clock_khz) as u64 * 1000;
        r == s && d <= self.clock_khz as u64 * 5
    }

    /// "1800x1200 @ 59,98 Hz".
    pub fn label(&self) -> alloc::string::String {
        let r = self.refresh_millihz();
        alloc::format!("{}x{} @ {}.{:02} Hz", self.h_active, self.v_active, r / 1000, (r % 1000) / 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Timing {
        Timing { clock_khz: 145_200, h_active: 1800, h_sync_start: 1848, h_sync_end: 1880, h_total: 1960, v_active: 1200, v_sync_start: 1203, v_sync_end: 1213, v_total: 1235, hsync_pos: true, vsync_pos: false, interlaced: false }
    }

    #[test]
    fn regs_roundtrip_and_refresh() {
        let t = sample();
        assert!(t.validate().is_ok());
        let r = t.trans_regs();
        assert_eq!(r[0], (1959 << 16) | 1799);
        assert_eq!(r[2], (1879 << 16) | 1847);
        let back = Timing::from_trans_regs(r, 145_200, 1 << 16);
        assert_eq!(back, t);
        assert_eq!(t.refresh_millihz(), 59_985, "145,2 MHz / (1960 x 1235)");
        assert!(t.same_raster(&Timing { clock_khz: 145_400, ..t }));
        assert!(!t.same_raster(&Timing { v_total: 1236, ..t }));
        assert_eq!(t.label(), "1800x1200 @ 59.98 Hz");
    }

    #[test]
    fn rejects_incoherent_timings() {
        let t = sample();
        assert!(Timing { h_sync_start: 1790, ..t }.validate().is_err());
        assert!(Timing { v_sync_end: 1300, ..t }.validate().is_err());
        assert!(Timing { clock_khz: 900_000, ..t }.validate().is_err());
        assert!(Timing { interlaced: true, ..t }.validate().is_err());
    }
}
