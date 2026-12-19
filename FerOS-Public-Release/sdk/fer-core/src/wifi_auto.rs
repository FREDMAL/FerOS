//! C22.6: o Wi-Fi lembra o que a pessoa escolheu, entre um boot e outro.
//!
//! Antes, ligar o Wi-Fi e entrar numa rede valia só até reiniciar: o `net-svc` guardava a rede na memória dele e todo
//! boot começava com o Wi-Fi desligado. Agora a interface guarda em `/config/wifi.cfg`:
//! - **ligado/desligado** — só muda quando a pessoa usa a chave do Wi-Fi;
//! - **a rede** (nome e senha) — gravada quando a conexão DÁ CERTO (senha errada não fica guardada); só sai com
//!   "Esquecer esta rede". Desligar o Wi-Fi desconecta, mas não esquece: ao religar, ele volta para a mesma rede.
//!
//! No boot (e sempre que o Wi-Fi estiver ligado e parado, sem rede), o `AutoWifi` liga o chip e reconecta, com espera
//! crescente entre tentativas (rede fora do alcance não vira um laço de tentativas).
use crate::shell::WifiRequest;
use alloc::{format, string::String, vec::Vec};
use netcore::proto::wifi as pw;

/// Onde fica (fora de /downloads: não aparece na pasta Downloads do app Arquivos).
pub const CFG_FILE: &str = "/config/wifi.cfg"; // igual a fer_rt::paths::WIFI

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiCfg { pub on: bool, pub ssid: String, pub pass: String }

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{:02x}", x)).collect() }
fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

impl WifiCfg {
    /// `v=1 on=0|1 ssid=<hex> pass=<hex>` (hex: nome e senha podem ter espaço e qualquer caractere).
    pub fn parse(t: &str) -> Option<WifiCfg> {
        let mut c = WifiCfg::default();
        let mut seen_on = false;
        for kv in t.split_whitespace() {
            match kv.split_once('=') {
                Some(("on", v)) => { c.on = v == "1"; seen_on = true; }
                Some(("ssid", v)) => c.ssid = String::from_utf8(unhex(v)?).ok()?,
                Some(("pass", v)) => c.pass = String::from_utf8(unhex(v)?).ok()?,
                _ => {}
            }
        }
        if !seen_on || c.ssid.len() > 32 || c.pass.len() > pw::MAX_PASS { return None; }
        Some(c)
    }
    pub fn to_text(&self) -> String { format!("v=1 on={} ssid={} pass={}\n", self.on as u8, hex(self.ssid.as_bytes()), hex(self.pass.as_bytes())) }
    pub fn has_net(&self) -> bool { !self.ssid.is_empty() }
}

/// Espera entre tentativas de reconectar à rede guardada (s); depois fica na última.
const RETRY_S: [u64; 6] = [0, 15, 30, 60, 120, 300];
/// Ligar o chip que falhou: mais duas vezes, com esta espera.
const ENABLE_RETRY_MS: u64 = 30_000;
/// Depois de a pessoa escolher outra rede, não reconecta sozinho por este tempo (não atropela a escolha dela).
const USER_QUIET_MS: u64 = 60_000;

pub struct AutoWifi {
    pub cfg: WifiCfg,
    /// Rede que a pessoa pediu agora (vira a guardada quando conectar).
    pending: Option<(String, String, u64)>,
    enable_at: Option<u64>,
    enable_tries: u32,
    connect_at: Option<u64>,
    connect_tries: usize,
    dirty: bool,
    /// C26: sono profundo: o rádio foi desligado pelo sistema (não pela pessoa). Enquanto dura, nada é religado e a
    /// configuração não muda; ao acordar, liga de novo e volta para a rede guardada na hora.
    sleeping: bool,
}

fn idle(s: u8) -> bool { s == pw::S_READY }
fn linked(s: u8) -> bool { s == pw::S_LINK || s == pw::S_ONLINE }

impl AutoWifi {
    pub fn new(cfg: Option<WifiCfg>) -> AutoWifi {
        AutoWifi { cfg: cfg.unwrap_or_default(), pending: None, enable_at: None, enable_tries: 0, connect_at: None, connect_tries: 0, dirty: false, sleeping: false }
    }

