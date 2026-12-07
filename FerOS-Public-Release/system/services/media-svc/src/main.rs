//! **media-svc** — o FerMedia Engine em Ring 3.
//!
//! A GUI (player, navegador, apps) pede um vídeo; este processo escolhe o motor (GPU Intel VDBox ou CPU), decodifica
//! em superfícies de **memória compartilhada** e avisa "quadro i pronto". A GUI só apresenta: nunca decodifica nada
//! enquanto este serviço está de pé (se ele não subir, a GUI volta a decodificar sozinha, como antes da C3.126).
//!
//! Os bytes do arquivo vêm pela GUI (o driver USB vive lá e o arquivo do sistema já está na RAM dela para o som): o
//! motor pede blocos de 1 MiB numa janela compartilhada (`K_READ`/`K_READ_DONE`).
//!
//! Privilégios: `CAP_PCI` (achar a GPU e mapear a BAR0), `CAP_DMA` (memória compartilhada contígua, que a GPU lê pela
//! GGTT), `CAP_IPC` e `CAP_FS` (ler `/downloads/fermedia.txt`). Sem framebuffer, sem entrada. Sem IOMMU, a GPU alcança
//! a RAM inteira: este processo é confiável pelo que ele programa nela (como o `net-svc` com a placa de rede).
#![no_std]
#![no_main]
extern crate alloc;

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use fermedia::caps::{self, Backend, Engine, HwCaps, HwState, StreamInfo};
use fermedia::gen9::{self, avc::{RowStores, SurfGpu}, hwavc::{self, DecodeError, HwAvc}, hwvp9::{self, HwVp9, Vp9Bufs}, GgttWindow, HwError, Platform, Vcs, BATCH_BYTES, BATCH_SLOTS, RING_BYTES};
use fermedia::proto::{self, Frame, Opened, OpenAsm};
use fermedia::surface::{Pool, SurfDesc};
use fermedia::vpe::{self, Reorder};
use mp3core::video::{self as mv, VideoStream};
use mp3core::{mkv, mp4, Source};
use fer_rt::{println, sys};

mod present;

fer_rt::entry!(main);

const CFG: &str = "/downloads/fermedia.txt";
const IO_BYTES: usize = proto::IO_BLOCK as usize;
/// Blocos de 1 MiB guardados do arquivo (o demuxer volta um pouco às vezes).
const CACHE_BLOCKS: usize = 6;
/// Superfícies de saída: fila de prontos da GUI (3) + o mostrado + reordenação + folga.
/// C3.179: 8 -> 10. A fila agora tem a reordenação (3), o mostrado e o que o plano por hardware ainda varre (2), a fila
/// de prontos e a do nó de saída: com 8 sobravam ~2 para o decodificador correr à frente, e qualquer engasgo (leitura do
/// pendrive) deixava o vídeo para trás do som. Não mais que 10: a tabela de memória compartilhada do kernel tem 64 pedaços
/// para todos (decodificador, GUI, App Server); se não der, abre com menos (mínimo 4).
const OUT_SURFACES: usize = 10;
/// Janela de reordenação (ordem de decodificação → exibição) do caminho de GPU: quadros B com pirâmide precisam de 2.
const REORDER_GPU: usize = 3;
/// Janela da GGTT do vídeo: 256 MiB (4K com DPB inteiro cabe).
const GGTT_PAGES: usize = 65536;

// ───────────────────────── memória compartilhada (arena) ─────────────────────────

#[derive(Clone, Copy)]
struct Shm { va: u64, phys: u64, len: usize }
impl Shm {
    fn bytes(&self) -> &'static mut [u8] { unsafe { core::slice::from_raw_parts_mut(self.va as *mut u8, self.len) } }
}

/// O kernel só devolve memória compartilhada quando o processo termina: os pedaços são reaproveitados de vídeo em vídeo.
#[derive(Default)]
struct Arena { chunks: Vec<(Shm, bool)> }
impl Arena {
    fn get(&mut self, len: usize) -> Option<Shm> {
        let len = len.div_ceil(4096) * 4096;
        if let Some(c) = self.chunks.iter_mut().filter(|c| !c.1 && c.0.len >= len).min_by_key(|c| c.0.len) { c.1 = true; return Some(c.0); }
        let pages = (len / 4096) as u32;
        match sys::shm_alloc(pages) {
            Ok((va, phys)) => { let s = Shm { va, phys, len }; self.chunks.push((s, true)); Some(s) }
            Err(e) => { println!("[fermedia] memoria compartilhada: {} KiB recusados (errno {})", len >> 10, e); None }
        }
    }
    fn put(&mut self, s: Shm) { if let Some(c) = self.chunks.iter_mut().find(|c| c.0.va == s.va) { c.1 = false; } }
    fn total(&self) -> usize { self.chunks.iter().map(|c| c.0.len).sum() }
}

/// C3.176: `clflushopt` (Skylake em diante, CPUID.7.0:EBX[23]) quando houver: as descargas não se serializam entre si
/// (o `clflush` espera uma terminar para começar a próxima); o `mfence` antes e depois mantém a ordem com a GPU.
static CLFLUSHOPT: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(2);
fn has_clflushopt() -> bool {
    use core::sync::atomic::Ordering::Relaxed;
    match CLFLUSHOPT.load(Relaxed) {
        2 => {
            // SEGURANCA: CPUID existe em todo x86-64; a folha 7 so e lida se a maxima a permitir
            #[allow(unused_unsafe)] // em toolchains mais antigos o __cpuid ainda e unsafe
            let ok = unsafe { core::arch::x86_64::__cpuid(0).eax >= 7 && core::arch::x86_64::__cpuid_count(7, 0).ebx & (1 << 23) != 0 };
            CLFLUSHOPT.store(ok as u8, Relaxed);
            println!("[fermedia] descarga do cache das superficies: {}", if ok { "clflushopt" } else { "clflush" });
            ok
        }
        v => v == 1,
    }
}

fn clflush(p: *const u8, len: usize) {
    let mut a = (p as usize) & !63;
    let end = p as usize + len;
    let opt = has_clflushopt();
    unsafe {
        core::arch::x86_64::_mm_mfence();
        if opt {
            while a < end { core::arch::asm!("clflushopt [{0}]", in(reg) a, options(nostack, preserves_flags)); a += 64; }
        } else {
            while a < end { core::arch::x86_64::_mm_clflush(a as *const u8); a += 64; }
        }
        core::arch::x86_64::_mm_mfence();
    }
}

// ───────────────────────── ligação com o cliente ─────────────────────────

struct Msg { from: u32, kind: u16, p: Vec<u8> }

struct Link { client: Option<u32>, io: Option<Shm>, inbox: VecDeque<Msg> }
impl Link {
    /// Envia uma mensagem com espera limitada. `false` significa que o destinatário
    /// não aceitou a mensagem; o chamador continua responsável por desfazer a posse
    /// de qualquer recurso que ainda não tenha sido transferido.
    fn send(&self, kind: u16, p: &[u8]) -> bool {
        let Some(c) = self.client else { return false };
        let mut tries = 0;
        while sys::send(c, kind, p) < 0 {
            if tries >= 200 { return false; }
            tries += 1;
            sys::sleep_ms(1);
        }
        true
    }
    fn note(&self, text: &str) { for c in proto::text_chunks(text) { let _ = self.send(proto::K_NOTE, &c); } }
    fn fail(&self, text: &str) { for c in proto::text_chunks(text) { let _ = self.send(proto::K_FAIL, &c); } }
    fn take(msg: &[u8; 72], n: i64) -> Msg {
        let len = (n.max(0) as usize).min(64);
        Msg { from: u32::from_le_bytes([msg[0], msg[1], msg[2], msg[3]]), kind: u16::from_le_bytes([msg[4], msg[5]]), p: msg[8..8 + len].to_vec() }
    }
}

/// O arquivo em blocos: pedidos à GUI (pendrive) ou, C22.7, lidos direto do disco do sistema (`fd`).
struct Cache { blocks: Vec<(u32, Vec<u8>, u64)>, tick: u64, fd: i64 }
impl Drop for Cache { fn drop(&mut self) { if self.fd >= 0 { sys::close(self.fd as u64); self.fd = -1; } } }

/// C22.7: um bloco direto do arquivo (o FerMedia tem CAP_FS). Antes a GUI lia o bloco no fio da tela, 256 KiB por
/// volta do laço: com o FerOS instalado, isso era o disco segurando a tela no meio do vídeo (quadros atrasados).
fn read_block_fs(fd: i64, b: u32, len: u64, v: &mut Vec<u8>) -> usize {
    let off = b as u64 * proto::IO_BLOCK;
    if off >= len { return 0; }
    let want = (proto::IO_BLOCK.min(len - off)) as usize;
    v.resize(want, 0);
    if sys::lseek(fd as u64, off as i64, 0) != off as i64 { v.clear(); return 0; }
    let mut got = 0;
    while got < want {
        let n = sys::read(fd as u64, &mut v[got..want]);
        if n <= 0 { break; }
        got += n as usize;
    }
    v.truncate(got);
    got
}
struct ProxySrc<'a> { link: &'a mut Link, cache: &'a mut Cache, len: u64 }
impl ProxySrc<'_> {
    fn fetch(&mut self, b: u32) -> Option<usize> {
        const READ_TIMEOUT_MS: u64 = 2_000;
        let io = self.link.io?;
        if !self.link.send(proto::K_READ, &proto::encode_read(b, io.va)) {
            println!("[fermedia] K_READ bloco {} nao foi aceito pela GUI", b);
            return None;
        }
        let started = sys::time_ms();
        let mut msg = [0u8; 72];
        loop {
            let n = sys::recv_nowait(&mut msg);
            if n >= 0 {
                let m = Link::take(&msg, n);
                if m.kind == proto::K_READ_DONE {
                    if let Some((blk, got)) = proto::decode_read_done(&m.p) {
                        if blk == b { return Some(got as usize); }
                    }
                    // Resposta de outro bloco: não pode satisfazer esta leitura.
                    continue;
                }
                // Fechar/abrir outro no meio: desiste desta leitura e deixa o evento
                // para o laço principal processar.
                let abort = m.kind == proto::K_CLOSE || m.kind == proto::K_OPEN_PATH;
                self.link.inbox.push_back(m);
                if abort { return None; }
            } else if sys::time_ms().saturating_sub(started) >= READ_TIMEOUT_MS {
                println!("[fermedia] timeout de {} ms esperando K_READ_DONE do bloco {}", READ_TIMEOUT_MS, b);
                return None;
            } else {
                // Não bloqueia indefinidamente o serviço. O laço volta a consultar
                // a porta e pode desistir se a GUI fechar ou trocar de arquivo.
                sys::sleep_ms(1);
            }
        }
    }
}
impl Source for ProxySrc<'_> {
    fn len(&self) -> u64 { self.len }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> Result<usize, ()> {
        let mut done = 0;
        while done < buf.len() {
            let pos = off + done as u64;
            if pos >= self.len { break; }
            let b = (pos / proto::IO_BLOCK) as u32;
            self.cache.tick += 1;
            let i = match self.cache.blocks.iter().position(|c| c.0 == b) {
                Some(i) => i,
                None => {
                    let mut v = if self.cache.blocks.len() >= CACHE_BLOCKS {
                        let k = (0..self.cache.blocks.len()).min_by_key(|&k| self.cache.blocks[k].2).unwrap();
                        let mut v = self.cache.blocks.swap_remove(k).1; v.clear(); v
                    } else { Vec::new() };
                    if self.cache.fd >= 0 {
                        read_block_fs(self.cache.fd, b, self.len, &mut v);
                    } else {
                        let got = self.fetch(b).ok_or(())?;
                        let io = self.link.io.ok_or(())?;
                        v.extend_from_slice(&io.bytes()[..got.min(io.len)]);
                    }
                    if v.is_empty() { break; }
                    self.cache.blocks.push((b, v, self.cache.tick));
                    self.cache.blocks.len() - 1
                }
            };
            self.cache.blocks[i].2 = self.cache.tick;
            let blk = &self.cache.blocks[i].1;
            let o = (pos - b as u64 * proto::IO_BLOCK) as usize;
            if o >= blk.len() { break; }
            let n = (blk.len() - o).min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&blk[o..o + n]);
            done += n;
        }
        Ok(done)
    }
}

