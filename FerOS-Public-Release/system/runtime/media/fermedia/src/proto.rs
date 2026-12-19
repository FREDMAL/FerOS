//! Protocolo entre os clientes (GUI: player, navegador, apps) e o FerMedia Engine (`media-svc`). Mensagens IPC de até
//! 64 bytes; os quadros **nunca** passam por aqui: só o índice e a geração da superfície compartilhada.
//!
//! ```text
//! cliente                                   media-svc
//!   OPEN_PATH (pedaços do caminho) ───────▶  abre, escolhe GPU/CPU, aloca os pools (memória compartilhada)
//!            ◀───────────── OPENED / FAIL   (geometria, pool de saída, motor escolhido e por quê em NOTE)
//!            ◀───────────── FRAME i,g,pts   (superfície i pronta; o cliente mostra na hora certa)
//!   RELEASE i,g ──────────────────────────▶  (volta para o pool; só vale com a geração certa)
//!   CLOCK t ──────────────────────────────▶  (relógio de áudio: o motor pula o que já passou)
//!   SEEK t ───────────────────────────────▶  (descarta a fila; a geração nova invalida o resto)
//!            ◀───────────── READ bloco      (arquivo do pendrive: o cliente lê e põe na janela de E/S)
//!   READ_DONE bloco,len ──────────────────▶
//!            ◀───────────── END
//!   CLOSE ────────────────────────────────▶
//! ```
use crate::surface::{Layout, SurfDesc};
use alloc::string::String;
use alloc::vec::Vec;

pub const K_OPEN_PATH: u16 = 0x4D01;
pub const K_SEEK: u16 = 0x4D02;
pub const K_CLOCK: u16 = 0x4D03;
pub const K_RELEASE: u16 = 0x4D04;
pub const K_CLOSE: u16 = 0x4D05;
pub const K_READ_DONE: u16 = 0x4D06;
pub const K_HELLO: u16 = 0x4D07;

pub const K_OPENED: u16 = 0x4D81;
pub const K_FAIL: u16 = 0x4D82;
pub const K_FRAME: u16 = 0x4D83;
pub const K_END: u16 = 0x4D84;
pub const K_READ: u16 = 0x4D85;
pub const K_NOTE: u16 = 0x4D86;
pub const K_STATE: u16 = 0x4D87;

/// Blocos lidos do pendrive pelo cliente: 1 MiB (o mesmo cache que o player já usava).
pub const IO_BLOCK: u64 = 1 << 20;

fn le16(p: &[u8], o: usize) -> u16 { u16::from_le_bytes([p[o], p[o + 1]]) }
fn le32(p: &[u8], o: usize) -> u32 { u32::from_le_bytes(p[o..o + 4].try_into().unwrap()) }
fn le64(p: &[u8], o: usize) -> u64 { u64::from_le_bytes(p[o..o + 8].try_into().unwrap()) }

/// Origem dos bytes do vídeo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Arquivo do sistema: o motor abre direto (CAP_FS).
    Fs,
    /// Pendrive (o driver USB vive na GUI): o motor pede blocos e o cliente os põe na janela de E/S compartilhada.
    Proxy { len: u64 },
}

/// Caminho em pedaços de até 52 bytes: `[seq, ultimo, origem, len(8), bytes...]`.
pub fn encode_open(path: &str, src: Source) -> Vec<Vec<u8>> {
    let b = path.as_bytes();
    let chunks: Vec<&[u8]> = if b.is_empty() { alloc::vec![&b[..]] } else { b.chunks(52).collect() };
    let n = chunks.len();
    chunks.into_iter().enumerate().map(|(i, c)| {
        let mut m = Vec::with_capacity(11 + c.len());
        m.push(i as u8);
        m.push((i + 1 == n) as u8);
        let (s, len) = match src { Source::Fs => (0u8, 0u64), Source::Proxy { len } => (1, len) };
        m.push(s);
        m.extend_from_slice(&len.to_le_bytes());
        m.extend_from_slice(c);
        m
    }).collect()
}

/// Remonta o caminho; `Some` quando chegou o último pedaço.
#[derive(Default)]
pub struct OpenAsm { buf: Vec<u8>, next: u8 }
impl OpenAsm {
    pub fn push(&mut self, p: &[u8]) -> Option<(String, Source)> {
        if p.len() < 11 { return None; }
        if p[0] == 0 { self.buf.clear(); self.next = 0; }
        if p[0] != self.next { self.buf.clear(); self.next = 0; return None; }
        self.next = self.next.wrapping_add(1);
        self.buf.extend_from_slice(&p[11..]);
        if p[1] == 0 { return None; }
        let src = if p[2] == 1 { Source::Proxy { len: le64(p, 3) } } else { Source::Fs };
        self.next = 0;
        Some((String::from_utf8_lossy(&core::mem::take(&mut self.buf)).into_owned(), src))
    }
}