    /// C26: entra no sono profundo. `Some(Disable)` se o rádio estava ligado na configuração (o pedido vai direto ao
    /// `net-svc`, sem passar por `on_user`: a escolha da pessoa continua "ligado").
    pub fn sleep(&mut self) -> Option<WifiRequest> {
        if self.sleeping { return None; }
        self.sleeping = true;
        self.cfg.on.then_some(WifiRequest::Disable)
    }
    /// C26: acorda: a próxima volta religa e reconecta sem esperar os intervalos de nova tentativa.
    pub fn wake(&mut self) {
        if !core::mem::take(&mut self.sleeping) { return; }
        self.enable_at = None; self.enable_tries = 0; self.connect_at = None; self.connect_tries = 0;
    }
    pub fn sleeping(&self) -> bool { self.sleeping }

    /// Um pedido da pessoa (chave, rede escolhida, esquecer) a caminho do `net-svc`.
    pub fn on_user(&mut self, r: &WifiRequest, now: u64) {
        match r {
            WifiRequest::Enable => { if !self.cfg.on { self.cfg.on = true; self.dirty = true; } self.enable_tries = 0; self.connect_tries = 0; self.connect_at = None; }
            WifiRequest::Disable => { if self.cfg.on { self.cfg.on = false; self.dirty = true; } self.pending = None; }
            WifiRequest::Connect { ssid, pass } => { self.pending = Some((ssid.clone(), pass.clone(), now)); }
            WifiRequest::Disconnect => {
                // "Esquecer esta rede"
                if self.cfg.has_net() { self.cfg.ssid.clear(); self.cfg.pass.clear(); self.dirty = true; }
                self.pending = None;
            }
            _ => {}
        }
    }

    /// A cada volta, com o estado do Wi-Fi (`None` = o serviço ainda não respondeu) e a rede conectada. Devolve um
    /// pedido automático (ligar ou reconectar), se for a hora.
    pub fn tick(&mut self, state: Option<u8>, cur_ssid: &str, now: u64) -> Option<WifiRequest> {
        if self.sleeping { return None; }
        let s = state?;
        // a rede pedida pela pessoa conectou: passa a ser a guardada
        if linked(s) {
            if let Some((ssid, pass, _)) = self.pending.as_ref() {
                if ssid == cur_ssid {
                    if self.cfg.ssid != *ssid || self.cfg.pass != *pass || !self.cfg.on { self.cfg.ssid = ssid.clone(); self.cfg.pass = pass.clone(); self.cfg.on = true; self.dirty = true; }
                    self.pending = None;
                }
            }
            if cur_ssid == self.cfg.ssid { self.connect_tries = 0; self.connect_at = None; }
            return None;
        }
        if !self.cfg.on || s == pw::S_NO_CHIP { return None; }
        // ligado na configuração, desligado no chip: liga (no boot; e de novo se falhou)
        if s == pw::S_OFF || s == pw::S_FAILED {
            let due = match self.enable_at { None => true, Some(t) => now.saturating_sub(t) >= ENABLE_RETRY_MS && self.enable_tries < 3 };
            if due && (s == pw::S_OFF || self.enable_tries > 0) {
                self.enable_at = Some(now);
                self.enable_tries += 1;
                return Some(WifiRequest::Enable);
            }
            return None;
        }
        self.enable_tries = 0;
        // ligado e parado, sem rede: volta para a guardada
        if idle(s) && self.cfg.has_net() {
            if self.pending.as_ref().is_some_and(|p| now.saturating_sub(p.2) < USER_QUIET_MS) { return None; }
            let wait = RETRY_S[self.connect_tries.min(RETRY_S.len() - 1)] * 1000;
            let due = match self.connect_at { None => true, Some(t) => now.saturating_sub(t) >= wait.max(15_000) };
            if due {
                self.connect_at = Some(now);
                self.connect_tries += 1;
                return Some(WifiRequest::Connect { ssid: self.cfg.ssid.clone(), pass: self.cfg.pass.clone() });
            }
        }
        None
    }

