//! C22.4: brilho e volume que sobrevivem ao reinício (`/config/preferencias.cfg`), e a regra de quando gravar: só
//! depois de o valor parar de mudar por um tempo (arrastar o controle muda dezenas de vezes por segundo; o disco não
//! precisa de cada passo, e uma gravação no meio do arraste seguraria a tela).
use alloc::{format, string::String};

/// Espera depois da última mudança antes de gravar.
pub const DELAY_MS: u64 = 1500;

/// Brilho e volume em porcentagem (`v=1 brilho=0..100 volume=0..100`). C27.5: `reforco=1` (o volume pode passar de 100 %)
/// e `envolvente=1`; quem não os tem no arquivo fica sem. C32: `estilo=fer|ferstyle` (o estilo do sistema; sem ele, o Fer). O volume guardado nunca passa de 100: o aparelho não liga alto.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Prefs { pub brilho: u32, pub volume: u32, pub reforco: bool, pub envolvente: bool, pub estilo: u8 }

impl Prefs {
    pub fn parse(t: &str) -> Option<Prefs> {
        let (mut b, mut v, mut r, mut e, mut st) = (None, None, false, false, crate::theme::FER);
        for kv in t.split_whitespace() {
            match kv.split_once('=') {
                Some(("brilho", x)) => b = x.parse::<u32>().ok().filter(|&n| n <= 100),
                Some(("volume", x)) => v = x.parse::<u32>().ok().filter(|&n| n <= 100),
                Some(("reforco", x)) => r = x == "1",
                Some(("envolvente", x)) => e = x == "1",
                Some(("estilo", x)) => st = crate::theme::from_key(x),
                _ => {}
            }
        }
        Some(Prefs { brilho: b?, volume: v?, reforco: r, envolvente: e, estilo: st })
    }
    pub fn to_text(&self) -> String {
        format!("v=1 brilho={} volume={} reforco={} envolvente={} estilo={}\n", self.brilho, self.volume, self.reforco as u8, self.envolvente as u8, crate::theme::key(self.estilo))
    }
    pub fn of(brightness: f32, volume: f32) -> Prefs {
        let pct = |x: f32| if x.is_finite() { (x.clamp(0.0, 1.0) * 100.0 + 0.5) as u32 } else { 100 };
        Prefs { brilho: pct(brightness), volume: pct(volume), reforco: false, envolvente: false, estilo: crate::theme::FER }
    }
    /// C27.5: tudo o que se grava, lido da interface.
    pub fn da(s: &crate::shell::Shell) -> Prefs { Prefs { reforco: s.volume_boost(), envolvente: s.envolvente(), estilo: s.style(), ..Prefs::of(s.brightness(), s.volume()) } }
    pub fn brightness(&self) -> f32 { self.brilho as f32 / 100.0 }
    pub fn volume_f(&self) -> f32 { self.volume as f32 / 100.0 }
}

/// Decide quando gravar: o valor tem de ficar igual por `DELAY_MS` e ser diferente do último gravado.
pub struct Debounce { saved: Option<Prefs>, pending: Option<(Prefs, u64)> }

impl Debounce {
    pub fn new(loaded: Option<Prefs>) -> Debounce { Debounce { saved: loaded, pending: None } }
    /// Chamado a cada volta com os valores de agora: `Some(p)` quando é hora de gravar `p` (depois confirme com `saved`).
    pub fn tick(&mut self, now: Prefs, now_ms: u64) -> Option<Prefs> {
        if Some(now) == self.saved { self.pending = None; return None; }
        match self.pending {
            Some((p, since)) if p == now => {
                if now_ms.saturating_sub(since) < DELAY_MS { return None; }
                self.pending = None;
                Some(p)
            }
            _ => { self.pending = Some((now, now_ms)); None }
        }
    }
    /// O que está esperando (para gravar já, antes de desligar).
    pub fn unsaved(&self, now: Prefs) -> Option<Prefs> { if Some(now) != self.saved { Some(now) } else { None } }
    /// A gravação deu certo.
    pub fn saved(&mut self, p: Prefs) { self.saved = Some(p); self.pending = None; }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c224_prefs_texto_ida_e_volta() {
        let p = Prefs { brilho: 35, volume: 80, reforco: false, envolvente: false, estilo: 0 };
        assert_eq!(Prefs::parse(&p.to_text()), Some(p));
        // C27.5: as escolhas de som; o arquivo de antes continua valendo
        let q = Prefs { reforco: true, envolvente: true, ..p };
        assert_eq!(Prefs::parse(&q.to_text()), Some(q));
        // C32: o estilo; o arquivo de antes (sem ele) fica no Fer
        let f = Prefs { estilo: crate::theme::FERSTYLE, ..p };
        assert!(f.to_text().contains("estilo=ferstyle"));
        assert_eq!(Prefs::parse(&f.to_text()), Some(f));
        assert_eq!(Prefs::parse("v=1 brilho=35 volume=80\n"), Some(p));
        assert_eq!(Prefs::parse("brilho=101 volume=3"), None, "fora da faixa");
        assert_eq!(Prefs::parse("v=1 brilho=10"), None, "faltando o volume");
        assert_eq!(Prefs::parse(""), None);
        assert_eq!(Prefs::of(0.354, 1.2), Prefs { brilho: 35, volume: 100, reforco: false, envolvente: false, estilo: 0 });
        assert_eq!(Prefs::of(f32::NAN, 0.0), Prefs { brilho: 100, volume: 0, reforco: false, envolvente: false, estilo: 0 });
    }

    #[test]
    fn c224_grava_so_quando_para_de_mudar() {
        let a = Prefs { brilho: 100, volume: 60, reforco: false, envolvente: false, estilo: 0 };
        let mut d = Debounce::new(Some(a));
        assert_eq!(d.tick(a, 0), None, "igual ao gravado");
        // arraste: muda a cada 16 ms, nada grava
        for k in 0..100u32 { assert_eq!(d.tick(Prefs { brilho: 100 - k / 2, volume: 60, reforco: false, envolvente: false, estilo: 0 }, k as u64 * 16), None); }
        let fim = Prefs { brilho: 50, volume: 60, reforco: false, envolvente: false, estilo: 0 };
        assert_eq!(d.tick(fim, 1600), None);
        assert_eq!(d.tick(fim, 1600 + DELAY_MS - 1), None, "ainda dentro da espera");
        assert_eq!(d.tick(fim, 1600 + DELAY_MS), Some(fim), "parou de mudar: grava");
        d.saved(fim);
        assert_eq!(d.tick(fim, 9000), None, "ja gravado");
        // voltou ao valor gravado antes da espera acabar: nada a gravar
        let x = Prefs { brilho: 20, volume: 60, reforco: false, envolvente: false, estilo: 0 };
        assert_eq!(d.tick(x, 10_000), None);
        assert_eq!(d.tick(fim, 10_100), None);
        assert_eq!(d.tick(fim, 20_000), None);
        assert_eq!(d.unsaved(fim), None);
        assert_eq!(d.unsaved(x), Some(x), "desligar com mudanca pendente: grava na hora");
        // sem arquivo ainda: o primeiro valor estavel grava
        let mut n = Debounce::new(None);
        assert_eq!(n.tick(a, 0), None);
        assert_eq!(n.tick(a, DELAY_MS), Some(a));
    }
}
