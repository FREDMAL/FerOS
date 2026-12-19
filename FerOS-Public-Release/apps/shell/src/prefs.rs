//! C22.4: **preferências que sobrevivem ao reinício**. Antes, a foto usada como papel de parede nunca ia para o disco
//! (só o índice de um predefinido), brilho e volume voltavam ao padrão em todo boot e um arquivo de configuração gravado
//! pela metade (energia cortada no meio) virava "sem configuração". Agora:
//!
//! - cada arquivo de configuração tem uma cópia `.bak`, gravada depois do principal; se o principal sumir ou vier vazio
//!   ou ilegível, vale a cópia;
//! - a foto do papel de parede vai para `/downloads/wallpaper-a.qoi` ou `-b.qoi` (QOI, sem perdas; alternando, em pedaços
//!   por volta do laço) e só depois o índice "foto" aponta para ela;
//! - brilho e volume vão para `/config/preferencias.cfg`, um pouco depois da última mudança (não a cada passo do
//!   arraste);
//! - antes de desligar ou reiniciar, a interface pede ao kernel para descarregar o cache dos discos (`flush_disks`).
use alloc::{format, string::String, vec::Vec};
use fer_core::gfx::Canvas;
use fer_rt::{println, sys};

pub const PREFS_FILE: &str = fer_rt::paths::PREFS;
/// Pedaço de cada `write`: a escrita segura a trava do kernel, então um arquivo grande vai em partes.
const CHUNK: usize = 32 << 10;

fn bak(path: &str) -> String { format!("{}.bak", path) }

/// Grava `data` inteiro em `path` (cria, trunca). `false` se algo falhou.
pub fn write_all(path: &str, data: &[u8]) -> bool {
    let _ = sys::mkdir("/downloads");
    let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { println!("[prefs] nao consegui abrir {} para gravar (errno {})", path, -fd); return false; }
    let mut off = 0;
    let mut ok = true;
    while off < data.len() {
        let take = (data.len() - off).min(CHUNK);
        let n = sys::write(fd as u64, &data[off..off + take]);
        if n <= 0 { ok = false; break; }
        off += n as usize;
    }
    ok &= sys::close(fd as u64) >= 0;
    if !ok { println!("[prefs] gravacao de {} falhou em {} de {} bytes", path, off, data.len()); }
    ok
}

/// Lê o arquivo inteiro (até `max` bytes). `None` se não existe ou passa do teto.
pub fn read_all(path: &str, max: usize) -> Option<Vec<u8>> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let mut out = Vec::new();
    if let Ok((_, len)) = sys::stat(path) {
        if len as usize > max { sys::close(fd as u64); return None; }
        let _ = out.try_reserve_exact(len as usize);
    }
    let mut buf = alloc::vec![0u8; CHUNK];
    loop {
        let n = sys::read(fd as u64, &mut buf);
        if n <= 0 { break; }
        out.extend_from_slice(&buf[..n as usize]);
        if out.len() > max { sys::close(fd as u64); return None; }
    }
    sys::close(fd as u64);
    Some(out)
}

/// Antes de desligar/reiniciar: o cache de escrita de cada disco (eMMC, NVMe, ATA) vai para a mídia. Pelo `SYS_BLK_IO`
/// (flush), que roda no trabalhador de E/S do kernel como qualquer gravação.
pub fn flush_disks(why: &str) {
    let t0 = sys::time_ms();
    let mut out = String::new();
    for dev in 0..4u32 {
        let r = sys::blk_flush(dev);
        if r == 0 { out.push_str(&format!(" {}=ok", dev)); }
        else if r != -19 && r != -2 && r != -6 { out.push_str(&format!(" {}=erro{}", dev, r)); }
    }
    println!("[prefs] discos descarregados antes de {} em {} ms:{}", why, sys::time_ms().saturating_sub(t0), if out.is_empty() { " nenhum disco" } else { &out });
}

/// Grava uma configuração (texto curto): o principal e depois a cópia `.bak`.
pub fn save_cfg(path: &str, text: &str) -> bool {
    let a = write_all(path, text.as_bytes());
    let b = write_all(&bak(path), text.as_bytes());
    a || b
}

/// Lê uma configuração: o principal; se sumiu, veio vazio ou não é texto, a cópia `.bak`.
pub fn load_cfg(path: &str, max: usize) -> Option<String> {
    let good = |b: Vec<u8>| String::from_utf8(b).ok().filter(|t| !t.trim().is_empty());
    if let Some(t) = read_all(path, max).and_then(good) { return Some(t); }
    let t = read_all(&bak(path), max).and_then(good)?;
    println!("[prefs] {} vazio ou ilegivel: usando a copia {}.bak", path, path);
    Some(t)
}