    /// Texto a gravar, se algo mudou desde a última gravação.
    pub fn take_save(&mut self) -> Option<String> { if self.dirty { self.dirty = false; Some(self.cfg.to_text()) } else { None } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(on: bool, ssid: &str, pass: &str) -> WifiCfg { WifiCfg { on, ssid: ssid.into(), pass: pass.into() } }

    #[test]
    fn c26_sono_desliga_o_radio_sem_mudar_a_escolha_e_acordar_reconecta_na_hora() {
        let mut a = AutoWifi::new(Some(cfg(true, "Casa", "segredo123")));
        assert_eq!(a.sleep(), Some(WifiRequest::Disable));
        assert_eq!(a.sleep(), None, "já dormindo");
        // o rádio desligado não é religado durante o sono, e a configuração continua "ligado" (nada a gravar)
        assert_eq!(a.tick(Some(pw::S_OFF), "", 1_000), None);
        assert!(a.cfg.on && a.take_save().is_none());
        a.wake();
        assert_eq!(a.tick(Some(pw::S_OFF), "", 2_000), Some(WifiRequest::Enable));
        assert_eq!(a.tick(Some(pw::S_READY), "", 4_000), Some(WifiRequest::Connect { ssid: "Casa".into(), pass: "segredo123".into() }));
        // Wi-Fi desligado pela pessoa: o sono não pede nada
        let mut b = AutoWifi::new(Some(cfg(false, "Casa", "x")));
        assert_eq!(b.sleep(), None);
        b.wake();
        assert_eq!(b.tick(Some(pw::S_OFF), "", 1_000), None);
    }

    #[test]
    fn c226_arquivo_ida_e_volta_com_espacos_e_acentos() {
        let c = cfg(true, "Casa da Fé 5G", "minha senha=123 ção");
        assert_eq!(WifiCfg::parse(&c.to_text()), Some(c));
        assert_eq!(WifiCfg::parse("v=1 on=0 ssid= pass="), Some(WifiCfg::default()));
        assert_eq!(WifiCfg::parse("v=1 ssid=41"), None, "sem on=");
        assert_eq!(WifiCfg::parse("on=1 ssid=4"), None, "hex quebrado");
        assert_eq!(WifiCfg::parse(""), None);
    }

    #[test]
    fn c226_boot_liga_o_wifi_e_volta_para_a_rede_guardada() {
        let mut a = AutoWifi::new(Some(cfg(true, "Casa", "12345678")));
        assert_eq!(a.tick(None, "", 0), None, "servico ainda nao respondeu");
        assert_eq!(a.tick(Some(pw::S_OFF), "", 100), Some(WifiRequest::Enable));
        assert_eq!(a.tick(Some(pw::S_OFF), "", 200), None, "nao repete o pedido em seguida");
        assert_eq!(a.tick(Some(pw::S_STARTING), "", 300), None);
        assert_eq!(a.tick(Some(pw::S_SCANNING), "", 4000), None, "espera a varredura acabar");
        assert_eq!(a.tick(Some(pw::S_READY), "", 6000), Some(WifiRequest::Connect { ssid: "Casa".into(), pass: "12345678".into() }));
        assert_eq!(a.tick(Some(pw::S_CONNECTING), "", 6100), None);
        assert_eq!(a.tick(Some(pw::S_ONLINE), "Casa", 8000), None);
        assert_eq!(a.take_save(), None, "nada mudou: nao regrava");
    }

    #[test]
    fn c226_desligado_fica_desligado() {
        let mut a = AutoWifi::new(Some(cfg(false, "Casa", "12345678")));
        for t in 0..10 { assert_eq!(a.tick(Some(pw::S_OFF), "", t * 10_000), None); }
        let mut b = AutoWifi::new(None);
        assert_eq!(b.tick(Some(pw::S_OFF), "", 0), None, "sem arquivo: comeca desligado, como antes");
    }

    #[test]
    fn c226_rede_so_e_guardada_quando_conecta_e_so_sai_com_esquecer() {
        let mut a = AutoWifi::new(None);
        a.on_user(&WifiRequest::Enable, 0);
        assert_eq!(WifiCfg::parse(&a.take_save().unwrap()).unwrap(), cfg(true, "", ""));
        a.on_user(&WifiRequest::Connect { ssid: "Casa".into(), pass: "errada00".into() }, 1000);
        assert_eq!(a.tick(Some(pw::S_CONNECTING), "", 1100), None);
        assert_eq!(a.tick(Some(pw::S_READY), "", 5000), None, "falhou: nao guarda, nem tenta sozinho");
        assert_eq!(a.take_save(), None);
        a.on_user(&WifiRequest::Connect { ssid: "Casa".into(), pass: "certa000".into() }, 6000);
        assert_eq!(a.tick(Some(pw::S_LINK), "Casa", 7000), None);
        assert_eq!(WifiCfg::parse(&a.take_save().unwrap()).unwrap(), cfg(true, "Casa", "certa000"));
        // desligar o Wi-Fi: desliga, mas nao esquece a rede
        a.on_user(&WifiRequest::Disable, 8000);
        assert_eq!(WifiCfg::parse(&a.take_save().unwrap()).unwrap(), cfg(false, "Casa", "certa000"));
        assert_eq!(a.tick(Some(pw::S_OFF), "", 9000), None, "desligado pela pessoa: nao religa");
        // religar: volta para a mesma rede
        a.on_user(&WifiRequest::Enable, 10_000);
        assert_eq!(a.tick(Some(pw::S_READY), "", 70_000), Some(WifiRequest::Connect { ssid: "Casa".into(), pass: "certa000".into() }));
        // esquecer
        a.on_user(&WifiRequest::Disconnect, 80_000);
        assert_eq!(WifiCfg::parse(&a.take_save().unwrap()).unwrap(), cfg(true, "", ""));
        assert_eq!(a.tick(Some(pw::S_READY), "", 200_000), None, "esquecida: nao reconecta");
    }

    #[test]
    fn c226_rede_fora_do_alcance_tenta_com_espera_crescente() {
        let mut a = AutoWifi::new(Some(cfg(true, "Casa", "12345678")));
        let mut sent = Vec::new();
        let mut t = 0;
        while t <= 20 * 60_000 { if a.tick(Some(pw::S_READY), "", t).is_some() { sent.push(t / 1000); } t += 1000; }
        assert!(sent.len() >= 5 && sent.len() <= 9, "tentativas em 20 min: {:?}", sent);
        let gaps: Vec<u64> = sent.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.windows(2).all(|g| g[1] >= g[0]), "espera so cresce: {:?}", gaps);
        assert_eq!(*gaps.last().unwrap(), 300);
    }

