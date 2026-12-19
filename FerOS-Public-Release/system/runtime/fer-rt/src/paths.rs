//! C22.8: caminhos do estado do sistema.
//!
//! Configurações ficam em `/config` (estado do sistema); `/downloads` fica só para arquivos da pessoa e para os
//! relatórios de diagnóstico. Até a C22.7 os `.cfg` ficavam em `/downloads`: [`migrate`] move cada um na primeira
//! inicialização (copia, confere o tamanho e só então apaga o antigo), então uma queda no meio não perde nada.
//!
//! A parte pura (nomes e decisão de migrar) é testada no host; a cópia usa as syscalls do runtime.

/// Pasta das configurações.
pub const CONFIG_DIR: &str = "/config";
/// Pasta antiga (C14–C22.7).
pub const LEGACY_DIR: &str = "/downloads";

/// Monta `/config/<nome>` em tempo de compilação (os nomes abaixo são as únicas configurações do sistema).
macro_rules! cfg_path { ($n:literal) => { concat!("/config/", $n) }; }

pub const PREFS: &str = cfg_path!("preferencias.cfg");
pub const DISPLAY: &str = cfg_path!("display.cfg");
pub const SLEEP: &str = cfg_path!("sleep.cfg");
pub const VIDEO: &str = cfg_path!("video.cfg");
pub const WALLPAPER: &str = cfg_path!("wallpaper.cfg");
pub const WALLPAPER_A: &str = cfg_path!("wallpaper-a.qoi");
pub const WALLPAPER_B: &str = cfg_path!("wallpaper-b.qoi");
pub const DESKTOP_SESSION: &str = cfg_path!("desktop-session.cfg");
pub const VIDEOS_LIB: &str = cfg_path!("videos.cfg");
pub const IMAGENS: &str = cfg_path!("imagens.cfg");
pub const VIDEOS_PROC: &str = cfg_path!("videos-processo.cfg");
pub const NUCLEOS: &str = cfg_path!("nucleos.cfg");
pub const NAVEGADOR: &str = cfg_path!("navegador.cfg");
pub const ARQUIVOS: &str = cfg_path!("arquivos.cfg");
pub const TELA: &str = cfg_path!("tela.cfg");
pub const ROTACAO: &str = cfg_path!("rotacao.cfg");
pub const WIFI: &str = cfg_path!("wifi.cfg");
pub const SOM: &str = cfg_path!("som.cfg");
/// C24: cookies persistentes do navegador (só o `net-svc` lê e grava; o navegador em sandbox não alcança /config).
pub const COOKIES: &str = cfg_path!("cookies.txt");
/// C25: modo de energia, economia automática e o painel com a tela apagada (`perfil=… auto=… painel=…`).
pub const ENERGIA: &str = cfg_path!("energia.cfg");
pub const PERSIST_TEST: &str = cfg_path!("persist-teste.cfg");

/// Tudo o que [`migrate`] move de `/downloads` para `/config` (o `.bak` de cada um vai junto).
pub const MIGRATED: [&str; 18] = [
    PREFS, DISPLAY, SLEEP, VIDEO, WALLPAPER, WALLPAPER_A, WALLPAPER_B, DESKTOP_SESSION, VIDEOS_LIB, IMAGENS,
    VIDEOS_PROC, NUCLEOS, NAVEGADOR, ARQUIVOS, TELA, ROTACAO, PERSIST_TEST, SOM,
];

/// Nome do arquivo (`/config/x.cfg` -> `x.cfg`).
pub fn file_name(path: &str) -> &str { path.rsplit('/').next().unwrap_or(path) }

/// Caminho antigo do mesmo arquivo (`/config/x.cfg` -> `/downloads/x.cfg`).
pub fn legacy_of(path: &str, out: &mut [u8; 96]) -> usize {
    let mut n = 0;
    for part in [LEGACY_DIR, "/", file_name(path)] {
        for &b in part.as_bytes() { if n < out.len() { out[n] = b; n += 1; } }
    }
    n
}

/// O que fazer com um arquivo: só migra se o antigo existe e o novo não (nunca sobrescreve o que já está em
/// `/config`; se os dois existem, o antigo é sobra de uma migração interrompida depois da cópia e só é apagado).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step { Nothing, Move, DropOld }