// ───────────────────────── GPU ─────────────────────────

/// O que existe da GPU neste aparelho (descoberto uma vez).
struct GpuDev { caps: HwCaps, regs: sys::MmioRegion, table_bytes: usize,
    /// C3.130: endereco PCI (para a MSI), se a interrupcao pode ser usada (fermedia.txt sem `irq=0`) e se esta ligada.
    bdf: u16, irq_allowed: bool, irq: bool }

struct Plat<'a> { regs: &'a mut sys::MmioRegion, ring: Shm, hws: Shm, batch: [Shm; BATCH_SLOTS], bits: [Shm; BATCH_SLOTS], map: &'a [(u64, Shm)], irq: bool }
impl Plat<'_> {
    /// Endereço da CPU para um endereço gráfico (os pedaços mapeados na janela da GGTT).
    fn cpu(&self, gpu: u64, len: usize) -> Option<*mut u8> {
        self.map.iter().find(|(g, s)| gpu >= *g && gpu + len as u64 <= *g + s.len as u64).map(|(g, s)| (s.va + (gpu - g)) as *mut u8)
    }
}
impl Platform for Plat<'_> {
    fn rd(&mut self, off: usize) -> u32 { self.regs.read32(off).unwrap_or(0xFFFF_FFFF) }
    fn wr(&mut self, off: usize, v: u32) { let _ = self.regs.write32(off, v); }
    fn now_ms(&mut self) -> u64 { sys::time_ms() }
    fn pause(&mut self) { sys::sleep_ms(0); }
    fn ring_write(&mut self, dw: usize, data: &[u32]) {
        let p = (self.ring.va as *mut u32).wrapping_add(dw);
        for (k, &v) in data.iter().enumerate() { unsafe { core::ptr::write_volatile(p.add(k), v) }; }
        clflush(p as *const u8, data.len() * 4);
    }
    fn batch_write(&mut self, slot: usize, data: &[u32]) {
        let p = self.batch[slot].va as *mut u32;
        for (k, &v) in data.iter().enumerate() { unsafe { core::ptr::write_volatile(p.add(k), v) }; }
        clflush(p as *const u8, data.len() * 4);
    }
    fn hws_read(&mut self, dw: usize) -> u32 {
        let p = (self.hws.va as *const u32).wrapping_add(dw);
        clflush(p as *const u8, 4);
        unsafe { core::ptr::read_volatile(p) }
    }
    fn bits_write(&mut self, slot: usize, data: &[u8]) {
        let d = &mut self.bits[slot].bytes()[..data.len()];
        d.copy_from_slice(data);
        clflush(d.as_ptr(), d.len());
    }
    fn mem_write(&mut self, gpu: u64, data: &[u8]) {
        if let Some(p) = self.cpu(gpu, data.len()) { unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len()) }; clflush(p, data.len()); }
    }
    fn mem_read(&mut self, gpu: u64, out: &mut [u8]) {
        if let Some(p) = self.cpu(gpu, out.len()) { clflush(p, out.len()); unsafe { core::ptr::copy_nonoverlapping(p, out.as_mut_ptr(), out.len()) }; }
    }
    /// C3.130: dorme ate a GPU avisar (MSI) em vez de girar `sleep_ms(0)`. Reconhece a interrupcao no GT ao acordar.
    fn wait_irq(&mut self, ms: u64) -> bool {
        // sem interrupcao: dorme 1 ms (com o relogio de 1 ms da C3.130, e 1 ms mesmo). Girar `sleep_ms(0)` aqui faria
        // centenas de milhares de syscalls por segundo disputando a trava global com a GUI.
        if !self.irq || IRQ_BROKEN.load(core::sync::atomic::Ordering::Relaxed) { sys::sleep_ms(1); return false; }
        let r = sys::irq_wait(ms);
        if r < 0 { sys::sleep_ms(1); return false; }
        if r == 0 { IRQ_TIMEOUTS.fetch_add(1, core::sync::atomic::Ordering::Relaxed); return false; }
        let regs = &mut *self.regs;
        let mut io = |o: usize, v: Option<u32>| match v { Some(v) => { let _ = regs.write32(o, v); 0 } None => regs.read32(o).unwrap_or(0) };
        gen9::user_irq_ack(&mut io);
        irq_storm_guard(&mut io);
        true
    }
}

/// C3.130: estatistica e protecao da interrupcao da GPU. Se ela "chega" sem parar (algo pendente que ninguem reconhece),
/// o media-svc desliga e volta a consultar a cerca como antes.
static IRQ_WAKES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static IRQ_TIMEOUTS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static IRQ_BROKEN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static IRQ_WIN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static IRQ_WIN_N: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
fn irq_storm_guard(io: &mut dyn FnMut(usize, Option<u32>) -> u32) {
    use core::sync::atomic::Ordering::Relaxed;
    IRQ_WAKES.fetch_add(1, Relaxed);
    let now = sys::time_ms();
    if now.saturating_sub(IRQ_WIN.load(Relaxed)) >= 100 { IRQ_WIN.store(now, Relaxed); IRQ_WIN_N.store(0, Relaxed); }
    // um video a 60 qps acorda ~60-120 vezes por segundo; mais de 2000 em 100 ms e interrupcao presa
    if IRQ_WIN_N.fetch_add(1, Relaxed) > 2000 {
        gen9::user_irq_disable(io);
        IRQ_BROKEN.store(true, Relaxed);
        println!("[fermedia] interrupcao da GPU disparando sem parar: desligada, voltando a consultar a cerca");
    }
}

/// Decodificador de hardware do vídeo (H.264 pelo MFX, VP9 pelo HCP).
enum HwDec { Avc(HwAvc), Vp9(HwVp9) }
impl HwDec {
    fn desc(&self) -> SurfDesc { match self { HwDec::Avc(d) => d.pool.desc, HwDec::Vp9(d) => d.pool.desc } }
    fn output_done(&mut self, s: usize) { match self { HwDec::Avc(d) => d.output_done(s), HwDec::Vp9(d) => d.output_done(s) } }
    fn flush(&mut self) { match self { HwDec::Avc(d) => d.flush(), HwDec::Vp9(d) => d.flush() } }
}

/// Uma amostra do contêiner (MP4 ou WebM), em ordem de decodificação.
#[derive(Clone, Copy)]
struct Smp { off: u64, len: u32, pts: i64, key: bool }

/// Imagem na GPU: superfície, cerca, tempo da amostra, se aparece, se é chave.
#[derive(Clone, Copy)]
struct InFlight { surface: usize, fence: u32, pts: i64, show: bool, key: bool, submitted_ms: u64 }

/// C3.197: prazo do watchdog sem bloquear a thread do media-svc esperando a cerca.
const GPU_FENCE_TIMEOUT_MS: u64 = 500;
const GPU_FENCE_TIMEOUT_TEXT: &str = "GPU: VDBox sem progresso por 500 ms (watchdog; reinicializando e continuando por software)";

/// Recursos de GPU de um vídeo.
struct GpuVideo {
    ring: Shm, hws: Shm, batch: [Shm; BATCH_SLOTS], bits: [Shm; BATCH_SLOTS], work: Vec<Shm>, surf: Vec<Shm>, map: Vec<(u64, Shm)>,
    win: GgttWindow, vcs: Vcs, dec: HwDec,
    samples: Vec<Smp>, start: i64, timescale: u64, nal_len: usize, next: usize, inflight: VecDeque<InFlight>, verified: bool,
    /// C3.179: instante (µs) do último salto ao quadro-chave.
    last_jump_us: u64,
}

// ───────────────────────── vídeo ─────────────────────────

enum Dec { None, Cpu(VideoStream), Gpu(GpuVideo) }

