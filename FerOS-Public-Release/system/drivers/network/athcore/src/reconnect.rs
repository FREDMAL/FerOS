//! Reconexão automática do Wi-Fi (C3.105): a rede em que o usuário entrou (nome + senha, só na memória). Se a conexão
//! cair sem ele pedir (AP reiniciou, sinal sumiu, o AP derrubou), procura a rede de novo e reconecta, com esperas
//! crescentes, até conseguir ou até o usuário desconectar/desligar o Wi-Fi. Lógica pura sobre o `Driver` (o relógio
//! vem de quem chama), testada contra o simulador do chip.
use crate::driver::{Driver, Notice, State};
use crate::hw::Hw;
use alloc::{format, string::String, vec::Vec};

/// Esperas entre as tentativas (s); depois da última, repete a última.
pub const RETRY_SECS: [u64; 6] = [2, 5, 10, 20, 30, 60];

pub struct Reconnect {
    pub ssid: Vec<u8>,
    pass: Vec<u8>,
    /// Já conectou com estes dados: só então vale reconectar (senha errada na 1ª vez não fica tentando).
    pub ok: bool,
    pub retries: usize,
    /// Quando tentar de novo; `scan_wait` = varredura pedida, esperando o fim para conectar.
    pub retry_at: Option<u64>,
    pub scan_wait: bool,
}

/// O que fazer depois de um aviso do driver.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nada muda (aviso que não é da reconexão).
    Ignore,
    /// Mensagem para o usuário; a reconexão segue (ou acabou de conectar).
    Say(String),
    /// A reconexão desistiu (senha errada, ou nunca conectou): esquecer os dados. A mensagem explica.
    GiveUp(String),
}

impl Reconnect {
    pub fn new(ssid: &[u8], pass: &[u8]) -> Reconnect {
        Reconnect { ssid: ssid.to_vec(), pass: pass.to_vec(), ok: false, retries: 0, retry_at: None, scan_wait: false }
    }
    fn name(&self) -> String { String::from_utf8_lossy(&self.ssid).into_owned() }

    fn schedule(&mut self, now: u64, why: &str) -> Outcome {
        let secs = RETRY_SECS[self.retries.min(RETRY_SECS.len() - 1)];
        self.retries += 1;
        self.retry_at = Some(now + secs * 1000);
        self.scan_wait = false;
        Outcome::Say(format!("{}; reconectando a {} em {} s…", why, self.name(), secs))
    }

    /// Hora de tentar? Primeiro uma varredura (o AP pode ter mudado de canal); no fim dela (`on_notice`), conecta.
    pub fn tick<H: Hw>(&mut self, d: &mut Driver<H>, now: u64) {
        let Some(t) = self.retry_at else { return };
        if self.scan_wait || now < t || d.state != State::Ready { return; }
        match d.scan() {
            Ok(()) => self.scan_wait = true,
            Err(_) => self.retry_at = Some(now + 2000),
        }
    }

    pub fn on_notice<H: Hw>(&mut self, n: &Notice, d: &mut Driver<H>, now: u64) -> Outcome {
        match n {
            Notice::ScanDone(_) if self.scan_wait => {
                self.scan_wait = false;
                self.retry_at = None;
                let (ssid, pass) = (self.ssid.clone(), self.pass.clone());
                match d.connect(&ssid, &pass) {
                    Ok(()) => Outcome::Say(format!("Reconectando a {}…", self.name())),
                    Err(_) => self.schedule(now, "A rede não apareceu na busca"),
                }
            }
            Notice::Connected { ssid, .. } if ssid.as_bytes() == self.ssid => {
                let again = self.ok;
                self.ok = true;
                self.retries = 0;
                self.retry_at = None;
                if again { Outcome::Say(format!("Reconectado a {}", ssid)) } else { Outcome::Ignore }
            }
            // "desconectado" = pedido (do usuário, ou um connect para outra rede): não reconecta
            Notice::Disconnected(why) if why != "desconectado" && self.ok => self.schedule(now, &format!("A conexão caiu ({})", why)),
            Notice::ConnectFailed(why) => {
                let wrong_pass = why.contains("senha") || why.contains("MIC");
                if self.ok && !wrong_pass { self.schedule(now, &format!("Não reconectou ({})", why)) } else { Outcome::GiveUp(format!("Falha: {}", why)) }
            }
            _ => Outcome::Ignore,
        }
    }
}
