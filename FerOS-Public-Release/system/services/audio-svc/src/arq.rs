//! Arquivos pequenos de diagnóstico em `/downloads` (os mesmos que a interface gravava antes da C21).
use fer_rt::sys;

pub fn save_text(path: &str, text: &str) {
    let _ = sys::mkdir("/downloads");
    let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { return; }
    let b = text.as_bytes();
    let mut off = 0;
    while off < b.len() {
        let take = (b.len() - off).min(1024);
        if sys::write(fd as u64, &b[off..off + take]) <= 0 { break; }
        off += take;
    }
    sys::close(fd as u64);
}

pub fn load_text(path: &str) -> Option<alloc::string::String> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let mut buf = [0u8; 64];
    let n = sys::read(fd as u64, &mut buf);
    sys::close(fd as u64);
    if n < 0 { return None; }
    Some(alloc::string::String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}