#[derive(Default)]
struct BenchStats {
    cpu_decode_ms: u64, cpu_decode_calls: u64, cpu_pack_ms: u64, cpu_pack_frames: u64,
    gpu_submit_ms: u64, gpu_submit_calls: u64, gpu_detile_ms: u64, gpu_detile_frames: u64,
    gpu_wait_ms: u64, gpu_wait_calls: u64, gpu_late_frames: u64,
}
impl BenchStats {
    fn avg(total: u64, count: u64) -> u64 { if count == 0 { 0 } else { total / count } }
    fn report(&self, frames: u32, gpu_frames: u32, elapsed_ms: u64) {
        let fps_x100 = frames as u64 * 100_000 / elapsed_ms.max(1);
        println!("[fermedia-bench] quadros={} gpu={} tempo={}ms fps={}.{:02}", frames, gpu_frames, elapsed_ms, fps_x100 / 100, fps_x100 % 100);
        println!("[fermedia-bench] CPU decode+leitura: total={}ms chamadas={} media={}ms; pack I420: total={}ms quadros={} media={}ms",
            self.cpu_decode_ms, self.cpu_decode_calls, Self::avg(self.cpu_decode_ms, self.cpu_decode_calls),
            self.cpu_pack_ms, self.cpu_pack_frames, Self::avg(self.cpu_pack_ms, self.cpu_pack_frames));
        println!("[fermedia-bench] GPU submit+leitura: total={}ms chamadas={} media={}ms; detile/copia: total={}ms quadros={} media={}ms; watchdog fence: acumulado={}ms eventos={} media={}ms; descartados/ocultos={}",
            self.gpu_submit_ms, self.gpu_submit_calls, Self::avg(self.gpu_submit_ms, self.gpu_submit_calls),
            self.gpu_detile_ms, self.gpu_detile_frames, Self::avg(self.gpu_detile_ms, self.gpu_detile_frames),
            self.gpu_wait_ms, self.gpu_wait_calls, Self::avg(self.gpu_wait_ms, self.gpu_wait_calls), self.gpu_late_frames);
        println!("[fermedia-bench] orcamento por quadro: 1080p30=33ms, 1080p60=16ms; medias sao aproximadas (relogio ms)");
    }
}

struct Video {
    len: u64, cache: Cache, dec: Dec, info: StreamInfo, has_audio: bool,
    out: Pool, out_bufs: Vec<Shm>, reorder: Reorder<usize>, clock: f64, ended: bool, end_sent: bool, skip_before: i64,
    /// C3.177: endereço gráfico (GGTT) de cada superfície de saída, quando o plano de vídeo por hardware está ligado
    /// (`overlay=1` em /downloads/video.cfg). Vazio = só a CPU da GUI lê as superfícies.
    out_gtt: Vec<u32>,
    /// C3.179: relógio do áudio: instante real (µs) do último `K_CLOCK` e se ele está andando (mudou desde o anterior).
    clock_at_us: u64, clock_moving: bool,
    /// C3.179: sincronia: quadros pulados antes de decodificar (sem referência), saltos ao quadro-chave, atraso atual (ms).
    sync_skipped: u64, sync_jumps: u64, sync_behind_ms: i64,
    /// C3.180: decodificador por software: tempo do último quadro produzido e do último salto.
    cpu_last_pts: f64, cpu_last_jump_us: u64,
    /// C3.199: seek pendente; o reposicionamento GPU só é aplicado depois que as fences antigas concluem.
    pending_seek: Option<(f64, bool)>,
    /// C3.201: epoch do Presenter que identifica as devoluções deste pool.
    present_epoch: i32,
    frames: u32, gpu_frames: u32, t_start: u64, bench: BenchStats,
}

struct RetiredOutput { epoch: i32, out: Pool, out_bufs: Vec<Shm> }

struct Svc {
    link: Link, arena: Arena, asm: OpenAsm, gpu: Option<GpuDev>, state: HwState, cur: Option<Video>, retired: Vec<RetiredOutput>, backend: Backend,
    /// C3.175: nó de saída de vídeo do Media Kit (thread de prioridade 100). `None` = caminho antigo (manda direto).
    pres: Option<present::Presenter>,
    /// C3.177: o que aconteceu com o vídeo atual (motor, conferência da GPU, troca para a CPU), para o diagnóstico.
    diag: Vec<String>,
    diag_ms: u64,
    /// C3.181: pulos pedidos pela GUI (exatos e previas do arraste da barra), para o diagnostico.
    seeks: u64,
    previews: u64,
}

const DIAG: &str = "/downloads/fermedia-diag.txt";

/// C3.130: `irq=0` em /downloads/fermedia.txt desliga a interrupcao da GPU (volta a consultar a cerca).
fn read_cfg_irq() -> bool {
    let fd = sys::open(CFG, fer_rt::abi::O_READ);
    if fd < 0 { return true; }
    let mut b = [0u8; 256];
    let n = sys::read(fd as u64, &mut b);
    sys::close(fd as u64);
    let t = core::str::from_utf8(&b[..n.max(0) as usize]).unwrap_or("");
    !t.lines().any(|l| l.trim() == "irq=0")
}

/// C3.175: `mediakit=0` em /downloads/fermedia.txt volta ao caminho antigo (sem o no de saida de video).
fn read_cfg_mediakit() -> bool {
    let fd = sys::open(CFG, fer_rt::abi::O_READ);
    if fd < 0 { return true; }
    let mut b = [0u8; 256];
    let n = sys::read(fd as u64, &mut b);
    sys::close(fd as u64);
    let t = core::str::from_utf8(&b[..n.max(0) as usize]).unwrap_or("");
    !t.lines().any(|l| l.trim() == "mediakit=0")
}

fn read_cfg() -> bool {
    let fd = sys::open(CFG, fer_rt::abi::O_READ);
    if fd < 0 { return true; }
    let mut b = [0u8; 256];
    let n = sys::read(fd as u64, &mut b);
    sys::close(fd as u64);
    let t = core::str::from_utf8(&b[..n.max(0) as usize]).unwrap_or("");
    !t.lines().any(|l| l.trim() == "gpu=0")
}

fn find_gpu() -> Option<GpuDev> {
    if sys::caps() & fer_rt::abi::CAP_PCI == 0 { return None; }
    let bdf = sys::pci_find(0x8086, 0x591E, 0);
    if bdf < 0 { return None; }
    let bdf = bdf as u16;
    let id = sys::pci_cfg(bdf, 0) as u32;
    let caps = caps::hw_caps((id >> 16) as u16)?;
    let cmd = sys::pci_cfg(bdf, 4) as u32;
    let gmch = sys::pci_cfg(bdf, 0x50) as u32;
    println!("[fermedia] GPU {:04x}:{:04x} {} cmd {:#x} GMCH {:#x} (GGTT {} MiB)", id & 0xFFFF, id >> 16, caps.name, cmd & 0xFFFF, gmch, gen9::ggtt_table_bytes(gmch) >> 20);
    if cmd & 2 == 0 { println!("[fermedia] GPU com a memoria desligada (cmd bit 1): fica tudo na CPU"); return None; }
    if cmd & 4 == 0 { println!("[fermedia] GPU sem bus-master (cmd bit 2): o VDBox nao alcanca a RAM; fica tudo na CPU"); return None; }
    let va = sys::mmio_map(bdf, 0);
    if va < 0 { println!("[fermedia] mmio_map da BAR0 falhou ({})", va); return None; }
    Some(GpuDev { caps, regs: unsafe { sys::MmioRegion::new(va as u64, gpucore::BAR0_LEN) }, table_bytes: gen9::ggtt_table_bytes(gmch), bdf, irq_allowed: read_cfg_irq(), irq: false })
}

impl Svc {
    /// C3.130: imagens na GPU e nada mais a fazer: dorme ate a GPU avisar (ou 2 ms); sem interrupcao, 1 ms.
    fn wait_gpu(&mut self) {
        let (Some(dev), Some(v)) = (self.gpu.as_mut(), self.cur.as_ref()) else { sys::sleep_ms(1); return };
        let Dec::Gpu(g) = &v.dec else { sys::sleep_ms(1); return };
        if !dev.irq || IRQ_BROKEN.load(core::sync::atomic::Ordering::Relaxed) { sys::sleep_ms(1); return; }
        let mut p = Plat { regs: &mut dev.regs, ring: g.ring, hws: g.hws, batch: g.batch, bits: g.bits, map: &g.map, irq: true };
        p.wait_irq(2);
        let (w, t) = (IRQ_WAKES.load(core::sync::atomic::Ordering::Relaxed), IRQ_TIMEOUTS.load(core::sync::atomic::Ordering::Relaxed));
        if (w + t) % 2000 == 1999 { println!("[fermedia] espera da GPU: {} acordadas pela interrupcao, {} pelo prazo de 2 ms", w, t); }
    }
}

fn state_code(s: HwState) -> u8 {
    match s { HwState::Absent => proto::GPU_ABSENT, HwState::Cold => proto::GPU_COLD, HwState::Ready => proto::GPU_READY, HwState::Failed(_) => proto::GPU_FAILED, HwState::Disabled => proto::GPU_DISABLED }
}

impl Svc {
    fn hello(&mut self, from: u32) {
        self.link.client = Some(from);
        if self.link.io.is_none() { self.link.io = self.arena.get(IO_BYTES); }
        let io = self.link.io.map_or((0, 0), |s| (s.va, s.len as u32));
        let text = match (self.state, &self.gpu) {
            (HwState::Failed(w), _) => String::from(w),
            (HwState::Disabled, _) => String::from("GPU desligada (fermedia.txt)"),
            (_, Some(g)) => alloc::format!("{}: VDBox (H.264 pela GPU)", g.caps.name),
            _ => String::from("sem GPU Intel: tudo por software"),
        };
        let _ = self.link.send(proto::K_STATE, &proto::encode_state(state_code(self.state), io.0, io.1, &text));
    }

    fn close(&mut self) {
        if self.cur.is_some() { self.diag.push(alloc::format!("{} ms: fechado", sys::time_ms())); self.write_diag(true); }
        if let Some(p) = self.pres.as_mut() { p.flush_pool(None, true); p.report(); }
        let Some(mut v) = self.cur.take() else { self.reap_retired(); return };
        if let Dec::Gpu(g) = core::mem::replace(&mut v.dec, Dec::None) { self.drop_gpu(g); }
        // Quadros já entregues ou ainda na fila do Presenter são tratados como pertencentes ao cliente.
        // Não devolver a memória ao Arena até chegar K_RELEASE ou a reciclagem do epoch antigo.
        v.out.flush_queued();
        if v.out.with_client() > 0 {
            self.retired.push(RetiredOutput { epoch: v.present_epoch, out: v.out, out_bufs: v.out_bufs });
            println!("[fermedia] sessao aposentada: epoch {} mantido ate liberar todas as superficies", v.present_epoch);
        } else {
            for b in v.out_bufs { self.arena.put(b); }
        }
        self.reap_retired();
    }

    fn reap_retired(&mut self) {
        let mut i = 0;
        while i < self.retired.len() {
            if self.retired[i].out.with_client() == 0 {
                let old = self.retired.swap_remove(i);
                for b in old.out_bufs { self.arena.put(b); }
                println!("[fermedia] epoch antigo {} totalmente liberado", old.epoch);
            } else { i += 1; }
        }
    }