/// A foto vai alternando entre dois arquivos (`wallpaper-a.qoi` / `wallpaper-b.qoi`): a nova é gravada no que NÃO está
/// em uso e só depois `wallpaper.cfg` passa a apontar para ela. Energia cortada no meio = continua a foto anterior.
pub fn wall_img_path(tag: char) -> &'static str { if tag == 'b' { fer_rt::paths::WALLPAPER_B } else { fer_rt::paths::WALLPAPER_A } }

/// `wallpaper.cfg`: `índice` de um predefinido, ou `COUNT a|b` para a foto. Devolve `(índice, arquivo da foto)`.
pub fn parse_wall_cfg(t: &str) -> Option<(usize, char)> {
    let mut w = t.split_whitespace();
    let i = w.next()?.parse::<usize>().ok()?;
    let tag = match w.next() { Some("b") => 'b', _ => 'a' };
    Some((i, tag))
}

/// Gravação da foto do papel de parede em pedaços, uma parte por volta do laço da tela: um arquivo de alguns MB de uma
/// vez seguraria a tela (e o toque) por centenas de ms no eMMC (e segundos no QEMU).
pub struct WallWriter { data: Vec<u8>, off: usize, fd: i64, pub tag: char, t0: u64, dims: (usize, usize) }

impl WallWriter {
    /// Codifica a foto (reduzida se for maior que a tela, girada ou não) e abre o arquivo livre. `cur` = o em uso.
    pub fn start(img: &Canvas, screen: (usize, usize), cur: Option<char>) -> Option<WallWriter> {
        let t0 = sys::time_ms();
        let side = screen.0.max(screen.1).max(64);
        let small;
        let src = if img.w * img.h > side * side * 2 { small = fer_core::shell::cover_image(img, side, side); &small } else { img };
        let Some(data) = fer_core::qoi::encode(src.w, src.h, &src.px) else { println!("[prefs] foto do papel de parede {}x{}: nao codificou", src.w, src.h); return None; };
        let tag = if cur == Some('a') { 'b' } else { 'a' };
        let path = wall_img_path(tag);
        let _ = sys::mkdir("/downloads");
        let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
        if fd < 0 { println!("[prefs] nao consegui abrir {} (errno {})", path, -fd); return None; }
        println!("[prefs] papel de parede (foto {}x{}): {} bytes codificados em {} ms; gravando em {}", src.w, src.h, data.len(), sys::time_ms().saturating_sub(t0), path);
        Some(WallWriter { data, off: 0, fd, tag, t0, dims: (src.w, src.h) })
    }
    /// Grava até `budget` bytes. `Some(ok)` quando terminou (arquivo fechado).
    pub fn step(&mut self, budget: usize) -> Option<bool> {
        let end = (self.off + budget.max(512)).min(self.data.len());
        while self.off < end {
            let take = (end - self.off).min(CHUNK);
            let n = sys::write(self.fd as u64, &self.data[self.off..self.off + take]);
            if n <= 0 { println!("[prefs] gravacao da foto falhou em {} de {} bytes", self.off, self.data.len()); self.close(); return Some(false); }
            self.off += n as usize;
        }
        if self.off < self.data.len() { return None; }
        let ok = sys::close(self.fd as u64) >= 0;
        self.fd = -1;
        println!("[prefs] papel de parede (foto {}x{}) gravado: {} bytes em {} ms{}", self.dims.0, self.dims.1, self.data.len(), sys::time_ms().saturating_sub(self.t0), if ok { "" } else { " (FALHOU no fechamento)" });
        Some(ok)
    }
    /// Termina de uma vez (antes de desligar/reiniciar).
    pub fn finish(&mut self) -> bool { loop { if let Some(ok) = self.step(usize::MAX / 2) { return ok; } } }
    fn close(&mut self) { if self.fd >= 0 { sys::close(self.fd as u64); self.fd = -1; } }
}

impl Drop for WallWriter { fn drop(&mut self) { self.close(); } }

/// A foto do papel de parede gravada (`None` se não existe ou está estragada).
pub fn load_wall_image(tag: char) -> Option<Canvas> {
    let t0 = sys::time_ms();
    let path = wall_img_path(tag);
    let b = read_all(path, 64 << 20)?;
    let Some((w, h, px)) = fer_core::qoi::decode(&b) else { println!("[prefs] {} estragado ({} bytes): papel de parede padrao", path, b.len()); return None; };
    let mut c = Canvas::new(w, h);
    c.px = px;
    println!("[prefs] papel de parede (foto {}x{}) lido de {} em {} ms", w, h, path, sys::time_ms().saturating_sub(t0));
    Some(c)
}

pub use fer_core::prefs::Prefs;

pub fn load_prefs() -> Option<Prefs> { load_cfg(PREFS_FILE, 256).and_then(|t| Prefs::parse(&t)) }

