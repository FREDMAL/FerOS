//! O pedaço do `touch.rs` da interface que os diagnósticos usam: gravar um arquivo de texto em /downloads.
use fer_rt::sys;

pub fn save_text(path: &str, text: &str) {
    let _ = sys::mkdir("/downloads");
    let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { fer_rt::println!("[wifi-diag] nao consegui gravar {} (errno {})", path, -fd); return; }
    let b = text.as_bytes();
    let mut off = 0;
    while off < b.len() {
        let take = (b.len() - off).min(1024);
        if sys::write(fd as u64, &b[off..off + take]) <= 0 { break; }
        off += take;
    }
    sys::close(fd as u64);
}