    fn drop_gpu(&mut self, mut g: GpuVideo) {
        if let Some(dev) = self.gpu.as_mut() {
            let mut p = Plat { regs: &mut dev.regs, ring: g.ring, hws: g.hws, batch: g.batch, bits: g.bits, map: &g.map, irq: dev.irq };
            g.vcs.stop(&mut p);
            g.win.release(&mut p);
            let _ = gen9::forcewake_media(&mut p, false);
        }
        for s in [g.ring, g.hws].into_iter().chain(g.batch).chain(g.bits).chain(g.work).chain(g.surf) { self.arena.put(s); }
    }

    fn gpu_fail(&mut self, why: &'static str) {
        println!("[fermedia] GPU desligada nesta sessao: {}", why);
        self.state = HwState::Failed(why);
        self.link.note(why);
    }

    /// Abre o vídeo: perfil → rota → decodificador → pool de saída → OPENED.
    fn open(&mut self, path: String, len: u64, fd: i64) {
        let mut cache = Cache { blocks: Vec::new(), tick: 0, fd };
        let mut src = ProxySrc { link: &mut self.link, cache: &mut cache, len };
        // o que é o fluxo (perfil decide GPU ou CPU)
        let probe: Option<(StreamInfo, Option<mp4::VideoTrack>, f32, f32, bool)> = (|| {
            if let Some(m) = mkv::probe(&mut src) {
                let t = m.video()?.clone();
                let has_audio = m.audio().is_some_and(|a| a.codec == "A_OPUS" || a.codec == "A_VORBIS");
                let info = match t.codec.as_str() {
                    "V_VP8" => fermedia::probe::vp8(t.width, t.height),
                    "V_VP9" => {
                        let first = mkv::index(&mut src, t.number).and_then(|ix| ix.frames.first().copied());
                        let mut b = alloc::vec![0u8; 64];
                        if let Some(f) = first { let _ = src.read_at(f.off, &mut b); }
                        fermedia::probe::vp9(&b, t.width, t.height)
                    }
                    "V_AV1" => fermedia::probe::av1(t.width, t.height),
                    "V_MPEGH/ISO/HEVC" => fermedia::probe::hevc(&t.private, t.width, t.height),
                    _ => return None,
                };
                return Some((info, None, 0.0, 0.0, has_audio));
            }
            let tr = mp4::open_video(&mut src)?;
            let secs = tr.duration as f32 / tr.timescale.max(1) as f32;
            let fps = if secs > 0.0 { tr.samples.len() as f32 / secs } else { 0.0 };
            let info = if !tr.hevc.is_empty() { fermedia::probe::hevc(&tr.hevc, tr.width, tr.height) }
                else if tr.is_av1 { fermedia::probe::av1(tr.width, tr.height) }
                else { fermedia::probe::h264(tr.sps.first().map_or(&[][..], |v| &v[..]), tr.width, tr.height) };
            let has_audio = tr.has_audio;
            Some((info, Some(tr), secs, fps, has_audio))
        })();
        let Some((info, track, secs0, fps0, has_audio)) = probe else {
            // não é vídeo que eu conheça: a GUI tenta sozinha (só áudio, formatos antigos)
            self.link.fail("formato de vídeo que o FerMedia não conhece");
            return;
        };
        // C3.201: só aposenta a sessão atual depois de validar que o novo fluxo é reconhecível.
        self.close();
        if self.state == HwState::Cold && self.gpu.is_none() { self.state = HwState::Absent; }
        let route = caps::route(&info, self.gpu.as_ref().map(|g| &g.caps), self.state, self.backend);
        println!("[fermedia] {} {} {}x{} perfil {} {} bits -> {:?}: {}", path, info.codec.name(), info.width, info.height, info.profile, info.bit_depth, route.engine, route.why);
        self.link.note(route.why);
        let mut dec = None;
        if route.engine == Some(Engine::Gpu) {
            let r = match (info.codec, track.clone()) {
                (caps::Codec::H264, Some(tr)) => Some(self.open_gpu_avc(tr)),
                (caps::Codec::Vp9, None) => {
                    let mut src = ProxySrc { link: &mut self.link, cache: &mut cache, len };
                    let frames = mkv::probe(&mut src).and_then(|m| { let n = m.video()?.number; mkv::index(&mut src, n) });
                    frames.map(|ix| self.open_gpu_vp9(&ix.frames, info.width, info.height))
                }
                _ => None,
            };
            match r {
                Some(Ok(g)) => dec = Some(Dec::Gpu(g)),
                Some(Err(why)) => self.gpu_fail(why),
                None => {}
            }
        }
        if dec.is_none() {
            if route.engine.is_none() { self.link.fail(route.why); return; }
            let mut src = ProxySrc { link: &mut self.link, cache: &mut cache, len };
            match mv::open_why(&mut src) {
                Ok((_, st)) => dec = Some(Dec::Cpu(st)),
                Err(e) => { self.link.fail(&e); return; }
            }
        }
        let mut dec = dec.unwrap();
        let (secs, fps, w, h) = match &dec {
            Dec::Cpu(st) => (st.meta.secs, st.meta.fps, st.meta.width, st.meta.height),
            _ => (secs0, fps0, info.width, info.height),
        };
        // C3.177: NV12 no formato que o plano de video da Intel varre (UV em 4 KiB); a GUI le igual
        let desc = if matches!(dec, Dec::Gpu(_)) { SurfDesc::nv12_scanout(w, h) } else { SurfDesc::i420(w, h) };
        let n = if (w as u64) * (h as u64) > 2_100_000 { 7 } else { OUT_SURFACES };
        let mut out_bufs = Vec::new();
        for _ in 0..n { match self.arena.get(desc.size as usize) { Some(s) => out_bufs.push(s), None => break } }
        if out_bufs.len() < 4 {
            for b in out_bufs { self.arena.put(b); }
            if let Dec::Gpu(g) = dec { self.drop_gpu(g); }
            self.link.fail("sem memória compartilhada para as superfícies de saída");
            return;
        }
        // C3.177: plano de video por hardware: as superficies de saida entram na janela da GGTT (alinhadas a 256 KiB, o que
        // o plano linear do Gen9 exige) e cada quadro leva o endereco grafico; a GUI decide se usa
        let mut out_gtt = Vec::new();
        if read_cfg_overlay() {
            if let (Some(dev), Dec::Gpu(g)) = (self.gpu.as_mut(), &mut dec) {
                let mut p = Plat { regs: &mut dev.regs, ring: g.ring, hws: g.hws, batch: g.batch, bits: g.bits, map: &g.map, irq: dev.irq };
                for b in &out_bufs {
                    g.win.align_to(64);
                    match g.win.map(&mut p, b.phys, (desc.size as usize).div_ceil(4096)) {
                        Ok(a) if a < u32::MAX as u64 => out_gtt.push(a as u32),
                        _ => { out_gtt.clear(); println!("[fermedia] overlay: sem espaco na janela da GGTT; a GUI desenha o video"); break; }
                    }
                }
                if !out_gtt.is_empty() { println!("[fermedia] overlay: {} superficies na GGTT a partir de {:#x}", out_gtt.len(), out_gtt[0]); self.diag.push(alloc::format!("{} ms: overlay: superficies mapeadas na GGTT ({:#x}..)", sys::time_ms(), out_gtt[0])); }
            }
        }
        let engine = if matches!(dec, Dec::Gpu(_)) { proto::EngineKind::Gpu } else { proto::EngineKind::Cpu };
        let o = Opened { codec: info.codec, engine, width: w, height: h, secs, fps, has_audio, n: out_bufs.len() as u8, base: out_bufs[0].va, desc };
        println!("[fermedia] aberto: motor {:?}, {} superficies de saida de {} KiB, memoria compartilhada total {} MiB", engine, out_bufs.len(), desc.size >> 10, self.arena.total() >> 20);
        self.diag.clear();
        self.diag.push(alloc::format!("{} ms: aberto {}x{} {} pelo motor {:?} ({} superficies de saida)", sys::time_ms(), desc.width, desc.height, info.codec.name(), engine, out_bufs.len()));
        let _ = self.link.send(proto::K_OPENED, &o.encode());
        // VP9 já sai em ordem de exibição (o escondido não aparece): sem janela de reordenação
        let depth = if matches!(&dec, Dec::Gpu(g) if matches!(g.dec, HwDec::Vp9(_))) { 0 } else { REORDER_GPU };
        if let Some(p) = self.pres.as_mut() { p.flush(Some(0.0)); }
        let present_epoch = self.pres.as_ref().map_or(0, |p| p.epoch());
        self.cur = Some(Video { len, cache, dec, info, has_audio, out: Pool::new(out_bufs.len(), desc), out_bufs, reorder: Reorder::new(depth), clock: 0.0, ended: false, end_sent: false, skip_before: i64::MIN, frames: 0, gpu_frames: 0, t_start: sys::time_ms(), bench: BenchStats::default(), out_gtt, clock_at_us: 0, clock_moving: false, sync_skipped: 0, sync_jumps: 0, sync_behind_ms: 0, cpu_last_pts: 0.0, cpu_last_jump_us: 0, pending_seek: None, present_epoch });
    }

