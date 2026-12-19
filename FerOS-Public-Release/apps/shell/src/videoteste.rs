//! C22.5: teste do tempo para o vídeo começar (`fer.test.video=1`, usado por tools/qemu/test-video-disco.py).
//! Copia `grande.mp4` do pendrive para `/downloads` (o disco do sistema instalado), mede quanto levaria ler o arquivo
//! inteiro (o que a interface fazia antes do primeiro quadro, até a C22.4) e toca pelo app Vídeos; o player mostra
//! no serial "[fer] video: primeiro quadro na tela N ms depois do clique".
use alloc::{format, string::String, vec::Vec};
use fer_rt::{println, sys};

/// O arquivo: `/downloads/grande.mp4`, ou o nome de `fer.test.video.arq=` (C22.7: `grande.webm`, VP8).
fn dst() -> String {
    let mut b = [0u8; 1024];
    let n = sys::boot_info(&mut b);
    let arq = if n > 0 { String::from_utf8_lossy(&b[..(n as usize).min(b.len())]).lines().find_map(|l| l.strip_prefix("cmdline=").and_then(|c| c.split_whitespace().find_map(|w| w.strip_prefix("fer.test.video.arq=").map(String::from)))) } else { None };
    format!("/downloads/{}", arq.unwrap_or_else(|| String::from("grande.mp4")))
}

pub struct VideoTest { dst: String, stage: u8, at: u64, src: String, len: u64, off: u64, fd: i64, fails: u32, waiting: bool,
    /// C22.9: `fer.test.video.ritmo=1`: só toca até o fim (nada de ler o arquivo inteiro no meio: atrapalharia a cadência)
    ritmo: bool }

fn cmd_has(w: &str) -> bool {
    let mut b = [0u8; 1024];
    let n = sys::boot_info(&mut b);
    n > 0 && String::from_utf8_lossy(&b[..(n as usize).min(b.len())]).lines().any(|l| l.strip_prefix("cmdline=").is_some_and(|c| c.split_whitespace().any(|x| x == w)))
}

pub fn on() -> bool {
    let mut b = [0u8; 1024];
    let n = sys::boot_info(&mut b);
    n > 0 && String::from_utf8_lossy(&b[..(n as usize).min(b.len())]).lines()
        .any(|l| l.strip_prefix("cmdline=").is_some_and(|c| c.split_whitespace().any(|w| w == "fer.test.video=1")))
}

impl VideoTest {
    pub fn start(now: u64) -> Option<VideoTest> { on().then(|| VideoTest { dst: dst(), stage: 0, at: now + 3000, src: String::new(), len: 0, off: 0, fd: -1, fails: 0, waiting: false, ritmo: cmd_has("fer.test.video.ritmo=1") }) }

    pub fn tick(&mut self, shell: &mut fer_core::shell::Shell, usb: &mut crate::usb::Usb, now: u64) {
        if now < self.at { return; }
        match self.stage {
            0 => {
                if sys::stat(self.dst.as_str()).is_ok_and(|(_, l)| l > 0) { println!("[vteste] {} ja no disco", self.dst.as_str()); self.stage = 2; return; }
                let Some(v) = usb.volume_names().first().cloned() else { self.at = now + 500; return };
                // C27.5: `fer.test.video.usb=1`: toca do próprio pendrive (a interface serve os blocos ao FerMedia)
                let usb_direto = cmd_has("fer.test.video.usb=1");
                // C27.7: `fer.test.video.estol=1`: o pendrive trava 6 s e falha 5 vezes no meio do vídeo
                if usb_direto && cmd_has("fer.test.video.estol=1") { crate::video::ESTOL.store(1, core::sync::atomic::Ordering::Relaxed); println!("[vteste] estol armado"); }
                self.src = if usb_direto { format!("/usb/{}/{}", v, self.dst.rsplit('/').next().unwrap_or("grande.mp4")) } else { format!("/usb/{}/grande.mp4", v) };
                let Ok((_, len)) = usb.u_stat(&self.src) else { self.at = now + 500; return };
                if usb_direto { println!("[vteste] {} ja no disco", self.src); self.dst = self.src.clone(); self.len = len; self.stage = 2; return; }
                let _ = sys::mkdir("/downloads");
                self.fd = sys::open(self.dst.as_str(), fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
                self.len = len;
                println!("[vteste] copiando {} ({} bytes) para {}", self.src, len, self.dst.as_str());
                self.stage = 1;
            }
            1 => {
                let mut buf: Vec<u8> = alloc::vec![0u8; 128 << 10];
                let want = ((self.len - self.off) as usize).min(buf.len());
                match usb.u_read_at(&self.src, self.off, &mut buf[..want]) {
                    Ok(n) if n > 0 => { let w = sys::write(self.fd as u64, &buf[..n]); if w <= 0 { println!("[vteste] gravacao falhou"); self.stage = 9; return; } self.off += n as u64; }
                    r => {
                        self.fails += 1;
                        println!("[vteste] leitura do pendrive em {} falhou ({:?}); tentativa {}", self.off, r.err(), self.fails);
                        if self.fails >= 20 { self.stage = 9; } else { self.at = now + 300; }
                        return;
                    }
                }
                if self.off >= self.len { sys::close(self.fd as u64); self.fd = -1; println!("[vteste] copiado"); self.stage = 2; self.at = now + 1000; }
            }
            2 => {
                // o player não decodifica atrás da tela de bloqueio: o teste do QEMU desbloqueia antes
                if shell.screen() == fer_core::shell::Screen::Lock { if !self.waiting { println!("[vteste] esperando desbloquear"); self.waiting = true; } self.at = now + 300; return; }
                println!("[vteste] tocando {}", self.dst.as_str());
                shell.vids_play_path(self.dst.as_str());
                self.stage = if self.ritmo { 4 } else { 3 };
                self.at = now + 20_000;
            }
            3 => {
                // o que a interface fazia ANTES do primeiro quadro até a C22.4: o arquivo inteiro do disco para a RAM
                // (medido depois, com o vídeo já tocando, para não atrapalhar a medida dele)
                let t0 = sys::time_ms();
                let n = crate::prefs::read_all(self.dst.as_str(), 1 << 30).map_or(0, |v| v.len());
                println!("[vteste] ler o arquivo inteiro ({} bytes) do disco: {} ms (o atraso de antes)", n, sys::time_ms().saturating_sub(t0));
                self.stage = 4;
            }
            _ => {}
        }
    }
}
