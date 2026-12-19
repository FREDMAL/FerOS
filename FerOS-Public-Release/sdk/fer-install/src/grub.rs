//! Configuração do GRUB com slots A/B e o bloco de ambiente (`grubenv`) que faz o cão de guarda de boot.
//!
//! Variáveis do `grubenv`:
//! * `fer_slot`   — slot confirmado (o que funciona). Padrão A.
//! * `fer_try`    — slot recém-atualizado para tentar UMA vez. O GRUB o apaga ao usar (e grava `fer_trying`).
//! * `fer_trying` — o boot atual é um teste. O FerOS confirma (`commit`) quando a interface sobe; se o próximo boot
//!                  ainda encontrar `fer_trying`, o teste falhou: o GRUB grava `fer_bad` e volta para `fer_slot`.
//! * `fer_bad`    — slot posto em quarentena (a interface avisa e a próxima atualização o sobrescreve).
use crate::manifest::Manifest;
use alloc::{format, string::String, vec::Vec};

pub const ENV_SIZE: usize = 1024;
const ENV_HEADER: &str = "# GRUB Environment Block\n";

pub fn other(slot: char) -> char { if slot == 'A' { 'B' } else { 'A' } }

/// `/boot/grub/grub.cfg` da partição EFI.
pub fn grub_cfg() -> String {
    String::from(r#"# FerOS - gerado pelo Instalador (C17). Nao edite: slots A/B e cao de guarda de boot (veja docs/INSTALADOR.md).
set timeout=0
set timeout_style=hidden
set default=0
load_env
if [ "${fer_slot}" != "B" ]; then set fer_slot=A; fi
set fer_boot="${fer_slot}"
set fer_mode=""
if [ -n "${fer_try}" ]; then
  # versao nova: tenta uma vez; se o FerOS nao confirmar, o proximo boot volta para fer_slot
  set fer_boot="${fer_try}"
  set fer_trying="${fer_try}"
  set fer_try=""
  set fer_mode="fer.trial=1"
  save_env fer_try fer_trying
elif [ -n "${fer_trying}" ]; then
  # o teste anterior nao foi confirmado: quarentena e volta para o slot que funciona
  set fer_bad="${fer_trying}"
  set fer_trying=""
  save_env fer_bad fer_trying
fi
if [ "${fer_boot}" = "A" ]; then set fer_other=B; else set fer_other=A; fi
set fer_extra="fer.selftest=0"
export fer_boot fer_mode fer_extra fer_other
insmod all_video
set gfxmode=1800x1200x32,1920x1280x32,1024x768x32,auto
set gfxpayload=keep
menuentry "FerOS" {
  source /feros/${fer_boot}/boot.cfg
}
if [ -f /feros/${fer_other}/boot.cfg ]; then
  menuentry "FerOS - versao anterior (slot ${fer_other})" {
    set fer_boot="${fer_other}"
    set fer_mode=""
    source /feros/${fer_other}/boot.cfg
  }
fi
menuentry "FerOS - com autotestes (diagnostico)" {
  set fer_extra=""
  source /feros/${fer_boot}/boot.cfg
}
"#)
}

/// `/feros/<slot>/boot.cfg`: kernel e módulos daquela versão.
pub fn slot_boot_cfg(slot: char, m: &Manifest) -> String {
    let mut s = format!("# FerOS {} (build {}) no slot {}\n", m.version, m.build, slot);
    if let Some(k) = m.files.iter().find(|f| f.is_kernel()) {
        s.push_str(&format!("multiboot2 /feros/{slot}/{} fer.slot={slot} ${{fer_mode}} ${{fer_extra}}\n", k.file));
    }
    // C22.8: o GRUB de reserva (`grubefi`) mora no slot mas não é módulo do kernel
    for f in m.files.iter().filter(|f| !f.is_kernel() && f.module != "grubefi") {
        s.push_str(&format!("module2 /feros/{slot}/{} {}\n", f.file, f.module));
    }
    s.push_str("boot\n");
    s
}

/// Variáveis do `grubenv` que o FerOS usa.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env { pub vars: Vec<(String, String)> }

impl Env {
    pub fn parse(raw: &[u8]) -> Env {
        let text = core::str::from_utf8(raw).unwrap_or("");
        let vars = text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
        Env { vars }
    }
    pub fn get(&self, k: &str) -> &str { self.vars.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).unwrap_or("") }
    /// Valor vazio apaga a variável (o GRUB trata ausente e vazio igual).
    pub fn set(&mut self, k: &str, v: &str) {
        if v.is_empty() { self.vars.retain(|(a, _)| a != k); return; }
        match self.vars.iter_mut().find(|(a, _)| a == k) { Some(e) => e.1 = v.into(), None => self.vars.push((k.into(), v.into())) }
    }
    /// Bloco de exatamente 1024 bytes, completado com `#` (o formato que o `save_env` do GRUB reescreve no lugar).
    pub fn encode(&self) -> Result<[u8; ENV_SIZE], &'static str> {
        let mut s = String::from(ENV_HEADER);
        for (k, v) in &self.vars { s.push_str(&format!("{k}={v}\n")); }
        if s.len() > ENV_SIZE { return Err("grubenv cheio"); }
        let mut out = [b'#'; ENV_SIZE];
        out[..s.len()].copy_from_slice(s.as_bytes());
        Ok(out)
    }
    pub fn slot(&self) -> char { if self.get("fer_slot") == "B" { 'B' } else { 'A' } }
    pub fn slot_var(&self, k: &str) -> Option<char> { match self.get(k) { "A" => Some('A'), "B" => Some('B'), _ => None } }

    /// O sistema subiu no slot `booted` e a interface está no ar: confirma esse slot como o padrão (mesmo quando a
    /// pessoa escolheu "versão anterior" no menu). Não mexe num `fer_try` já armado. Devolve `true` se mudou algo.
    pub fn commit(&mut self, booted: char) -> bool {
        let before = self.clone();
        self.boot_direct();
        self.set("fer_slot", if booted == 'A' { "A" } else { "B" });
        self.set("fer_trying", "");
        // C22.8: o carregador UEFI do FerOS conta os boots que fez sem confirmação (na 2ª passa ao GRUB)
        self.set("fer_uefi_fail", "");
        if self.slot_var("fer_bad") == Some(booted) { self.set("fer_bad", ""); }
        *self != before
    }
    /// Pede ao GRUB para tentar `target` no próximo boot.
    /// C22.1: sem menu nem contagem: o GRUB entra direto no FerOS. O `load_env` do `grub.cfg` lê estas variáveis
    /// DEPOIS do `set timeout=...` dele, então vale também para quem instalou com um `grub.cfg` antigo (contagem de
    /// 2 s): basta a atualização (ou o primeiro boot confirmado) gravar isto no `grubenv`. Um boot de teste que não
    /// sobe continua voltando sozinho para a versão anterior (o cão de guarda não depende do menu).
    pub fn boot_direct(&mut self) {
        self.set("timeout", "0");
        self.set("timeout_style", "hidden");
    }
    pub fn arm_trial(&mut self, target: char) {
        self.boot_direct();
        self.set("fer_try", if target == 'A' { "A" } else { "B" });
        if self.slot_var("fer_bad") == Some(target) { self.set("fer_bad", ""); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simula o script do grub.cfg acima (a parte do load_env/save_env), para testar o ciclo inteiro.
    fn grub_boot(env: &mut Env) -> (char, bool) {
        let slot = env.slot();
        if let Some(t) = env.slot_var("fer_try") { env.set("fer_trying", if t == 'A' { "A" } else { "B" }); env.set("fer_try", ""); return (t, true); }
        if env.slot_var("fer_trying").is_some() { let b = env.get("fer_trying").to_string(); env.set("fer_bad", &b); env.set("fer_trying", ""); }
        (slot, false)
    }
    use alloc::string::ToString;

    #[test]
    fn update_confirmed_switches_slot() {
        let mut env = Env::default();
        env.set("fer_slot", "A");
        env.arm_trial('B');
        let (booted, trial) = grub_boot(&mut env);
        assert_eq!((booted, trial), ('B', true));
        assert!(env.commit('B'));
        assert_eq!(env.slot(), 'B');
        assert_eq!(grub_boot(&mut env), ('B', false), "proximos boots ficam no B");
        assert_eq!(env.get("fer_bad"), "");
    }

    #[test]
    fn update_that_never_confirms_rolls_back_and_is_quarantined() {
        let mut env = Env::default();
        env.set("fer_slot", "A");
        env.arm_trial('B');
        assert_eq!(grub_boot(&mut env), ('B', true));
        // travou antes da interface subir: ninguem confirmou; desligou na tomada
        assert_eq!(grub_boot(&mut env), ('A', false), "volta sozinho para o A");
        assert_eq!(env.get("fer_bad"), "B");
        assert!(!env.commit('A'), "o A ja era o padrao: nada a gravar");
        assert_eq!(env.slot(), 'A');
        assert_eq!(env.get("fer_bad"), "B", "a quarentena fica para a interface avisar");
        env.arm_trial('B');
        assert_eq!(env.get("fer_bad"), "", "uma atualizacao nova limpa a quarentena");
    }

    #[test]
    fn env_block_is_1024_bytes_and_round_trips() {
        let mut env = Env::default();
        env.set("fer_slot", "B");
        env.set("fer_try", "A");
        env.set("fer_trying", "");
        let raw = env.encode().unwrap();
        assert!(raw.starts_with(b"# GRUB Environment Block\nfer_slot=B\nfer_try=A\n"));
        assert_eq!(raw[1023], b'#');
        let back = Env::parse(&raw);
        assert_eq!((back.slot(), back.slot_var("fer_try"), back.get("fer_trying")), ('B', Some('A'), ""));
    }

    #[test]
    fn c22_1_grubenv_skips_the_menu_for_old_and_new_installs() {
        let mut env = Env::parse(b"# GRUB Environment Block\nfer_slot=A\n");
        assert!(env.commit('A'), "o primeiro boot confirmado grava o boot direto");
        assert_eq!((env.get("timeout"), env.get("timeout_style")), ("0", "hidden"));
        assert!(!env.commit('A'), "depois disso não regrava a cada boot");
        env.set("fer_uefi_fail", "1");
        assert!(env.commit('A') && env.get("fer_uefi_fail").is_empty(), "C22.8: confirmar zera o contador do carregador UEFI");
        let mut e2 = Env::parse(b"# GRUB Environment Block\nfer_slot=A\n");
        e2.arm_trial('B');
        assert_eq!((e2.get("timeout"), e2.get("fer_try")), ("0", "B"), "a atualização já leva o boot direto");
        assert!(e2.encode().is_ok(), "cabe nos 1024 bytes");
        let g = grub_cfg();
        assert!(g.find("set timeout=0").unwrap() < g.find("load_env").unwrap() && g.contains("set timeout_style=hidden"));
    }

    #[test]
    fn boot_cfg_lists_kernel_then_modules() {
        let t = crate::manifest::build_signed("20261203.1530", "0.26.0", 1 << 20, &[("kernel", "feros-x86_64.elf", b"k"), ("disk", "disk.nximg", b"d"), ("gui", "gui.nximg", b"g")], None, &[1; 32]);
        let m = Manifest::parse(&t).unwrap();
        let c = slot_boot_cfg('B', &m);
        assert!(c.contains("multiboot2 /feros/B/feros-x86_64.elf fer.slot=B ${fer_mode} ${fer_extra}\n"));
        assert!(c.contains("module2 /feros/B/disk.nximg disk\nmodule2 /feros/B/gui.nximg gui\nboot\n"));
        let t = crate::manifest::build_signed("20261203.1530", "0.26.0", 1 << 20, &[("kernel", "feros-x86_64.elf", b"k"), ("gui", "gui.nximg", b"g"), ("grubefi", "grubx64.efi", b"G")], None, &[1; 32]);
        assert!(!slot_boot_cfg('A', &Manifest::parse(&t).unwrap()).contains("grubx64"), "C22.8: GRUB de reserva fora do boot.cfg");
        let g = grub_cfg();
        assert!(g.contains("save_env fer_try fer_trying") && g.contains("save_env fer_bad fer_trying") && g.contains("export fer_boot"));
    }
}