    /// O comum a todo vídeo pela GPU: anel, página de status, lotes, bitstream + os buffers do codec (`work`) e as
    /// superfícies, tudo na memória compartilhada e mapeado numa janela própria da GGTT; liga o anel (autoteste).
    /// Devolve os endereços gráficos dos buffers de trabalho e das superfícies.
    #[allow(clippy::type_complexity)]
    fn gpu_core(&mut self, work_sizes: &[usize], surf_size: usize, n: usize, bits_cap: usize, fill_uv: Option<u32>)
        -> Result<(Shm, Shm, [Shm; 2], [Shm; 2], Vec<Shm>, Vec<Shm>, Vec<(u64, Shm)>, GgttWindow, Vcs, Vec<u64>, Vec<u64>, [(u64, usize); 2]), &'static str> {
        let a = &mut self.arena;
        let mut got: Vec<Shm> = Vec::new();
        let mut take = |a: &mut Arena, len: usize| -> Option<Shm> { let s = a.get(len)?; got.push(s); Some(s) };
        let alloc = (|| -> Option<(Shm, Shm, [Shm; 2], [Shm; 2], Vec<Shm>, Vec<Shm>)> {
            let ring = take(a, RING_BYTES)?; let hws = take(a, 4096)?;
            let batch = [take(a, BATCH_BYTES)?, take(a, BATCH_BYTES)?];
            let bits = [take(a, bits_cap)?, take(a, bits_cap)?];
            let mut work = Vec::new();
            for &z in work_sizes { work.push(take(a, z.max(64))?); }
            let mut surf = Vec::new();
            for _ in 0..n { surf.push(take(a, surf_size)?); }
            Some((ring, hws, batch, bits, work, surf))
        })();
        let give_back = |a: &mut Arena, got: &[Shm]| for s in got { a.put(*s); };
        let Some((ring, hws, batch, bits, work, surf)) = alloc else { give_back(&mut self.arena, &got); return Err("GPU: sem memória compartilhada para o DPB") };
        for s in [ring, hws].iter().chain(work.iter()) { s.bytes().fill(0); clflush(s.va as *const u8, s.len); }
        if let Some(uv) = fill_uv {
            // monocromático: o decodificador não escreve o croma; cinza neutro (0x80) uma vez
            for sf in &surf { let b = sf.bytes(); let end = surf_size.min(b.len()); b[uv as usize..end].fill(0x80); clflush(sf.va as *const u8, sf.len); }
        }
        let Some(dev) = self.gpu.as_mut() else { give_back(&mut self.arena, &got); return Err("sem GPU") };
        let (bdf, irq_allowed, irq_was) = (dev.bdf, dev.irq_allowed, dev.irq);
        let mut p = Plat { regs: &mut dev.regs, ring, hws, batch, bits, map: &[], irq: dev.irq };
        let mut map: Vec<(u64, Shm)> = Vec::new();
        let mut irq_on = irq_was;
        let r = (|| -> Result<(GgttWindow, Vcs, Vec<u64>, Vec<u64>, [(u64, usize); 2]), HwError> {
            gen9::forcewake_media(&mut p, true)?;
            let table = TABLE.load(core::sync::atomic::Ordering::Relaxed);
            let mut win = GgttWindow::claim(&mut p, table, GGTT_PAGES.min(table / 8 / 2))?;
            let mut m = |p: &mut Plat, s: Shm| -> Result<u64, HwError> { let g = win.map(p, s.phys, s.len / 4096)?; map.push((g, s)); Ok(g) };
            let (rg, hg) = (m(&mut p, ring)?, m(&mut p, hws)?);
            let bg = [m(&mut p, batch[0])?, m(&mut p, batch[1])?];
            let sg = [m(&mut p, bits[0])?, m(&mut p, bits[1])?];
            let mut wg = Vec::new();
            for w in &work { wg.push(m(&mut p, *w)?); }
            let mut sv = Vec::new();
            for s in &surf { sv.push(m(&mut p, *s)?); }
            let vcs = Vcs::start(&mut p, rg, hg, bg)?;
            // C3.130: a GPU avisa cada imagem pronta por MSI (o kernel acorda o media-svc), em vez de consulta sem parar
            if irq_allowed && !IRQ_BROKEN.load(core::sync::atomic::Ordering::Relaxed) && (irq_on || sys::irq_attach(bdf) == 0) {
                let regs = &mut *p.regs;
                let mut io = |o: usize, v: Option<u32>| match v { Some(v) => { let _ = regs.write32(o, v); 0 } None => regs.read32(o).unwrap_or(0) };
                gen9::user_irq_enable(&mut io);
                irq_on = true;
            }
            Ok((win, vcs, wg, sv, [(sg[0], bits_cap), (sg[1], bits_cap)]))
        })();
        match r {
            Ok((win, vcs, wg, sv, bs)) => {
                println!("[fermedia] VDBox ligado: anel do VCS respondeu ao autoteste; GGTT {} paginas a partir de {:#x}; {} superficies de {} KiB; espera da GPU: {}", win.used_pages(), win.first * 4096, n, surf_size >> 10,
                    if irq_on { "interrupcao (MSI)" } else if !irq_allowed { "consulta (irq=0)" } else { "consulta (sem MSI)" });
                self.state = HwState::Ready;
                if let Some(d) = self.gpu.as_mut() { d.irq = irq_on; }
                Ok((ring, hws, batch, bits, work, surf, map, win, vcs, wg, sv, bs))
            }
            Err(e) => {
                let _ = gen9::forcewake_media(&mut p, false);
                give_back(&mut self.arena, &got);
                Err(e.text())
            }
        }
    }

    /// H.264 pelo MFX: DPB Tile-Y do tamanho codificado + vetores diretos por superfície + 4 row stores.
    fn open_gpu_avc(&mut self, track: mp4::VideoTrack) -> Result<GpuVideo, &'static str> {
        let sps = fermedia::h264::parse_sps(&fermedia::bits::unescape(track.sps.first().ok_or("H.264 sem SPS")?)).map_err(|_| "SPS ilegível")?;
        let (wm, hm) = (sps.width_mbs as u32, sps.height_mbs() as u32);
        let desc = SurfDesc::nv12_tiley(wm * 16, hm * 16);
        let n = hwavc::pool_size(sps.max_num_ref_frames);
        let rows = RowStores::sizes(wm);
        let dmv = gen9::avc::dmv_size(wm, hm) as usize;
        let mut work: Vec<usize> = rows.iter().map(|&z| z as usize).collect();
        for _ in 0..n { work.push(dmv); }
        let bits_cap = ((wm * hm * 256 * 3 / 2) as usize).clamp(1 << 20, 12 << 20);
        let (ring, hws, batch, bits, work_s, surf, map, win, vcs, wg, sv, bs) = self.gpu_core(&work, desc.size as usize, n, bits_cap, (sps.chroma_format_idc == 0).then_some(desc.uv_off))?;
        let rs = RowStores { intra: wg[0], deblock: wg[1], bsd_mpc: wg[2], mpr: wg[3] };
        let surf_gpu: Vec<SurfGpu> = (0..n).map(|i| SurfGpu { addr: sv[i], dmv: wg[4 + i] }).collect();
        let mut dec = HwAvc::new(desc, surf_gpu, rs, bs);
        for nal in track.sps.iter().chain(track.pps.iter()) { let _ = dec.put_param(nal); }
        let samples = track.samples.iter().map(|x| Smp { off: x.off, len: x.len, pts: x.pts, key: x.key }).collect();
        Ok(GpuVideo { ring, hws, batch, bits, work: work_s, surf, map, win, vcs, dec: HwDec::Avc(dec), samples, start: track.start, timescale: track.timescale.max(1) as u64, nal_len: track.nal_len.clamp(1, 4), next: 0, inflight: VecDeque::new(), verified: false, last_jump_us: 0 })
    }

    /// VP9 pelo HCP: 8 espaços de referência + atual + em trânsito; superfícies alinhadas ao superbloco (64).
    fn open_gpu_vp9(&mut self, frames: &[mkv::Frame], w: u32, h: u32) -> Result<GpuVideo, &'static str> {
        let desc = SurfDesc::nv12_tiley(w.div_ceil(64) * 64, h.div_ceil(64) * 64);
        let n = 12;
        let z = hwvp9::buf_sizes(desc.width, desc.height);
        let work: Vec<usize> = z.iter().map(|&x| x as usize).collect();
        let bits_cap = ((w * h) as usize).clamp(1 << 20, 12 << 20);
        let (ring, hws, batch, bits, work_s, surf, map, win, vcs, g, sv, bs) = self.gpu_core(&work, desc.size as usize, n, bits_cap, None)?;
        let bufs = Vp9Bufs { deblock_line: g[0], deblock_tile_line: g[1], deblock_tile_col: g[2], meta_line: g[3], meta_tile_line: g[4], meta_tile_col: g[5], hvd_line: g[6], hvd_tile: g[7], prob: g[8], seg_id: g[9], mv: [g[10], g[11]] };
        let dec = HwVp9::new(desc, sv, bufs, bs);
        let samples: Vec<Smp> = frames.iter().filter(|f| f.ts != i64::MIN).map(|f| Smp { off: f.off, len: f.len, pts: f.ts, key: f.key }).collect();
        let start = samples.iter().map(|x| x.pts).min().unwrap_or(0);
        Ok(GpuVideo { ring, hws, batch, bits, work: work_s, surf, map, win, vcs, dec: HwDec::Vp9(dec), samples, start, timescale: 1_000_000_000, nal_len: 4, next: 0, inflight: VecDeque::new(), verified: false, last_jump_us: 0 })
    }

    fn handle(&mut self, m: Msg) {
        match m.kind {
            proto::K_HELLO => self.hello(m.from),
            proto::K_OPEN_PATH => if let Some((path, src)) = self.asm.push(&m.p) {
                self.link.client = Some(m.from);
                match src {
                    proto::Source::Proxy { len } => self.open(path, len, -1),
                    // C22.7: arquivo do disco do sistema: o motor lê sozinho, a GUI não serve bytes (a tela nunca espera o disco)
                    proto::Source::Fs => match (sys::stat(&path), sys::open(&path, fer_rt::abi::O_READ)) {
                        (Ok((_, len)), fd) if fd >= 0 && len > 0 => { println!("[fermedia] lendo {} direto do disco ({} bytes)", path, len); self.open(path, len, fd) }
                        (_, fd) => { if fd >= 0 { sys::close(fd as u64); } self.link.fail("o FerMedia não conseguiu abrir o arquivo no disco") }
                    },
                }
            },
            proto::K_RELEASE => if let Some((i, g)) = proto::decode_release(&m.p) {
                let mut released = false;
                for old in &mut self.retired { if old.out.release(i as usize, g) { released = true; break; } }
                if !released { if let Some(v) = self.cur.as_mut() { let _ = v.out.release(i as usize, g); } }
                self.reap_retired();
            },
            proto::K_CLOCK => if let (Some((t, real)), Some(v)) = (proto::decode_clock(&m.p), self.cur.as_mut()) {
                // C3.179: guarda quando o relogio foi lido e se esta andando (para extrapolar entre os K_CLOCK)
                v.clock_moving = (t - v.clock).abs() > 1e-4;
                v.clock_at_us = real.unwrap_or_else(fer_rt::kernel_kit::system_time);
                v.clock = t;
                if let Some(p) = self.pres.as_mut() { p.clock(t, real); }
            },
            proto::K_SEEK => if let Some((t, preview)) = proto::decode_seek(&m.p) { self.seek(t, preview); },
            proto::K_CLOSE => self.close(),
            _ => {}
        }
    }

    /// C3.181: `preview` (o dedo arrastando a barra): entrega a partir do quadro-chave antes de `t`, que aparece na hora;
    /// os seguintes refinam ate `t` enquanto a GUI mantiver o relogio parado ali. Sem `preview`: so a partir de `t`.
    fn seek(&mut self, t: f64, preview: bool) {
        // C3.177: o grupo de superficies e o mesmo: o que estava na fila do no volta ao decodificador
        if let Some(p) = self.pres.as_mut() { p.flush_pool(Some(t), false); }
        self.seeks += 1;
        if preview { self.previews += 1; }
        let Some(v) = self.cur.as_mut() else { return };
        for i in v.reorder.clear() { v.out.done(i); }
        v.out.flush_queued();
        v.clock = t;
        v.cpu_last_pts = t;
        v.ended = false;
        v.end_sent = false;
        match &mut v.dec {
            Dec::None => { v.pending_seek = None; }
            Dec::Cpu(st) => {
                v.pending_seek = None;
                if preview { v.clock = st.seek_key(t as f32) as f64; } else { st.seek(t as f32) }
            }
            Dec::Gpu(_g) => {
                // C3.199: nunca esperar pela GPU dentro do handler IPC. Se chegarem vários
                // seeks durante o arraste, o último destino substitui o anterior.
                v.pending_seek = Some((t, preview));
                println!("[fermedia] seek GPU enfileirado: {:.3}s preview={} (aguardando fences)", t, preview);
            }
        }
    }

    /// Um passo de trabalho. `true` = andou (chama de novo logo); `false` = esperando GPU ou cliente.
    fn step(&mut self) -> bool {
        // C3.199: drena seek GPU incrementalmente. Não bloqueia o serviço nem libera
        // superfícies enquanto a VDBox ainda pode estar escrevendo nelas.
        let mut seek_gpu_hang = false;
        let mut seek_waiting = false;
        let mut seek_applied = false;
        if let Some(v) = self.cur.as_mut() {
            if let Some((target_s, preview)) = v.pending_seek {
                if let Dec::Gpu(g) = &mut v.dec {
                    if let Some(dev) = self.gpu.as_mut() {
                        let mut p = Plat { regs: &mut dev.regs, ring: g.ring, hws: g.hws, batch: g.batch, bits: g.bits, map: &g.map, irq: dev.irq };
                        while let Some(front) = g.inflight.front().copied() {
                            if front.fence != 0 && !g.vcs.done(&mut p, front.fence) {
                                let age = sys::time_ms().saturating_sub(front.submitted_ms);
                                if age >= GPU_FENCE_TIMEOUT_MS { seek_gpu_hang = true; }
                                seek_waiting = true;
                                break;
                            }
                            let done = g.inflight.pop_front().unwrap();
                            g.dec.output_done(done.surface);
                        }
                    } else {
                        // Um Dec::Gpu sem dispositivo associado é um estado inconsistente;
                        // não deixe o serviço dormir indefinidamente esperando uma fence impossível.
                        seek_gpu_hang = true;
                    }
                    if !seek_waiting && !seek_gpu_hang && g.inflight.is_empty() {
                        g.dec.flush();
                        let target = g.start + (target_s.max(0.0) * g.timescale as f64) as i64;
                        let k = g.samples.iter().enumerate().filter(|(_, smp)| smp.key && smp.pts <= target).map(|(i, _)| i).max().unwrap_or(0);
                        g.next = k;
                        v.skip_before = target;
                        if preview {
                            if let Some(smp) = g.samples.get(k) {
                                v.skip_before = smp.pts;
                                v.clock = (smp.pts - g.start) as f64 / g.timescale as f64;
                            }
                        }
                        v.pending_seek = None;
                        println!("[fermedia] seek GPU aplicado no quadro-chave {} para {:.3}s", k, target_s);
                        seek_applied = true;
                    }
                } else {
                    v.pending_seek = None;
                }
            }
        }
        if seek_gpu_hang {
            println!("[fermedia] watchdog durante seek: fence GPU não concluiu; migrando para software");
            self.fall_to_cpu(Some(GPU_FENCE_TIMEOUT_TEXT));
            return true;
        }
        if seek_waiting { sys::sleep_ms(1); return false; }
        if seek_applied { return true; }
        let Some(v) = self.cur.as_mut() else { return false };
        // C3.179: relogio do audio agora (extrapolado desde o ultimo K_CLOCK; `None` = parado/pausa)
        let now_us = fer_rt::kernel_kit::system_time();
        let av = v.clock_moving.then(|| fermedia::sync::extrapolate(v.clock, v.clock_at_us, now_us, true, 300_000));
        // manda o que já está em ordem
        // Mesmo sem superfície de saída livre, o watchdog precisa continuar verificando as cercas em voo.
        if v.out.free_count() == 0 && v.reorder.is_empty()
            && !matches!(&v.dec, Dec::Gpu(g) if !g.inflight.is_empty()) { return false; }
        let mut gpu_err: Option<&'static str> = None;
        let mut to_cpu = false;
        let worked = match &mut v.dec {
            Dec::None => false,
            Dec::Cpu(st) => {
                if v.out.free_count() == 0 || v.ended { false } else {
                    st.set_late(av.unwrap_or(v.clock));
                    // C3.180: o software nao acompanha (1080p no Pentium do Surface Go: ~6 qps): mais de 1 s atras do som,
                    // salta para o ultimo quadro-chave antes do relogio, em vez de ficar cada vez mais atrasado
                    if let Some(c) = av {
                        v.sync_behind_ms = ((c - v.cpu_last_pts) * 1000.0) as i64;
                        if c - v.cpu_last_pts > 1.0 && now_us.saturating_sub(v.cpu_last_jump_us) > 1_500_000 && st.catch_up(c) {
                            println!("[fermedia] sincronia (software): {:.1} s atras do som; salta para o quadro-chave", c - v.cpu_last_pts);
                            v.sync_jumps += 1;
                            v.cpu_last_jump_us = now_us;
                            v.cpu_last_pts = c;
                        }
                    }
                    let mut src = ProxySrc { link: &mut self.link, cache: &mut v.cache, len: v.len };
                    let decode_t0 = sys::time_ms();
                    let (frame, _ms, finished) = st.next_frame_step(&mut src, sys::time_ms);
                    if let Some((pts, _)) = &frame { v.cpu_last_pts = *pts as f64; }
                    v.bench.cpu_decode_ms = v.bench.cpu_decode_ms.saturating_add(sys::time_ms().saturating_sub(decode_t0));
                    v.bench.cpu_decode_calls += 1;
                    if let Some((pts, f)) = frame {
                        if let Some((i, gen)) = v.out.acquire() {
                            let pack_t0 = sys::time_ms();
                            vpe::pack_i420(&f.y, &f.u, &f.v, f.width, f.height, v.out_bufs[i].bytes(), &v.out.desc);
                            v.bench.cpu_pack_ms = v.bench.cpu_pack_ms.saturating_add(sys::time_ms().saturating_sub(pack_t0));
                            v.bench.cpu_pack_frames += 1;
                            let pts_us = (pts * 1e6) as i64;
                            if v.out.queue(i, pts_us) && v.out.give(i) {
                                if !deliver(&self.link, &self.pres, i, gen, pts_us, v.out_bufs[i].va, v.out_gtt.get(i).copied().unwrap_or(0)) {
                                    // O quadro não chegou ao Presenter nem à GUI: devolve
                                    // a superfície imediatamente para não esgotar o pool.
                                    v.out.release(i, gen);
                                    println!("[fermedia] K_FRAME nao entregue; superficie {} gen {} reciclada", i, gen);
                                }
                                v.frames += 1;
                            } else {
                                v.out.done(i);
                                println!("[fermedia] estado invalido ao enfileirar superficie {}", i);
                            }
                        }
                        st.recycle(f);
                    }
                    v.ended = finished;
                    true
                }
            }
            Dec::Gpu(g) => {
                let dev = self.gpu.as_mut().expect("GPU");
                let mut p = Plat { regs: &mut dev.regs, ring: g.ring, hws: g.hws, batch: g.batch, bits: g.bits, map: &g.map, irq: dev.irq };
                let mut moved = false;
                // 1. imagem pronta na GPU → saída (Tile-Y → NV12 linear)
                if let Some(&f) = g.inflight.front() {
                    let secs = (f.pts - g.start) as f64 / g.timescale as f64;
                    // C3.179: atrasado pelo relogio do audio extrapolado (na pausa, o ultimo valor com a folga antiga)
                    // C3.181: o primeiro quadro depois do pulo (o quadro-chave da previa do arraste, ou o alvo exato) nunca
                    // conta como atrasado pelo relogio: e ele que a GUI esta esperando para mostrar
                    let late = !f.show || (f.pts != v.skip_before && secs < av.map_or(v.clock - 0.25, |c| c - 0.15)) || f.pts < v.skip_before;
                    // sem superfície de saída livre, a imagem espera na GPU (não se perde quadro)
                    if (f.fence == 0 || g.vcs.done(&mut p, f.fence)) && (late || v.out.free_count() > 0) {
                        if late { v.bench.gpu_late_frames += 1; }
                        g.inflight.pop_front();
                        let sv = g.surf[f.surface];
                        let d = g.dec.desc();
                        if !late {
                            if let Some((i, _gen)) = v.out.acquire() {
                                let detile_t0 = sys::time_ms();
                                clflush(sv.va as *const u8, d.size as usize);
                                vpe::detile_nv12(sv.bytes(), &d, v.out_bufs[i].bytes(), &v.out.desc);
                                // C3.177: o plano de video le a memoria sem passar pelo cache da CPU: descarrega o que o detile escreveu
                                if !v.out_gtt.is_empty() { clflush(v.out_bufs[i].va as *const u8, v.out.desc.size as usize); }
                                v.bench.gpu_detile_ms = v.bench.gpu_detile_ms.saturating_add(sys::time_ms().saturating_sub(detile_t0));
                                v.bench.gpu_detile_frames += 1;
                                if !g.verified && f.key {
                                    match verify_first_frame(v.out_bufs[i].bytes(), &v.out.desc, &mut ProxySrc { link: &mut self.link, cache: &mut v.cache, len: v.len }) {
                                        Ok(mad) => { g.verified = true; println!("[fermedia] 1o quadro da GPU conferido com o decodificador por software: diferenca media {:.3}", mad); self.diag.push(alloc::format!("{} ms: 1o quadro da GPU conferido (diferenca media {:.3})", sys::time_ms(), mad)); }
                                        Err(why) => { gpu_err = Some(why); self.diag.push(alloc::format!("{} ms: 1o quadro da GPU RECUSADO na conferencia: {}", sys::time_ms(), why)); }
                                    }
                                }
                                v.reorder.push(f.pts, i);
                                v.gpu_frames += 1;
                            }
                        }
                        g.dec.output_done(f.surface);
                        moved = true;
                    }
                }
                // 2. manda a próxima amostra para a GPU (no máximo 2 em voo)
                // C3.179: muito atras do som -> salta para o proximo quadro-chave depois do relogio (antes de decodificar)
                if gpu_err.is_none() && g.next < g.samples.len() {
                    let secs_of = |i: usize| (g.samples[i].pts - g.start) as f64 / g.timescale as f64;
                    let next_s = secs_of(g.next);
                    if let Some(c) = av { v.sync_behind_ms = ((c - next_s) * 1000.0) as i64; }
                    let since = now_us.saturating_sub(g.last_jump_us) as f64 / 1e6;
                    let key = av.filter(|c| c - next_s > fermedia::sync::JUMP_BEHIND_S)
                        .and_then(|c| fermedia::sync::next_key_after(g.samples.len(), g.next + 1, c, |i| g.samples[i].key, secs_of));
                    // C3.200: não dispare seek automático durante a inicialização.
                    // O relógio do áudio pode avançar enquanto o primeiro quadro ainda está
                    // sendo aberto/decodificado; saltar nesse momento interrompe a primeira
                    // apresentação e pode criar um ciclo de flush/fence antes de haver vídeo.
                    // Depois de três quadros entregues e com o relógio efetivamente andando,
                    // o mecanismo de recuperação volta a poder atuar.
                    if v.frames >= 3 && v.clock_moving {
                        if let fermedia::sync::Action::JumpTo(k) = fermedia::sync::decide(next_s, av, false, key, since) {
                            for i in v.reorder.clear() { v.out.done(i); }
                            println!("[fermedia] sincronia: vídeo {:.2}s atrasado; enfileirando salto para {:.2}s", av.unwrap_or(0.0) - next_s, secs_of(k));
                            v.pending_seek = Some((secs_of(k), false));
                            g.last_jump_us = now_us;
                            v.sync_jumps += 1;
                            moved = true;
                        }
                    }
                }
                if gpu_err.is_none() && v.pending_seek.is_none() && g.inflight.len() < 2 && g.next < g.samples.len() && v.out.free_count() > 0 {
                    let submit_t0 = sys::time_ms();
                    let smp = g.samples[g.next];
                    let smp_s = (smp.pts - g.start) as f64 / g.timescale as f64;
                    let mut raw = alloc::vec![0u8; smp.len as usize];
                    let mut src = ProxySrc { link: &mut self.link, cache: &mut v.cache, len: v.len };
                    let ok = src.read_at(smp.off, &mut raw).is_ok_and(|n| n == raw.len());
                    if !ok { g.next += 1; }
                    else {
                        match &mut g.dec {
                            HwDec::Avc(dec) => {
                                let nals = fermedia::h264::split_length_prefixed(&raw, g.nal_len);
                                // C3.179: atras do som, o quadro que ninguem usa como referencia nem vai para a GPU
                                if fermedia::sync::decide(smp_s, av, fermedia::sync::h264_nonref(&nals), None, 0.0) == fermedia::sync::Action::SkipNonRef {
                                    g.next += 1;
                                    v.sync_skipped += 1;
                                    moved = true;
                                } else {
                                match dec.decode(&mut p, &mut g.vcs, &nals) {
                                    Ok(Some(s)) => { g.inflight.push_back(InFlight { surface: s.surface, fence: s.fence, pts: smp.pts, show: true, key: s.idr, submitted_ms: sys::time_ms() }); g.next += 1; moved = true; }
                                    Ok(None) => { g.next += 1; moved = true; }
                                    Err(DecodeError::NoSurface) => {}
                                    Err(DecodeError::Hw(e)) => gpu_err = Some(e.text()),
                                    Err(DecodeError::Stream(fermedia::h264::Error::Unsupported(w))) => { println!("[fermedia] {}: este vídeo continua no software", w); to_cpu = true; }
                                    Err(DecodeError::Stream(e)) => { println!("[fermedia] amostra {} com erro {:?}; pulada", g.next, e); g.next += 1; moved = true; }
                                    Err(DecodeError::TooBig) => { println!("[fermedia] amostra {} maior que o buffer de bitstream; software", g.next); to_cpu = true; }
                                }
                                }
                            }
                            HwDec::Vp9(dec) => {
                                // um pacote do WebM pode ter um superquadro (alt-ref escondido + o mostrado)
                                let frames = fermedia::vp9::split_superframe(&raw);
                                if frames.len() > dec.pool.free_count() { /* espera superfícies */ } else {
                                    for fr in frames {
                                        match dec.decode(&mut p, &mut g.vcs, fr) {
                                            Ok(o) => g.inflight.push_back(InFlight { surface: o.surface, fence: o.fence, pts: smp.pts, show: o.show, key: o.key, submitted_ms: sys::time_ms() }),
                                            Err(hwvp9::DecodeError::Hw(e)) => { gpu_err = Some(e.text()); break; }
                                            Err(hwvp9::DecodeError::Stream(fermedia::vp9::Error::Unsupported(w))) => { println!("[fermedia] {}: este vídeo continua no software", w); to_cpu = true; break; }
                                            Err(hwvp9::DecodeError::Stream(e)) => { println!("[fermedia] VP9 amostra {} com erro {:?}; pulada", g.next, e); break; }
                                            Err(hwvp9::DecodeError::NoSurface) => break,
                                            Err(hwvp9::DecodeError::TooBig) => { println!("[fermedia] VP9 amostra {} maior que o buffer; software", g.next); to_cpu = true; break; }
                                        }
                                    }
                                    g.next += 1;
                                    moved = true;
                                }
                            }
                        }
                    }
                    v.bench.gpu_submit_ms = v.bench.gpu_submit_ms.saturating_add(sys::time_ms().saturating_sub(submit_t0));
                    v.bench.gpu_submit_calls += 1;
                }
                // C3.197: watchdog assíncrono. O laço principal nunca fica preso em Vcs::wait por 500 ms;
                // cada passagem consulta a cerca e só declara travamento quando a idade real excede o prazo.
                if let Some(&f) = g.inflight.front() {
                    if f.fence != 0 && !g.vcs.done(&mut p, f.fence) {
                        let age = sys::time_ms().saturating_sub(f.submitted_ms);
                        if age >= GPU_FENCE_TIMEOUT_MS {
                            v.bench.gpu_wait_calls = v.bench.gpu_wait_calls.saturating_add(1);
                            v.bench.gpu_wait_ms = v.bench.gpu_wait_ms.saturating_add(age);
                            println!("[fermedia] watchdog: fence {} sem progresso ha {} ms; migrando para software", f.fence, age);
                            self.diag.push(alloc::format!("{} ms: watchdog GPU: fence {} sem progresso ha {} ms", sys::time_ms(), f.fence, age));
                            gpu_err = Some(GPU_FENCE_TIMEOUT_TEXT);
                        }
                    }
                }
                if g.next >= g.samples.len() && g.inflight.is_empty() { v.ended = true; }
                moved
            }
        };
        // ordem de exibição → cliente
        let v = self.cur.as_mut().unwrap();
        loop {
            let next = if v.ended { v.reorder.drain() } else { v.reorder.pop() };
            let Some((pts, i)) = next else { break };
            let pts_us = match &v.dec { Dec::Gpu(g) => (pts - g.start) * 1_000_000 / g.timescale as i64, _ => pts };
            let gen = v.out.slot(i).map_or(0, |s| s.gen);
            if v.out.queue(i, pts_us) && v.out.give(i) {
                if !deliver(&self.link, &self.pres, i, gen, pts_us, v.out_bufs[i].va, v.out_gtt.get(i).copied().unwrap_or(0)) {
                    v.out.release(i, gen);
                    println!("[fermedia] K_FRAME nao entregue; superficie {} gen {} reciclada", i, gen);
                }
                v.frames += 1;
            } else {
                v.out.done(i);
                println!("[fermedia] estado invalido ao enfileirar superficie {}", i);
            }
        }
        if v.ended && v.reorder.is_empty() && !v.end_sent {
            v.end_sent = true;
            let dt = sys::time_ms().saturating_sub(v.t_start).max(1);
            println!("[fermedia] fim: {} quadros ({} pela GPU) em {} ms", v.frames, v.gpu_frames, dt);
            let engine = if matches!(&v.dec, Dec::Gpu(_)) { "GPU" } else { "CPU" };
            // StreamInfo descreve codec/perfil/resolucao, mas o parser atual nao extrai FPS nominal do container.
            // O FPS medido de ponta a ponta e reportado logo abaixo por BenchStats::report.
            println!("[fermedia-bench] stream={} {}x{} nominal_fps=unknown engine={} audio={}",
                v.info.codec.name(), v.out.desc.width, v.out.desc.height, engine, v.has_audio);
            v.bench.report(v.frames, v.gpu_frames, dt);
            if let Some(p) = self.pres.as_ref() { p.report(); }
            let _ = self.link.send(proto::K_END, &[]);
        }
        if let Some(why) = gpu_err { self.fall_to_cpu(Some(why)); return true; }
        if to_cpu { self.fall_to_cpu(None); return true; }
        worked
    }

    /// A GPU falhou (ou o fluxo saiu do caminho de hardware): este vídeo continua no software a partir do relógio.
    fn fall_to_cpu(&mut self, hw_fail: Option<&'static str>) {
        self.diag.push(alloc::format!("{} ms: o video passou para o decodificador por SOFTWARE ({})", sys::time_ms(), hw_fail.unwrap_or("fluxo fora do que a GPU decodifica")));
        let Some(mut v) = self.cur.take() else { return };
        let gpu = match core::mem::replace(&mut v.dec, Dec::None) { Dec::Gpu(g) => g, other => { v.dec = other; self.cur = Some(v); return } };
        // as superficies serao refeitas: quadros na fila do no de saida nao valem mais
        if let Some(p) = self.pres.as_mut() { p.flush(Some(v.clock)); }
        if let Some(why) = hw_fail {
            if let Some(dev) = self.gpu.as_mut() {
                let mut p = Plat { regs: &mut dev.regs, ring: gpu.ring, hws: gpu.hws, batch: gpu.batch, bits: gpu.bits, map: &gpu.map, irq: dev.irq };
                let ok = gen9::reset_media(&mut p);
                println!("[fermedia] VDBox reiniciado ({})", if ok { "ok" } else { "sem confirmacao" });
            }
            self.gpu_fail(why);
        }
        self.drop_gpu(gpu);
        let mut src = ProxySrc { link: &mut self.link, cache: &mut v.cache, len: v.len };
        match mv::open_why(&mut src) {
            Ok((_, mut st)) => {
                st.seek(v.clock as f32);
                for i in v.reorder.clear() { v.out.done(i); }
                v.out.flush_queued();
                // as superfícies de saída eram NV12; o software entrega I420: avisa a geometria nova
                v.out_gtt.clear(); // a janela da GGTT foi devolvida com a GPU: o plano de video da GUI se desliga
                v.out = Pool::new(v.out.len(), SurfDesc::i420(v.info.width.max(1), v.info.height.max(1)));
                if v.out.desc.size as usize > v.out_bufs[0].len {
                    // I420 com passo alinhado pode passar do NV12 alocado: realoca
                    for b in core::mem::take(&mut v.out_bufs) { self.arena.put(b); }
                    for _ in 0..v.out.len() { if let Some(s) = self.arena.get(v.out.desc.size as usize) { v.out_bufs.push(s); } }
                    v.out = Pool::new(v.out_bufs.len(), v.out.desc);
                }
                let o = Opened { codec: v.info.codec, engine: proto::EngineKind::Cpu, width: st.meta.width, height: st.meta.height, secs: st.meta.secs, fps: st.meta.fps, has_audio: v.has_audio, n: v.out.len() as u8, base: v.out_bufs[0].va, desc: v.out.desc };
                let _ = self.link.send(proto::K_OPENED, &o.encode());
                v.dec = Dec::Cpu(st);
                v.ended = false;
                self.cur = Some(v);
            }
            Err(e) => { for b in v.out_bufs { self.arena.put(b); } self.link.fail(&e); }
        }
    }
}