pub fn encode_f64(k: f64) -> [u8; 8] { k.to_le_bytes() }
pub fn decode_f64(p: &[u8]) -> Option<f64> { (p.len() >= 8).then(|| f64::from_le_bytes(p[..8].try_into().unwrap())) }
/// C3.181: `K_SEEK` com o modo. `preview = true` (o dedo arrastando a barra de progresso): o motor recomeça no
/// quadro-chave antes de `t` e entrega a partir DELE (aparece na hora; os seguintes vão refinando até `t`), em vez de
/// decodificar em silêncio até o instante exato. Um byte a mais depois do `f64`: motor antigo lê só o `f64` (pulo exato).
pub fn encode_seek(t: f64, preview: bool) -> [u8; 9] {
    let mut b = [0u8; 9];
    b[..8].copy_from_slice(&t.to_le_bytes());
    b[8] = preview as u8;
    b
}
/// `(instante, prévia)`; aceita o `K_SEEK` antigo de 8 bytes (pulo exato).
pub fn decode_seek(p: &[u8]) -> Option<(f64, bool)> { decode_f64(p).map(|t| (t, p.get(8).is_some_and(|&b| b == 1))) }
/// C3.176: `K_CLOCK` com o instante real (µs de `system_time`) em que a GUI leu o relógio. O motor não usa mais a hora
/// em que a mensagem chegou (que pode atrasar dezenas de ms enquanto ele decodifica) para estimar o relógio.
pub fn encode_clock(secs: f64, real_us: u64) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&secs.to_le_bytes());
    b[8..].copy_from_slice(&real_us.to_le_bytes());
    b
}
/// `(segundos, instante real)`; o instante falta nas mensagens antigas (só 8 bytes).
pub fn decode_clock(p: &[u8]) -> Option<(f64, Option<u64>)> {
    let t = decode_f64(p)?;
    let real = (p.len() >= 16).then(|| u64::from_le_bytes(p[8..16].try_into().unwrap())).filter(|&r| r != 0);
    Some((t, real))
}

pub fn encode_release(idx: u8, gen: u16) -> [u8; 3] { let g = gen.to_le_bytes(); [idx, g[0], g[1]] }
pub fn decode_release(p: &[u8]) -> Option<(u8, u16)> { (p.len() >= 3).then(|| (p[0], le16(p, 1))) }

/// Motor que vai decodificar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum EngineKind { Cpu = 0, Gpu = 1 }

/// Resposta de abertura.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opened {
    pub codec: crate::caps::Codec,
    pub engine: EngineKind,
    pub width: u32,
    pub height: u32,
    pub secs: f32,
    pub fps: f32,
    pub has_audio: bool,
    /// Pool de saída: `n` superfícies de `desc.size` bytes a partir de `base` (endereço igual nos dois processos).
    pub n: u8,
    pub base: u64,
    pub desc: SurfDesc,
    /// C27.5: número desta geração de superfícies (0 = motor antigo). Um quadro com outro número é de um arranjo que já
    /// não vale (outro vídeo, ou NV12 de antes de cair para o software) e não pode ser lido com este `desc`.
    pub serial: u8,
}

fn codec_id(c: crate::caps::Codec) -> u8 { use crate::caps::Codec::*; match c { H264 => 1, Vp8 => 2, Vp9 => 3, Hevc => 4, Av1 => 5 } }
fn codec_of(v: u8) -> Option<crate::caps::Codec> { use crate::caps::Codec::*; Some(match v { 1 => H264, 2 => Vp8, 3 => Vp9, 4 => Hevc, 5 => Av1, _ => return None }) }