pub fn decide(old_exists: bool, new_exists: bool) -> Step {
    match (old_exists, new_exists) { (true, false) => Step::Move, (true, true) => Step::DropOld, _ => Step::Nothing }
}

/// Resultado de [`migrate`] para o log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report { pub moved: u32, pub dropped: u32, pub failed: u32 }

#[cfg(all(feature = "rt", not(test)))]
mod io {
    use crate::{abi, sys};
    extern crate alloc;
    use alloc::vec::Vec;

    pub fn exists(p: &str) -> bool { sys::stat(p).is_ok() }

    pub fn read(p: &str) -> Option<Vec<u8>> {
        let fd = sys::open(p, abi::O_READ);
        if fd < 0 { return None; }
        let mut out = Vec::new();
        let mut buf = alloc::vec![0u8; 32 << 10];
        loop {
            let n = sys::read(fd as u64, &mut buf);
            if n <= 0 { break; }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > (64 << 20) { break; }
        }
        sys::close(fd as u64);
        Some(out)
    }

    pub fn write(p: &str, data: &[u8]) -> bool {
        let fd = sys::open(p, abi::O_WRITE | abi::O_CREATE | abi::O_TRUNC);
        if fd < 0 { return false; }
        let mut ok = true;
        for c in data.chunks(32 << 10) { if sys::write(fd as u64, c) != c.len() as i64 { ok = false; break; } }
        sys::close(fd as u64);
        ok && sys::stat(p).map(|(_, size)| size as usize == data.len()).unwrap_or(false)
    }
}

/// Move as configurações antigas para `/config`. Idempotente: na segunda vez não há nada a fazer.
#[cfg(all(feature = "rt", not(test)))]
pub fn migrate() -> Report {
    let _ = crate::sys::mkdir(CONFIG_DIR);
    let mut r = Report::default();
    let mut bak_new = [0u8; 100];
    for p in MIGRATED {
        for bak in [false, true] {
            let mut old = [0u8; 96];
            let n = legacy_of(p, &mut old);
            let mut old_s = [0u8; 100];
            old_s[..n].copy_from_slice(&old[..n]);
            let mut m = n;
            let mut nm = p.len();
            bak_new[..nm].copy_from_slice(p.as_bytes());
            if bak { old_s[m..m + 4].copy_from_slice(b".bak"); m += 4; bak_new[nm..nm + 4].copy_from_slice(b".bak"); nm += 4; }
            let (Ok(old_p), Ok(new_p)) = (core::str::from_utf8(&old_s[..m]), core::str::from_utf8(&bak_new[..nm])) else { continue };
            match decide(io::exists(old_p), io::exists(new_p)) {
                Step::Nothing => {}
                Step::DropOld => { let _ = crate::sys::unlink(old_p); r.dropped += 1; }
                Step::Move => match io::read(old_p) {
                    Some(d) if io::write(new_p, &d) => { let _ = crate::sys::unlink(old_p); r.moved += 1; }
                    _ => r.failed += 1,
                },
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c228_todas_as_configs_ficam_em_config() {
        for p in MIGRATED.iter().chain([WIFI].iter()) {
            assert!(p.starts_with("/config/"), "{p}");
            assert!(!p.contains("/downloads"), "{p}");
        }
        let mut seen = std::collections::HashSet::new();
        for p in MIGRATED { assert!(seen.insert(p), "repetido {p}"); }
    }

    #[test]
    fn c228_caminho_antigo() {
        let mut b = [0u8; 96];
        let n = legacy_of(WALLPAPER, &mut b);
        assert_eq!(core::str::from_utf8(&b[..n]).unwrap(), "/downloads/wallpaper.cfg");
        assert_eq!(file_name(PREFS), "preferencias.cfg");
    }

    #[test]
    fn c228_migracao_nunca_sobrescreve() {
        assert_eq!(decide(true, false), Step::Move);
        assert_eq!(decide(true, true), Step::DropOld);
        assert_eq!(decide(false, true), Step::Nothing);
        assert_eq!(decide(false, false), Step::Nothing);
    }
}