impl Svc {
    /// C3.177: `/downloads/fermedia-diag.txt` a cada 3 s com vídeo aberto: motor, quadros, superfícies livres, relógio e
    /// o nó de saída. É o que diz, no aparelho, onde o vídeo parou.
    fn write_diag(&mut self, now_please: bool) {
        let now = sys::time_ms();
        if !now_please && (self.cur.is_none() || now.saturating_sub(self.diag_ms) < 3000) { return; }
        self.diag_ms = now;
        let retired_surfaces: usize = self.retired.iter().map(|r| r.out.with_client()).sum();
        let mut t = alloc::format!("FerMedia C3.201 - diagnostico do video ({} ms de funcionamento)\nGPU: {:?}\npulos pedidos pela GUI: {} ({} previas do arraste da barra)\nsessoes aposentadas: {} ({} superficies ainda com a GUI)\n", now, self.state, self.seeks, self.previews, self.retired.len(), retired_surfaces);
        if let Some(v) = self.cur.as_ref() {
            let engine = match &v.dec { Dec::Gpu(_) => "GPU (VDBox)", Dec::Cpu(_) => "CPU (software)", Dec::None => "nenhum" };
            t.push_str(&alloc::format!("motor: {}  {}x{}  quadros enviados {} (pela GPU {})  fim {}\nsuperficies de saida: {} livres de {}, {} com a GUI, {} na fila\nrelogio da GUI (ultimo K_CLOCK): {:.3} s\n",
                engine, v.out.desc.width, v.out.desc.height, v.frames, v.gpu_frames, v.ended, v.out.free_count(), v.out.len(), v.out.with_client(), v.out.queued(), v.clock));
            t.push_str(&alloc::format!("sincronia com o som: video {} ms atras do relogio; {} quadros sem referencia pulados antes de decodificar; {} saltos ao quadro-chave; {} atrasados descartados depois de decodificar; relogio {}\n",
                v.sync_behind_ms, v.sync_skipped, v.sync_jumps, v.bench.gpu_late_frames, if v.clock_moving { "andando" } else { "parado" }));
        }
        match self.pres.as_ref() { Some(p) => t.push_str(&p.diag()), None => t.push_str("no de saida de video: desligado (mediakit=0 ou falhou ao subir): quadros vao direto para a GUI\n") }
        t.push_str("eventos:\n");
        for e in self.diag.iter().rev().take(20).rev() { t.push_str("  "); t.push_str(e); t.push('\n'); }
        let fd = sys::open(DIAG, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
        if fd < 0 { return; }
        let b = t.as_bytes();
        let mut off = 0;
        while off < b.len() { let n = sys::write(fd as u64, &b[off..(off + 1024).min(b.len())]); if n <= 0 { break; } off += n as usize; }
        sys::close(fd as u64);
    }
}

/// Quadro pronto → nó de saída do Media Kit (entrega no tempo) ou, sem ele, direto para a GUI.
fn deliver(link: &Link, pres: &Option<present::Presenter>, i: usize, gen: u16, pts_us: i64, va: u64, gtt: u32) -> bool {
    if let Some(p) = pres {
        if p.submit(link.client, i, gen, pts_us, va, gtt) { return true; }
    }
    link.send(proto::K_FRAME, &Frame { idx: i as u8, gen, pts_us, va, gtt }.encode())
}

/// C3.177: `overlay=1` em /downloads/video.cfg (a mesma opcao que liga o plano de video na GUI).
fn read_cfg_overlay() -> bool {
    let fd = sys::open("/downloads/video.cfg", fer_rt::abi::O_READ);
    if fd < 0 { return false; }
    let mut b = [0u8; 512];
    let n = sys::read(fd as u64, &mut b);
    sys::close(fd as u64);
    core::str::from_utf8(&b[..n.max(0) as usize]).unwrap_or("").lines().any(|l| l.trim() == "overlay=1")
}

impl Svc {
    /// Superfícies que o nó de saída devolveu (atrasadas ou descartadas no seek) voltam ao decodificador.
    fn take_recycled(&mut self, wait_us: Option<u64>) {
        let Some(p) = self.pres.as_ref() else { return };
        let mut returned: Vec<(i32, usize, u16)> = Vec::new();
        match wait_us {
            Some(us) => p.wait(us, |epoch, i, g| returned.push((epoch, i, g))),
            None => p.drain(|epoch, i, g| returned.push((epoch, i, g))),
        }
        for (epoch, i, g) in returned {
            if let Some(v) = self.cur.as_mut().filter(|v| v.present_epoch == epoch) { let _ = v.out.release(i, g); continue; }
            if let Some(old) = self.retired.iter_mut().find(|v| v.epoch == epoch) { let _ = old.out.release(i, g); }
        }
        self.reap_retired();
    }
}

static TABLE: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);



