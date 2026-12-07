//! C22.5 (ferramenta, ignorada): quantos blocos de 256 KiB a abertura e os primeiros segundos de áudio/vídeo de um
//! arquivo tocam (FER_ARQ=caminho cargo test -p mp3core --test c225_leituras -- --ignored --nocapture).
use mp3core::Source;
struct Count { d: Vec<u8>, blocks: std::collections::BTreeSet<u64>, calls: u64, bytes: u64, cache: Vec<u64>, misses: u64 }
impl Source for Count {
    fn len(&self) -> u64 { self.d.len() as u64 }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
        self.calls += 1;
        let s = (off as usize).min(self.d.len()); let n = (self.d.len() - s).min(buf.len());
        buf[..n].copy_from_slice(&self.d[s..s + n]); self.bytes += n as u64;
        let mut b = off / (256 << 10);
        while n > 0 && b <= (off + n as u64 - 1) / (256 << 10) {
            self.blocks.insert(b);
            if let Some(i) = self.cache.iter().position(|&x| x == b) { self.cache.remove(i); } else { self.misses += 1; if self.cache.len() >= 8 { self.cache.remove(0); } }
            self.cache.push(b); b += 1;
        }
        Ok(n)
    }
}
#[test]
#[ignore]
fn c225_leituras() {
    let p = std::env::var("FER_ARQ").unwrap();
    let mut c = Count { d: std::fs::read(&p).unwrap(), blocks: Default::default(), calls: 0, bytes: 0, cache: vec![], misses: 0 };
    let (_m, mut a) = mp3core::open_audio(&mut c).expect("audio");
    println!("open_audio: {} chamadas, {} bytes, {} blocos distintos, {} faltas no cache ({})", c.calls, c.bytes, c.blocks.len(), c.misses, a.format());
    let (c0, m0) = (c.calls, c.misses);
    let mut pcm = Vec::new(); let mut got = 0;
    while got < (a.rate() as usize) * 2 * 3 { let n = a.read(&mut c, &mut pcm, 2048); if n == 0 { break; } got += n; pcm.clear(); }
    println!("3 s de audio: {} chamadas, {} faltas no cache", c.calls - c0, c.misses - m0);
    let (c1, m1) = (c.calls, c.misses);
    let r = mp3core::video::open_why(&mut c);
    println!("abrir o video: ok={} {} chamadas, {} faltas no cache", r.is_ok(), c.calls - c1, c.misses - m1);
}
