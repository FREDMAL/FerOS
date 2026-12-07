//! Arquivo já na RAM compartilhado entre o player de vídeo e o de música: o vídeo lê o arquivo inteiro e o som do
//! mesmo arquivo (AAC/Opus/Vorbis) é tocado pelo pipeline de música. Antes cada um tinha a sua cópia — e o heap
//! (96 MiB, blocos em potência de 2) guardava duas vezes 32 MiB para um vídeo de 20 MiB. Aqui o 2º pega o mesmo `Rc`.
//! Só referências fracas ficam no registro: quando os dois soltam o arquivo, a memória volta.
//!
//! C22.5: o vídeo não lê mais o arquivo inteiro (lê aos pedaços, `crate::kfile`), então ninguém registra nada aqui;
//! `get` fica para quem ainda tiver o arquivo na RAM e devolve `None` no resto.
use alloc::rc::{Rc, Weak};
use alloc::string::String;
use alloc::vec::Vec;

static mut FILES: Vec<(String, Weak<Vec<u8>>)> = Vec::new();

fn files() -> &'static mut Vec<(String, Weak<Vec<u8>>)> {
    // SAFETY: a GUI tem um fio só e ninguém guarda esta referência além da chamada.
    unsafe { &mut *core::ptr::addr_of_mut!(FILES) }
}

/// Os bytes de `path`, se alguém ainda os tem na RAM.
pub fn get(path: &str) -> Option<Rc<Vec<u8>>> {
    let f = files();
    f.retain(|(_, w)| w.strong_count() > 0);
    f.iter().find(|(p, _)| p == path).and_then(|(_, w)| w.upgrade())
}