impl Opened {
    pub fn encode(&self) -> Vec<u8> {
        let mut m = Vec::with_capacity(56);
        m.push(codec_id(self.codec));
        m.push(self.engine as u8);
        m.push(self.has_audio as u8);
        m.push(self.n);
        m.extend_from_slice(&self.width.to_le_bytes());
        m.extend_from_slice(&self.height.to_le_bytes());
        m.extend_from_slice(&self.secs.to_le_bytes());
        m.extend_from_slice(&self.fps.to_le_bytes());
        m.extend_from_slice(&self.base.to_le_bytes());
        let d = &self.desc;
        m.push(d.layout as u8);
        m.extend_from_slice(&d.width.to_le_bytes());
        m.extend_from_slice(&d.height.to_le_bytes());
        m.extend_from_slice(&d.pitch.to_le_bytes());
        m.extend_from_slice(&d.uv_off.to_le_bytes());
        m.extend_from_slice(&d.v_off.to_le_bytes());
        m.extend_from_slice(&d.size.to_le_bytes());
        m.push(self.serial);
        m
    }
    pub fn decode(p: &[u8]) -> Option<Opened> {
        if p.len() < 53 { return None; }
        let desc = SurfDesc { layout: Layout::from_u8(p[28])?, width: le32(p, 29), height: le32(p, 33), pitch: le32(p, 37), uv_off: le32(p, 41), v_off: le32(p, 45), size: le32(p, 49) };
        Some(Opened {
            codec: codec_of(p[0])?, engine: if p[1] == 1 { EngineKind::Gpu } else { EngineKind::Cpu }, has_audio: p[2] != 0, n: p[3],
            width: le32(p, 4), height: le32(p, 8), secs: f32::from_le_bytes(p[12..16].try_into().unwrap()), fps: f32::from_le_bytes(p[16..20].try_into().unwrap()),
            base: le64(p, 20), desc, serial: p.get(53).copied().unwrap_or(0),
        })
    }
}

/// Quadro pronto: superfície `idx` (geração `gen`) no endereço compartilhado `va`, exibir em `pts_us`.
/// C3.177: `gtt` = endereço gráfico (GGTT) da superfície, se ela está mapeada para o plano de vídeo por hardware (0 = não).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame { pub idx: u8, pub gen: u16, pub pts_us: i64, pub va: u64, pub gtt: u32, /// C27.5: ver [`Opened::serial`].
    pub serial: u8 }
impl Frame {
    pub fn encode(&self) -> [u8; 24] {
        let mut m = [0u8; 24];
        m[23] = self.serial;
        m[19..23].copy_from_slice(&self.gtt.to_le_bytes());
        m[0] = self.idx;
        m[1..3].copy_from_slice(&self.gen.to_le_bytes());
        m[3..11].copy_from_slice(&self.pts_us.to_le_bytes());
        m[11..19].copy_from_slice(&self.va.to_le_bytes());
        m
    }
    pub fn decode(p: &[u8]) -> Option<Frame> { (p.len() >= 19).then(|| Frame { idx: p[0], gen: le16(p, 1), pts_us: le64(p, 3) as i64, va: le64(p, 11), gtt: if p.len() >= 23 { le32(p, 19) } else { 0 }, serial: p.get(23).copied().unwrap_or(0) }) }
}

/// Estado do motor (resposta ao HELLO): `[estado da GPU, janela de E/S (u64), bytes (u32), texto...]`.
pub fn encode_state(gpu: u8, io: u64, io_len: u32, text: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(64);
    m.push(gpu);
    m.extend_from_slice(&io.to_le_bytes());
    m.extend_from_slice(&io_len.to_le_bytes());
    let t = text.as_bytes();
    let mut cut = t.len().min(51);
    while cut > 0 && !text.is_char_boundary(cut) { cut -= 1; }
    m.extend_from_slice(&t[..cut]);
    m
}
pub fn decode_state(p: &[u8]) -> Option<(u8, u64, u32, String)> {
    (p.len() >= 13).then(|| (p[0], le64(p, 1), le32(p, 9), String::from_utf8_lossy(&p[13..]).into_owned()))
}
pub const GPU_ABSENT: u8 = 0;
pub const GPU_COLD: u8 = 1;
pub const GPU_READY: u8 = 2;
pub const GPU_FAILED: u8 = 3;
pub const GPU_DISABLED: u8 = 4;