/// Autoverificação: o primeiro quadro-chave que a GPU entregou tem de ser (quase) igual ao do decodificador por
/// software (H.264 é exato bit a bit; tolera-se diferença média de 1 por causa do recorte). Se não for, a GPU está
/// programada errado neste aparelho e o FerMedia não confia mais nela nesta sessão.
fn verify_first_frame(nv12: &[u8], d: &SurfDesc, src: &mut dyn Source) -> Result<f32, &'static str> {
    let Ok((_, mut st)) = mv::open_why(src) else { return Ok(0.0) };
    for _ in 0..16 {
        let (f, _, end) = st.next_frame_step(src, sys::time_ms);
        if let Some((_, f)) = f {
            let (w, h) = (f.width.min(d.width as usize), f.height.min(d.height as usize));
            if w == 0 || h == 0 { return Ok(0.0); }
            let mut sum = 0u64;
            for y in 0..h { for x in 0..w { sum += (nv12[y * d.pitch as usize + x] as i32 - f.y[y * f.width + x] as i32).unsigned_abs() as u64; } }
            let mad = sum as f32 / (w * h) as f32;
            return if mad <= 1.0 { Ok(mad) } else { println!("[fermedia] 1o quadro da GPU difere do software: diferenca media {:.1}", mad); Err("GPU: a imagem do VDBox não bate com a do software no 1º quadro (programação MFX a revisar); software daqui em diante") };
        }
        if end { break; }
    }
    Ok(0.0)
}

