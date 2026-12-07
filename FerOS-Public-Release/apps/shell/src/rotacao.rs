//! C22: **sensor de rotação pelo `input-svc`**. O driver do Intel ISH (acelerômetro) saiu da interface e roda no
//! `input-svc` junto com o toque; aqui ficam só a preferência do usuário (`/downloads/rotacao.cfg`) e a aplicação na tela
//! das rotações que o serviço manda. O diagnóstico (`/downloads/sensor-diag.txt`) é gravado pelo serviço.
use crate::touch;
use alloc::format;
use alloc::string::String;
use fer_core::shell::Shell;

pub const CFG: &str = "/downloads/rotacao.cfg";

pub struct Rotacao { changes: u32 }

fn cfg_get(key: &str) -> Option<String> {
    touch::load_text(CFG)?.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.strip_prefix('=')).map(|v| v.trim().into()))
}

/// Grava `chave=valor` em `/downloads/rotacao.cfg` preservando as outras linhas.
pub fn cfg_set(key: &str, val: &str) {
    let old = touch::load_text(CFG).unwrap_or_default();
    let mut out = String::new();
    for l in old.lines() {
        let k = l.trim().split('=').next().unwrap_or("");
        if !l.trim().is_empty() && k != key { out.push_str(l.trim()); out.push('\n'); }
    }
    out.push_str(&format!("{}={}\n", key, val));
    touch::save_text(CFG, &out);
}

impl Rotacao {
    pub fn init(shell: &mut Shell) -> Rotacao {
        if cfg_get("auto").as_deref() == Some("0") { shell.set_auto_rotation(false); let _ = shell.take_auto_rotation_change(); }
        Rotacao { changes: 0 }
    }

    pub fn poll(&mut self, shell: &mut Shell, _now: u64) {
        let (has, rots) = touch::rotation_events();
        if let Some(h) = has { shell.set_rotation_sensor(h); }
        for r in rots { self.changes += 1; shell.sensor_rotation(r); }
    }
}