/// Pedido/resposta de bloco do pendrive: `[bloco u32, janela u64, bytes u32]` (janela = onde escrever, compartilhada).
/// Pedido de um bloco do arquivo. C27.7: com o número do pedido (`seq`), que a resposta repete: um bloco pedido de
/// novo (o anterior demorou) não confunde mais a resposta "0 bytes" do pedido cancelado com a do novo. Era isso que,
/// depois de uma demora do pendrive, fazia toda leitura seguinte falhar na hora (e a imagem ficar verde).
pub fn encode_read(block: u32, window: u64, seq: u32) -> [u8; 16] { let mut m = [0u8; 16]; m[..4].copy_from_slice(&block.to_le_bytes()); m[4..12].copy_from_slice(&window.to_le_bytes()); m[12..].copy_from_slice(&seq.to_le_bytes()); m }
pub fn decode_read(p: &[u8]) -> Option<(u32, u64, u32)> { (p.len() >= 12).then(|| (le32(p, 0), le64(p, 4), if p.len() >= 16 { le32(p, 12) } else { 0 })) }
/// Resposta: bloco, bytes lidos (0 = não conseguiu) e o número do pedido.
pub fn encode_read_done(block: u32, len: u32, seq: u32) -> [u8; 12] { let mut m = [0u8; 12]; m[..4].copy_from_slice(&block.to_le_bytes()); m[4..8].copy_from_slice(&len.to_le_bytes()); m[8..].copy_from_slice(&seq.to_le_bytes()); m }
pub fn decode_read_done(p: &[u8]) -> Option<(u32, u32, u32)> { (p.len() >= 8).then(|| (le32(p, 0), le32(p, 4), if p.len() >= 12 { le32(p, 8) } else { 0 })) }

/// Texto em mensagens de até 64 bytes (cortado em fronteira de caractere).
pub fn text_chunks(s: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let mut cut = rest.len().min(64);
        while !rest.is_char_boundary(cut) { cut -= 1; }
        out.push(rest.as_bytes()[..cut].to_vec());
        rest = &rest[cut..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caps::Codec;

    #[test]
    fn c3181_seek_carries_the_preview_flag_and_old_seeks_are_exact() {
        assert_eq!(decode_seek(&encode_seek(12.5, true)), Some((12.5, true)));
        assert_eq!(decode_seek(&encode_seek(3.0, false)), Some((3.0, false)));
        // GUI antiga: só o f64
        assert_eq!(decode_seek(&encode_f64(7.25)), Some((7.25, false)));
        // motor antigo lê o f64 do pedido novo
        assert_eq!(decode_f64(&encode_seek(9.0, true)), Some(9.0));
        assert_eq!(decode_seek(&[1, 2, 3]), None);
    }

    #[test]
    fn open_path_survives_chunking_and_all_messages_fit_in_ipc() {
        let long = "/pendrive/Filmes/uma pasta com nome bem comprido/e um arquivo de vídeo também comprido.mp4";
        let parts = encode_open(long, Source::Proxy { len: 7_000_000_000 });
        assert!(parts.len() > 1 && parts.iter().all(|p| p.len() <= 64));
        let mut a = OpenAsm::default();
        let mut got = None;
        for p in &parts { got = a.push(p).or(got); }
        assert_eq!(got, Some((String::from(long), Source::Proxy { len: 7_000_000_000 })));
        let mut b = OpenAsm::default();
        assert_eq!(b.push(&encode_open("/videos/a.mp4", Source::Fs)[0]), Some((String::from("/videos/a.mp4"), Source::Fs)));
        // pedaço fora de ordem: descarta e espera recomeçar
        assert_eq!(b.push(&parts[1]), None);

        let o = Opened { codec: Codec::H264, engine: EngineKind::Gpu, width: 1920, height: 1080, secs: 12.5, fps: 29.97, has_audio: true, n: 6, base: 0x80_6000_0000, desc: SurfDesc::nv12_linear(1920, 1080), serial: 7 };
        let e = o.encode();
        assert!(e.len() <= 64);
        assert_eq!(Opened::decode(&e), Some(o));
        let f = Frame { idx: 5, gen: 777, pts_us: -40_000, va: 0x81_0000_3000, gtt: 0x8040_0000, serial: 9 };
        assert_eq!(Frame::decode(&f.encode()[..19]).map(|g| g.gtt), Some(0), "motor antigo: sem endereco grafico");
        let st = encode_state(GPU_READY, 0x81_0000_0000, 1 << 20, "HD Graphics 615: VDBox pronto, autoteste do anel ok");
        assert!(st.len() <= 64);
        assert_eq!(decode_state(&st).map(|x| (x.0, x.1, x.2)), Some((GPU_READY, 0x81_0000_0000, 1 << 20)));
        assert_eq!(Frame::decode(&f.encode()), Some(f));
        assert_eq!(decode_release(&encode_release(3, 65535)), Some((3, 65535)));
        assert_eq!(decode_read(&encode_read(9, 0x80_7000_0000, 77)), Some((9, 0x80_7000_0000, 77)));
        assert_eq!(decode_read_done(&encode_read_done(9, 1 << 20, 78)), Some((9, 1 << 20, 78)));
        let t = text_chunks(&"ç".repeat(40));
        assert!(t.iter().all(|c| c.len() <= 64 && core::str::from_utf8(c).is_ok()));
    }
}
