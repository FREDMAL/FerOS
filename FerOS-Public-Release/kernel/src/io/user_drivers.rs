//! Catalogo dos servicos de driver isolados (Ring 3).
//!
//! As implementacoes executaveis continuam nos crates do workspace:
//! system/drivers/storage/disk-model, system/drivers/display/hd615-video, system/drivers/input/hid-keyboard e
//! system/drivers/network/mrvl-wifi. O kernel inicia esses servicos pelo mecanismo de
//! processos/capabilities existente; nao os compila como codigo privilegiado.

pub const DRIVER_EXECUTION_LEVEL: &str = "Ring 3";
pub const DISK_DRIVER_CRATE: &str = "fer-disk-driver";
pub const VIDEO_DRIVER_CRATE: &str = "fer-video-driver";
pub const KEYBOARD_DRIVER_CRATE: &str = "fer-keyboard-driver";
pub const WIFI_DRIVER_CRATE: &str = "fer-wifi-driver";

/// C21: orçamento de recriações de um serviço que caiu (auto-recuperação): no máximo `burst` dentro de `window_ms` e
/// `total` desde o boot. Um serviço que cai sempre não vira um laço de recriação.
#[derive(Clone, Copy, Debug)]
pub struct HealBudget { pub burst: u32, pub window_ms: u64, pub total: u32, pub restarts: u32, window_start: u64, in_window: u32 }

impl HealBudget {
    pub const fn new(burst: u32, window_ms: u64, total: u32) -> Self { Self { burst, window_ms, total, restarts: 0, window_start: 0, in_window: 0 } }
    /// Pode recriar agora? (se sim, já conta)
    pub fn allow(&mut self, now_ms: u64) -> bool {
        if self.restarts >= self.total { return false; }
        if self.in_window == 0 || now_ms.saturating_sub(self.window_start) > self.window_ms { self.window_start = now_ms; self.in_window = 0; }
        if self.in_window >= self.burst { return false; }
        self.in_window += 1;
        self.restarts += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn heal_budget_limits_bursts_and_recovers_after_the_window() {
        let mut b = HealBudget::new(3, 60_000, 5);
        assert!(b.allow(1_000) && b.allow(1_100) && b.allow(1_200));
        assert!(!b.allow(1_300), "4a queda no mesmo minuto: desiste por ora");
        assert!(b.allow(62_000), "passou a janela: pode de novo");
        assert!(b.allow(62_100));
        assert!(!b.allow(200_000), "teto total");
        assert_eq!(b.restarts, 5);
    }
}