    #[test]
    fn c226_nao_atropela_a_pessoa_escolhendo_outra_rede() {
        let mut a = AutoWifi::new(Some(cfg(true, "Casa", "12345678")));
        a.on_user(&WifiRequest::Connect { ssid: "Vizinho".into(), pass: "abcdefgh".into() }, 1000);
        assert_eq!(a.tick(Some(pw::S_READY), "", 2000), None, "acabou de escolher outra: espera");
        assert!(a.tick(Some(pw::S_READY), "", 1000 + USER_QUIET_MS).is_some(), "a outra nao conectou: volta para a guardada");
    }

    #[test]
    fn c226_chip_que_falhou_tenta_ligar_mais_duas_vezes() {
        let mut a = AutoWifi::new(Some(cfg(true, "", "")));
        assert_eq!(a.tick(Some(pw::S_OFF), "", 0), Some(WifiRequest::Enable));
        assert_eq!(a.tick(Some(pw::S_FAILED), "", 10_000), None);
        assert_eq!(a.tick(Some(pw::S_FAILED), "", 30_000), Some(WifiRequest::Enable));
        assert_eq!(a.tick(Some(pw::S_FAILED), "", 60_000), Some(WifiRequest::Enable));
        assert_eq!(a.tick(Some(pw::S_FAILED), "", 90_000), None, "tres vezes e para");
    }
}