/// Grava brilho e volume quando param de mudar (regra em `fer_core::prefs::Debounce`).
pub struct PrefsSaver { d: fer_core::prefs::Debounce }

impl PrefsSaver {
    pub fn new(loaded: Option<Prefs>) -> PrefsSaver { PrefsSaver { d: fer_core::prefs::Debounce::new(loaded) } }
    /// Chamado a cada volta com os valores de agora; grava se pararam de mudar.
    pub fn tick(&mut self, now: Prefs, now_ms: u64) {
        if let Some(p) = self.d.tick(now, now_ms) { self.save(p); }
    }
    /// Antes de desligar/reiniciar: grava o que estiver esperando.
    pub fn flush(&mut self, now: Prefs) { if let Some(p) = self.d.unsaved(now) { self.save(p); } }
    fn save(&mut self, p: Prefs) {
        if save_cfg(PREFS_FILE, &p.to_text()) { self.d.saved(p); println!("[prefs] gravado: brilho {}% volume {}% estilo {}", p.brilho, p.volume, fer_core::theme::key(p.estilo)); }
    }
}

// ───────────── C22.4: teste de persistência (`fer.test.persist=1`, usado por tools/qemu/test-persist.py) ─────────────
const TEST_FILE: &str = fer_rt::paths::PERSIST_TEST;

fn fnv(px: &[u32]) -> u32 { px.iter().fold(0x811C_9DC5u32, |h, &p| (h ^ (p | 0xFF00_0000)).wrapping_mul(0x0100_0193)) }

/// A cada boot: conta o que voltou do disco, muda tudo pelos mesmos caminhos da interface e reinicia pelo `SYS_POWER`.
/// Boot 0 muda para um predefinido + brilho/volume/bloqueio; boot 1 confere e põe uma foto; boot 2 confere a foto.
pub struct PersistTest { boot: u32, at: u64, stage: u8 }

pub fn persist_test_on() -> bool {
    let mut b = [0u8; 1024];
    let n = sys::boot_info(&mut b);
    n > 0 && String::from_utf8_lossy(&b[..(n as usize).min(b.len())]).lines()
        .any(|l| l.strip_prefix("cmdline=").is_some_and(|c| c.split_whitespace().any(|w| w == "fer.test.persist=1")))
}

impl PersistTest {
    pub fn start(shell: &fer_core::shell::Shell, now: u64) -> Option<PersistTest> {
        if !persist_test_on() { return None; }
        let boot = load_cfg(TEST_FILE, 64).and_then(|t| t.trim().parse::<u32>().ok()).unwrap_or(0);
        let img = shell.wallpaper_image().map_or(String::from("-"), |c| format!("{}x{}/{:08x}", c.w, c.h, fnv(&c.px)));
        let p = Prefs::of(shell.brightness(), shell.volume());
        println!("[persist] boot {}: papel={} foto={} brilho={} volume={} apagar={}", boot, shell.wallpaper(), img, p.brilho, p.volume, shell.lock_cfg().blank);
        Some(PersistTest { boot, at: now + 4000, stage: 0 })
    }
    /// `true` quando é hora de reiniciar (o laço grava o que falta e chama `SYS_POWER`).
    pub fn tick(&mut self, shell: &mut fer_core::shell::Shell, now: u64) -> bool {
        if now < self.at { return false; }
        match self.stage {
            0 => {
                save_cfg(TEST_FILE, &format!("{}\n", self.boot + 1));
                match self.boot {
                    0 => {
                        shell.set_wallpaper(3);
                        shell.set_brightness(0.42);
                        shell.set_volume(0.27);
                        shell.set_lock_cfg(fer_core::shell::LockCfg { blank: 9, ..shell.lock_cfg() });
                        println!("[persist] mudou: papel=3 brilho=42 volume=27 apagar=9");
                    }
                    1 => {
                        let (w, h) = (640, 400);
                        let mut c = Canvas::new(w, h);
                        for (i, p) in c.px.iter_mut().enumerate() {
                            let (x, y) = (i % w, i / w);
                            *p = 0xFF00_0000 | ((x * 255 / w) as u32) << 16 | ((y * 255 / h) as u32) << 8 | ((x ^ y) & 0x3F) as u32;
                        }
                        println!("[persist] mudou: foto={}x{}/{:08x} brilho=77", w, h, fnv(&c.px));
                        shell.set_wallpaper_image(c);
                        shell.set_brightness(0.77);
                    }
                    _ => { println!("[persist] fim (boot {})", self.boot); self.stage = 9; return false; }
                }
                // o brilho grava sozinho 1,5 s depois de parar de mudar: espera mais que isso antes de reiniciar
                self.stage = 1;
                self.at = now + 3000;
                false
            }
            1 => { self.stage = 2; println!("[persist] reiniciando pelo SYS_POWER"); true }
            _ => false,
        }
    }
}