fn main() -> u8 {
    println!("[fermedia] FerMedia Engine (media-svc) C3.175 Media Kit (base C3.153 Video Benchmark): decodificacao fora da GUI (H.264 e VP9 pela GPU), saida de video em tempo real (100)");
    let enabled = read_cfg();
    let gpu = if enabled { find_gpu() } else { None };
    if let Some(g) = &gpu { TABLE.store(g.table_bytes, core::sync::atomic::Ordering::Relaxed); }
    let state = if !enabled { HwState::Disabled } else if gpu.is_some() { HwState::Cold } else { HwState::Absent };
    // C3.175: grafo do Media Kit — decodificador nesta thread (prioridade 20), saida de video numa thread de 100
    let pres = if read_cfg_mediakit() { present::decoder_priority(); present::Presenter::start() } else { println!("[fermedia] mediakit=0: caminho antigo"); None };
    let mut svc = Svc { link: Link { client: None, io: None, inbox: VecDeque::new() }, arena: Arena::default(), asm: OpenAsm::default(), gpu, state, cur: None, retired: Vec::new(), backend: caps::BACKEND_C3127, pres, diag: Vec::new(), diag_ms: 0, seeks: 0, previews: 0 };
    println!("[fermedia] GPU: {:?}", svc.state);
    let mut msg = [0u8; 72];
    loop {
        while let Some(m) = svc.link.inbox.pop_front() { svc.handle(m); }
        loop {
            let n = sys::recv_nowait(&mut msg);
            if n < 0 { break; }
            let m = Link::take(&msg, n);
            svc.handle(m);
        }
        svc.take_recycled(None);
        let worked = svc.step();
        svc.write_diag(false);
        if !worked {
            let waiting_gpu = matches!(svc.cur.as_ref().map(|v| &v.dec), Some(Dec::Gpu(g)) if !g.inflight.is_empty());
            if waiting_gpu { svc.wait_gpu(); continue; }
            // com o no de saida ligado, uma superficie pode voltar por la (descarte): se ha devolucao pendente, pega e
            // volta a decodificar. C3.176: sem pendencia, dorme na caixa da GUI como antes (o K_RELEASE acorda na hora;
            // na C3.175 a espera de 5 ms na porta atrasava cada superficie devolvida)
            if svc.pres.is_some() && svc.cur.is_some() && present::RECYCLE_PENDING.load(core::sync::atomic::Ordering::Acquire) > 0 { svc.take_recycled(Some(1_000)); continue; }
            // nada a fazer até o cliente falar (devolver superfície, abrir, pular)
            let n = sys::recv(&mut msg);
            if n >= 0 { let m = Link::take(&msg, n); svc.handle(m); }
        }
    }
}
