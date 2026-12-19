//! **Caixa de correio do Arquivos em processo próprio** (C3.185).
//!
//! O app Arquivos roda num processo próprio (`files-app.fer`) e lê e grava as pastas do sistema sozinho, com a
//! permissão de arquivos dele. Os **pendrives** não: o driver USB mora na interface. Para uma pasta, um arquivo ou o
//! ⏏ de um pendrive, o app escreve o pedido numa caixa de correio, avisa a interface com `FsCall(seq)` e espera o
//! `FsDone(seq)`. A interface executa o pedido como tarefa de USB (a tela não para) e escreve a resposta no mesmo
//! lugar.
//!
//! A caixa fica no fim da superfície compartilhada: a superfície tem `lado`×(`lado` + linhas extras) pixels; os
//! primeiros `lado`×`lado` são o quadro e o resto (`lado`×`lado`×4 bytes em diante) é a caixa. Os dois processos podem
//! ler e escrever ali, então a interface **copia o pedido antes de ler** e confere tudo (o app pode ser hostil): só
//! caminhos de pendrive (`/usb/...`), sem `..`, tamanhos dentro da caixa.
//!
//! Formato (little-endian): cabeçalho de 64 bytes e os dados logo depois.
//!
//! | byte | campo |
//! |---|---|
//! | 0 | `FMBX` |
//! | 4 | número do pedido (o app escreve) |
//! | 8 | operação |
//! | 12 | tamanho dos dados do pedido |
//! | 16 | argumento 0 (u64: arquivo aberto, tamanho) |
//! | 24 | argumento 1 (u64: quanto ler) |
//! | 32 | número do pedido respondido (a interface escreve) |
//! | 36 | tamanho dos dados da resposta |
//! | 40 | resultado (i64: ≥ 0 deu certo, < 0 = −errno) |
use crate::shell::FsEntry;
use alloc::string::String;
use alloc::vec::Vec;

pub const HDR: usize = 64;
/// Caixa que o app pede (1 MiB) e a menor que ainda serve (64 KiB).
pub const WANT: usize = 1 << 20;
pub const MIN: usize = 64 * 1024;
/// Caminho mais longo aceito.
pub const MAX_PATH: usize = 1024;
const MAGIC: u32 = 0x5842_4D46;
const O_SEQ: usize = 4;
const O_OP: usize = 8;
const O_LEN: usize = 12;
const O_A0: usize = 16;
const O_A1: usize = 24;
const O_DONE: usize = 32;
const O_RLEN: usize = 36;
const O_RES: usize = 40;

/// errno usados nas respostas.
pub const EIO: i64 = 5;
pub const EBUSY: i64 = 16;
pub const EBADF: i64 = 9;
pub const EACCES: i64 = 13;
pub const EINVAL: i64 = 22;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    List(String),
    Stat(String),
    OpenRead(String),
    OpenWrite(String),
    Read { h: u64, len: u32 },
    Write { h: u64, data: Vec<u8> },
    Close(u64),
    Mkdir(String),
    Unlink(String),
    Rmdir(String),
    /// Nomes dos pendrives montados (um por linha).
    Drives,
    /// Ejetar o pendrive (a interface mostra o resultado).
    Eject(String),
    /// Abrir um arquivo no app certo da interface (Texto, Imagens, Música, Vídeos); `siblings` = as outras imagens da
    /// pasta, para o app Imagens passar de uma para outra.
    Open { path: String, size: u64, siblings: Vec<String> },
    OpenSettings,
    /// C3.187: `len` bytes a partir de `off` de um arquivo de pendrive (o Vídeos lê aos pedaços; sem abrir/fechar).
    ReadAt { path: String, off: u64, len: u32 },
    /// C3.187: pedido de controle de um app separado para a interface (`CTL_*`): não mexe no pendrive.
    Ctl { code: u32, a0: u64, a1: u64, data: Vec<u8> },
}

/// Pedidos de controle (`Op::Ctl`). Imagens: os argumentos de abertura e o papel de parede (em pedaços). Vídeos: tocar,
/// qual vídeo está tocando, a lista de favoritos e o mudo.
pub const CTL_PHOTO_ARGS: u32 = 1;
pub const CTL_WALL_CHUNK: u32 = 2;
pub const CTL_WALL_DONE: u32 = 3;
pub const CTL_PLAY: u32 = 4;
pub const CTL_VIDS_CURRENT: u32 = 5;
pub const CTL_VIDS_FAVS: u32 = 6;
pub const CTL_MUTE: u32 = 7;
/// C27.5: "Copiar" do Vídeos: caminhos (um por linha) para a área de transferência do Arquivos.
pub const CTL_CLIP: u32 = 8;
/// C27.5: "Excluir" do Vídeos (já confirmado): a interface apaga e avisa com `EV_VIDS_RESCAN`.
pub const CTL_VIDS_DELETE: u32 = 9;
/// C27.5: o Arquivos separado pega o que outro app copiou (pedido com `EV_CLIP` e ao abrir). Vazio = nada.
pub const CTL_CLIP_TAKE: u32 = 10;

fn code(op: &Op) -> u32 {
    match op {
        Op::List(_) => 1, Op::Stat(_) => 2, Op::OpenRead(_) => 3, Op::OpenWrite(_) => 4, Op::Read { .. } => 5, Op::Write { .. } => 6,
        Op::Close(_) => 7, Op::Mkdir(_) => 8, Op::Unlink(_) => 9, Op::Rmdir(_) => 10, Op::Drives => 11, Op::Eject(_) => 12,
        Op::Open { .. } => 13, Op::OpenSettings => 14, Op::ReadAt { .. } => 15, Op::Ctl { .. } => 16,
    }
}

impl Op {
    /// O pedido mexe num pendrive (vira tarefa de USB na interface).
    pub fn needs_usb(&self) -> bool { !matches!(self, Op::Drives | Op::Open { .. } | Op::OpenSettings | Op::Eject(_) | Op::Ctl { .. }) }
}

fn put32(b: &mut [u8], o: usize, v: u32) { b[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
fn put64(b: &mut [u8], o: usize, v: u64) { b[o..o + 8].copy_from_slice(&v.to_le_bytes()); }
fn get32(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }
fn get64(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) }

/// Quanto cabe nos dados (pedido ou resposta) numa caixa de `mb_len` bytes.
pub fn data_cap(mb_len: usize) -> usize { mb_len.saturating_sub(HDR) }

/// Caminho aceitável: absoluto, sem `..`, sem caracteres de controle, até `MAX_PATH` bytes.
pub fn path_ok(p: &str) -> bool {
    p.starts_with('/') && p.len() <= MAX_PATH && !p.split('/').any(|c| c == "..") && !p.chars().any(|c| c.is_control())
}
pub fn is_usb_path(p: &str) -> bool { p == "/usb" || p.starts_with("/usb/") }

fn text(b: &[u8]) -> Option<String> { core::str::from_utf8(b).ok().map(String::from) }

// ───────────── lado do app ─────────────
/// Escreve o pedido `seq`. `Err` se não cabe na caixa.
pub fn write_request(mb: &mut [u8], seq: u32, op: &Op) -> Result<(), ()> {
    let (mut a0, mut a1) = (0u64, 0u64);
    let data: Vec<u8> = match op {
        Op::List(p) | Op::Stat(p) | Op::OpenRead(p) | Op::OpenWrite(p) | Op::Mkdir(p) | Op::Unlink(p) | Op::Rmdir(p) | Op::Eject(p) => p.as_bytes().into(),
        Op::Read { h, len } => { a0 = *h; a1 = *len as u64; Vec::new() }
        Op::Write { h, data } => { a0 = *h; data.clone() }
        Op::Close(h) => { a0 = *h; Vec::new() }
        Op::Drives | Op::OpenSettings => Vec::new(),
        Op::ReadAt { path, off, len } => { a0 = *off; a1 = *len as u64; path.as_bytes().into() }
        Op::Ctl { code, a0: x, a1: y, data } => { a0 = *x; a1 = *y; let mut v: Vec<u8> = code.to_le_bytes().into(); v.extend_from_slice(data); v }
        Op::Open { path, size, siblings } => {
            a0 = *size;
            let mut v: Vec<u8> = path.as_bytes().into();
            for s in siblings { if v.len() + 1 + s.len() > data_cap(mb.len()) { break; } v.push(b'\n'); v.extend_from_slice(s.as_bytes()); }
            v
        }
    };
    if mb.len() < HDR || data.len() > data_cap(mb.len()) { return Err(()); }
    put32(mb, 0, MAGIC);
    put32(mb, O_OP, code(op));
    put32(mb, O_LEN, data.len() as u32);
    put64(mb, O_A0, a0);
    put64(mb, O_A1, a1);
    mb[HDR..HDR + data.len()].copy_from_slice(&data);
    // o número por último: a interface só confia num pedido com o número que o `FsCall` anunciou
    put32(mb, O_SEQ, seq);
    Ok(())
}
/// A resposta ao pedido `seq` (`None` = ainda não, ou a caixa está estragada).
pub fn read_reply(mb: &[u8], seq: u32) -> Option<(i64, Vec<u8>)> {
    if mb.len() < HDR || get32(mb, O_DONE) != seq { return None; }
    let n = get32(mb, O_RLEN) as usize;
    if n > data_cap(mb.len()) { return None; }
    Some((get64(mb, O_RES) as i64, mb[HDR..HDR + n].into()))
}

// ───────────── lado da interface ─────────────
/// Quantos bytes copiar da caixa para ler o pedido com segurança (cabeçalho + dados, limitado à caixa).
pub fn request_bytes(mb_len: usize, hdr: &[u8]) -> usize {
    if hdr.len() < HDR { return 0; }
    HDR + (get32(hdr, O_LEN) as usize).min(data_cap(mb_len))
}
/// Lê e confere o pedido `seq` de uma **cópia** da caixa. `Err(errno)` = pedido recusado (responder com o erro).
pub fn read_request(copy: &[u8], seq: u32) -> Result<Op, i64> {
    if copy.len() < HDR || get32(copy, 0) != MAGIC || get32(copy, O_SEQ) != seq { return Err(EINVAL); }
    let n = get32(copy, O_LEN) as usize;
    if HDR + n > copy.len() { return Err(EINVAL); }
    let d = &copy[HDR..HDR + n];
    let (a0, a1) = (get64(copy, O_A0), get64(copy, O_A1));
    let usb_path = |b: &[u8]| -> Result<String, i64> {
        let p = text(b).ok_or(EINVAL)?;
        if !path_ok(&p) { return Err(EINVAL); }
        if !is_usb_path(&p) { return Err(EACCES); } // o app lê as pastas do sistema sozinho; a interface só empresta o pendrive
        Ok(p)
    };
    Ok(match get32(copy, O_OP) {
        1 => Op::List(usb_path(d)?),
        2 => Op::Stat(usb_path(d)?),
        3 => Op::OpenRead(usb_path(d)?),
        4 => Op::OpenWrite(usb_path(d)?),
        5 => Op::Read { h: a0, len: a1.min(u32::MAX as u64) as u32 },
        6 => Op::Write { h: a0, data: d.into() },
        7 => Op::Close(a0),
        8 => Op::Mkdir(usb_path(d)?),
        9 => Op::Unlink(usb_path(d)?),
        10 => Op::Rmdir(usb_path(d)?),
        11 if n == 0 => Op::Drives,
        12 => {
            let name = text(d).ok_or(EINVAL)?;
            if name.is_empty() || name.len() > 64 || name.contains('/') || name.chars().any(|c| c.is_control()) { return Err(EINVAL); }
            Op::Eject(name)
        }
        13 => {
            let t = text(d).ok_or(EINVAL)?;
            let mut it = t.split('\n');
            let path = String::from(it.next().unwrap_or(""));
            if !path_ok(&path) { return Err(EINVAL); }
            let siblings: Vec<String> = it.filter(|s| path_ok(s)).take(4096).map(String::from).collect();
            Op::Open { path, size: a0, siblings }
        }
        14 if n == 0 => Op::OpenSettings,
        15 => Op::ReadAt { path: usb_path(d)?, off: a0, len: a1.min(u32::MAX as u64) as u32 },
        16 if n >= 4 => Op::Ctl { code: get32(d, 0), a0, a1, data: d[4..].into() },
        _ => return Err(EINVAL),
    })
}
/// Escreve a resposta ao pedido `seq` (dados cortados no que cabe).
pub fn write_reply(mb: &mut [u8], seq: u32, res: i64, data: &[u8]) {
    if mb.len() < HDR { return; }
    let n = data.len().min(data_cap(mb.len()));
    mb[HDR..HDR + n].copy_from_slice(&data[..n]);
    put32(mb, O_RLEN, n as u32);
    put64(mb, O_RES, res as u64);
    put32(mb, O_DONE, seq);
}

// ───────────── conteúdo das respostas ─────────────
/// Lista de uma pasta: por entrada, pasta (1 byte), tamanho (8), tamanho do nome (1) e o nome. Para no que cabe em `cap`.
pub fn encode_list(es: &[FsEntry], cap: usize) -> Vec<u8> {
    let mut v = Vec::new();
    for e in es {
        let mut end = e.name.len().min(255);
        while !e.name.is_char_boundary(end) { end -= 1; }
        if v.len() + 10 + end > cap { break; }
        v.push(e.dir as u8);
        v.extend_from_slice(&e.size.to_le_bytes());
        v.push(end as u8);
        v.extend_from_slice(&e.name.as_bytes()[..end]);
    }
    v
}
pub fn decode_list(b: &[u8]) -> Option<Vec<FsEntry>> {
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        if i + 10 > b.len() { return None; }
        let dir = b[i] != 0;
        let size = get64(b, i + 1);
        let n = b[i + 9] as usize;
        i += 10;
        if i + n > b.len() { return None; }
        let name = text(&b[i..i + n])?;
        i += n;
        if name.is_empty() || name.contains('/') { continue; }
        out.push(FsEntry { name, dir, size });
    }
    Some(out)
}
pub fn encode_stat(dir: bool, size: u64) -> Vec<u8> { let mut v = alloc::vec![dir as u8]; v.extend_from_slice(&size.to_le_bytes()); v }
pub fn decode_stat(b: &[u8]) -> Option<(bool, u64)> { (b.len() == 9).then(|| (b[0] != 0, get64(b, 1))) }

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(op: Op) -> Result<Op, i64> {
        let mut mb = alloc::vec![0u8; MIN];
        write_request(&mut mb, 7, &op).unwrap();
        let n = request_bytes(mb.len(), &mb[..HDR]);
        read_request(&mb[..n], 7)
    }

    #[test]
    fn c3185_requests_and_replies_round_trip() {
        for op in [
            Op::List("/usb/PEN/fotos".into()), Op::Stat("/usb/PEN/a.txt".into()), Op::OpenRead("/usb/PEN/a.txt".into()), Op::OpenWrite("/usb/PEN/b.txt".into()),
            Op::Read { h: 1 << 33, len: 65536 }, Op::Write { h: 1 << 33, data: alloc::vec![1, 2, 3] }, Op::Close(1 << 33),
            Op::Mkdir("/usb/PEN/nova".into()), Op::Unlink("/usb/PEN/x".into()), Op::Rmdir("/usb/PEN/y".into()), Op::Drives, Op::Eject("PEN".into()),
            Op::Open { path: "/imagens/a.jpg".into(), size: 1234, siblings: alloc::vec!["/imagens/a.jpg".into(), "/imagens/b.png".into()] }, Op::OpenSettings,
            Op::ReadAt { path: "/usb/PEN/filme.mp4".into(), off: 5 << 30, len: 1 << 20 }, Op::Ctl { code: CTL_PLAY, a0: 1, a1: 0, data: b"/videos/a.mp4".to_vec() },
        ] { assert_eq!(rt(op.clone()), Ok(op)); }
        let mut mb = alloc::vec![0u8; MIN];
        assert_eq!(read_reply(&mb, 3), None, "sem resposta ainda");
        let es = alloc::vec![FsEntry { name: "Fotos".into(), dir: true, size: 0 }, FsEntry { name: "música ç.mp3".into(), dir: false, size: 5 << 20 }];
        let cap = data_cap(mb.len());
        write_reply(&mut mb, 3, 0, &encode_list(&es, cap));
        let (r, d) = read_reply(&mb, 3).unwrap();
        assert_eq!((r, decode_list(&d)), (0, Some(es)));
        assert_eq!(read_reply(&mb, 4), None, "resposta de outro pedido não serve");
        assert_eq!(decode_stat(&encode_stat(true, 9)), Some((true, 9)));
    }

    #[test]
    fn c3185_hostile_requests_are_refused() {
        assert_eq!(rt(Op::List("/sistema".into())), Err(EACCES), "a interface só empresta o pendrive");
        assert_eq!(rt(Op::Unlink("/usb/PEN/../../boot/kernel".into())), Err(EINVAL), "sem subir de pasta");
        assert_eq!(rt(Op::OpenRead("usb/PEN".into())), Err(EINVAL), "caminho relativo");
        assert_eq!(rt(Op::Eject("PEN/x".into())), Err(EINVAL));
        assert_eq!(rt(Op::ReadAt { path: "/videos/a.mp4".into(), off: 0, len: 9 }), Err(EACCES), "pasta do sistema: o app lê sozinho");
        // número errado, caixa sem a marca, tamanho maior que a caixa
        let mut mb = alloc::vec![0u8; MIN];
        write_request(&mut mb, 1, &Op::Drives).unwrap();
        assert_eq!(read_request(&mb[..HDR], 2), Err(EINVAL));
        let mut bad = mb.clone(); bad[0] = 0;
        assert_eq!(read_request(&bad[..HDR], 1), Err(EINVAL));
        mb[O_LEN..O_LEN + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(request_bytes(mb.len(), &mb[..HDR]), mb.len(), "a cópia nunca passa da caixa");
        assert!(read_request(&mb[..HDR], 1).is_err());
        // pedido grande demais nem é escrito; lista estragada é recusada
        assert!(write_request(&mut alloc::vec![0u8; 128], 1, &Op::Write { h: 1, data: alloc::vec![0; 100] }).is_err());
        assert_eq!(decode_list(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 200, b'a']), None);
        let mut big = alloc::vec![0u8; MIN];
        write_reply(&mut big, 1, 0, &alloc::vec![7u8; MIN * 2]);
        assert_eq!(read_reply(&big, 1).unwrap().1.len(), data_cap(MIN), "resposta cortada no tamanho da caixa");
    }
}
