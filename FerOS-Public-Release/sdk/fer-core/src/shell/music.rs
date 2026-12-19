//! App **Música** (versão enxuta do Fer original): biblioteca por álbum, fila, forma de onda e volume.
//!
//! O shell só guarda a biblioteca (título, artista, álbum, duração, picos, caminho) e o estado da fila; **quem lê e toca os arquivos é a
//! GUI** (as 15 faixas embutidas, e `.mp3`/`.wav` do sistema e dos pendrives). Faixas de pendrive chegam aos poucos (`music_add`) e somem
//! quando o pendrive sai (`music_remove_under`). Listas de álbuns e de faixas rolam por arrasto e têm barra de rolagem.
use super::*;
use core::f32::consts::{PI, TAU};

pub const PEAKS: usize = 160;

/// Extensões que o app Música toca.
/// `.mp3`, `.wav`, `.flac`, `.ogg`/`.oga`, `.opus`, `.m4a`, `.aac` e o áudio de WebM/Matroska (`.weba`, `.mka`)
/// (o conteúdo decide o decodificador: `mp3core::open_audio`).
pub fn is_audio_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [".mp3", ".wav", ".flac", ".ogg", ".oga", ".opus", ".m4a", ".aac", ".weba", ".mka"].iter().any(|e| l.ends_with(e)) && !l.starts_with("._")
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicTrack {
    pub artist: String,
    pub album: String,
    pub title: String,
    pub secs: f32,
    pub peaks: Vec<u8>,
    /// Caminho do arquivo (`/usb/PEN/musicas/a.mp3`); vazio nas faixas embutidas no sistema.
    pub path: String,
}

/// Lê um WAV PCM 16 bits e devolve a duração (s) e `PEAKS` picos (0..255) da forma de onda. `None` se não for suportado.
pub fn analyze_wav(b: &[u8]) -> Option<(f32, Vec<u8>)> {
    if b.get(0..4)? != b"RIFF" || b.get(8..12)? != b"WAVE" { return None; }
    let le16 = |i: usize| Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]));
    let le32 = |i: usize| Some(u32::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, *b.get(i + 3)?]));
    let mut i = 12;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let size = le32(i + 4)? as usize;
        let body = i + 8;
        if id == b"fmt " {
            fmt = Some((le16(body)?, le16(body + 2)?, le32(body + 4)?, le16(body + 14)?));
        } else if id == b"data" {
            let (tag, ch, rate, bits) = fmt?;
            if tag != 1 || bits != 16 || ch == 0 || ch > 8 || rate == 0 { return None; }
            let len = size.min(b.len().saturating_sub(body));
            let frame = ch as usize * 2;
            let frames = len / frame;
            let secs = frames as f32 / rate as f32;
            let mut peaks = Vec::with_capacity(PEAKS);
            for p in 0..PEAKS {
                let (a, z) = (frames * p / PEAKS, (frames * (p + 1) / PEAKS).max(frames * p / PEAKS + 1).min(frames));
                let step = ((z - a) / 256).max(1);
                let mut m = 0i32;
                let mut f = a;
                while f < z {
                    let o = body + f * frame;
                    if let (Some(&lo), Some(&hi)) = (b.get(o), b.get(o + 1)) { m = m.max((i16::from_le_bytes([lo, hi]) as i32).abs()); }
                    f += step;
                }
                peaks.push((m * 255 / 32768).clamp(0, 255) as u8);
            }
            return Some((secs, peaks));
        }
        i = body + size + (size & 1);
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExternalMediaOwner { Video, Browser }

#[derive(Clone, Debug)]
pub(super) struct ExternalPlayback {
    pub owner: ExternalMediaOwner,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub secs: f32,
    pub pos: f32,
    pub playing: bool,
    pub hold: bool,
    pub open_want: bool,
    pub resume_music: bool,
    pub start_at: f32,
    /// Igual a `MusicState::seek_lock`, para a sessão externa.
    pub seek_lock: bool,
}

pub(super) struct MusicState {
    pub tracks: Vec<MusicTrack>,
    /// (artista, álbum, índices das faixas)
    pub albums: Vec<(String, String, Vec<usize>)>,
    pub sel: usize,
    pub cur: Option<usize>,
    pub playing: bool,
    pub pos: f32,
    /// Um pulo (seek) foi pedido e o som ainda não chegou lá: o relógio do HDA só volta a mandar
    /// quando reportar uma posição perto do destino (ver `music_audio_clock`).
    seek_lock: bool,
    tick: f32,
    /// Rolagem (em pixels) da lista de álbuns e da de faixas, e a de onde o arrasto começou.
    scroll: [f32; 2],
    scroll0: f32,
    drag_col: Option<usize>,
    /// Linha de status acima das listas (a GUI escreve: "Pendrive: 12 músicas", "Sem som: ...").
    note: String,
    peaks_want: Option<String>,
    /// arquivo de áudio que o Arquivos pediu para tocar e que a GUI ainda vai ler (tags/duração)
    open_want: Option<String>,
    /// player minimalista (só o cartão escuro, sem as listas)
    pub mini: bool,
    /// a faixa escolhida ainda não está tocando (carregando do pendrive/esperando o som): o relógio fica parado
    pub hold: bool,
    /// C3.156: faixa de vídeo/áudio do navegador isolada da biblioteca e do progresso do app Música.
    pub external: Option<ExternalPlayback>,
}
impl MusicState {
    /// Faixa atual (o navegador mostra o player da faixa que ele abriu).
    pub(super) fn current(&self) -> Option<&MusicTrack> { self.cur.and_then(|i| self.tracks.get(i)) }
    /// Linha de status escrita pela GUI ("Esperando o driver de som…").
    pub(super) fn note(&self) -> &str { &self.note }
    pub fn new() -> MusicState { MusicState { tracks: Vec::new(), albums: Vec::new(), sel: 0, cur: None, playing: false, pos: 0.0, seek_lock: false, tick: 0.0, scroll: [0.0; 2], scroll0: 0.0, drag_col: None, note: String::new(), peaks_want: None, open_want: None, mini: false, hold: false, external: None } }
}

fn group(tracks: &[MusicTrack]) -> Vec<(String, String, Vec<usize>)> {
    let mut albums: Vec<(String, String, Vec<usize>)> = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        match albums.iter_mut().find(|a| a.0 == t.artist && a.1 == t.album) {
            Some(a) => a.2.push(i),
            None => albums.push((t.artist.clone(), t.album.clone(), alloc::vec![i])),
        }
    }
    albums
}

pub(super) fn fmt_time(s: f32) -> String { let s = s.max(0.0) as u32; format!("{}:{:02}", s / 60, s % 60) }

const PAL: [(u8, u8, u8); 6] = [(0x2f, 0x8c, 0xff), (0x8a, 0x5c, 0xf0), (0x2e, 0xc4, 0xb6), (0xff, 0x7a, 0x59), (0xe0, 0x50, 0xa0), (0x4a, 0xc9, 0x6a)];
fn cover(cv: &mut Canvas, r: Rect, seed_s: &str, u: f32) {
    let seed = seed_s.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let (a, b) = (PAL[seed as usize % 6], PAL[(seed as usize / 6 + 2) % 6]);
    cv.rrect(r, r.w * 0.16, Paint::VGrad(rgb(a.0, a.1, a.2), rgb(b.0, b.1, b.2)), 1.0);
    let (nx, ny, k) = (r.cx(), r.cy(), r.w / 64.0);
    cv.circle(nx - 6.0 * k, ny + 12.0 * k, 7.0 * k, Paint::Solid(WHITE), 0.9);
    cv.line(nx + 0.5 * k, ny + 11.0 * k, nx + 0.5 * k, ny - 14.0 * k, 3.0 * k, argb(230, 255, 255, 255));
    cv.line(nx + 0.5 * k, ny - 14.0 * k, nx + 12.0 * k, ny - 8.0 * k, 3.0 * k, argb(230, 255, 255, 255));
    let _ = u;
}

struct Lay {
    banner: Rect, albums: Vec<Rect>, rows: Vec<Rect>, bar: Rect, art: Rect, wave: Rect,
    prev: Rect, play: Rect, next: Rect, vol: Rect, vol_icon: Rect, mini_btn: Rect,
    /// áreas visíveis das duas listas e o quanto cada uma pode rolar
    view: [Rect; 2], max: [f32; 2],
}
const ALBUM_H: f32 = 84.0;
const ROW_H: f32 = 50.0;
fn lay(body: Rect, u: f32, n_albums: usize, n_rows: usize, scroll: [f32; 2], mini: bool) -> Lay {
    if mini {
        let banner = Rect::new(body.x + 16.0 * u, body.y + 10.0 * u, body.w - 32.0 * u, 30.0 * u);
        let cw = (body.w - 32.0 * u).min(440.0 * u);
        let ch = (body.h - 56.0 * u).min(390.0 * u).max(300.0 * u);
        let card = Rect::new(body.cx() - cw * 0.5, (body.y + (body.h - ch) * 0.5).max(banner.y + banner.h + 8.0 * u), cw, ch);
        let c = card.y + card.h - 118.0 * u;
        let play = Rect::new(card.cx() - 28.0 * u, c - 28.0 * u, 56.0 * u, 56.0 * u);
        let prev = Rect::new(play.x - 72.0 * u, c - 24.0 * u, 48.0 * u, 48.0 * u);
        let next = Rect::new(play.x + play.w + 24.0 * u, c - 24.0 * u, 48.0 * u, 48.0 * u);
        let vol = Rect::new(card.x + 66.0 * u, card.y + card.h - 44.0 * u, card.w - 132.0 * u, 6.0 * u);
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        return Lay { banner, albums: Vec::new(), rows: Vec::new(), bar: card, art: none, wave: Rect::new(card.x + 28.0 * u, card.y + 24.0 * u, card.w - 56.0 * u, 4.0 * u),
            prev, play, next, vol, vol_icon: Rect::new(card.x + 22.0 * u, vol.cy() - 14.0 * u, 28.0 * u, 28.0 * u),
            mini_btn: Rect::new(card.x + card.w - 56.0 * u, card.y + 42.0 * u, 36.0 * u, 36.0 * u), view: [none; 2], max: [0.0; 2] };
    }
    let bar = Rect::new(body.x, body.y + body.h - 124.0 * u, body.w, 124.0 * u);
    let banner = Rect::new(body.x + 16.0 * u, body.y + 10.0 * u, body.w - 32.0 * u, 30.0 * u);
    let left_w = (body.w * 0.34).clamp(200.0 * u, 360.0 * u);
    let top = banner.y + banner.h + 10.0 * u;
    let rx = body.x + left_w + 8.0 * u;
    let view = [Rect::new(body.x, top, rx - body.x - 4.0 * u, bar.y - top), Rect::new(rx - 4.0 * u, top, body.x + body.w - rx + 4.0 * u, bar.y - top)];
    let max = [(n_albums as f32 * ALBUM_H * u - view[0].h + 8.0 * u).max(0.0), (n_rows as f32 * ROW_H * u - view[1].h + 8.0 * u).max(0.0)];
    let (sa, sr) = (scroll[0].clamp(0.0, max[0]), scroll[1].clamp(0.0, max[1]));
    let albums = (0..n_albums).map(|i| Rect::new(body.x + 16.0 * u, top + i as f32 * ALBUM_H * u - sa, left_w - 24.0 * u, 76.0 * u)).collect();
    let rows = (0..n_rows).map(|i| Rect::new(rx, top + i as f32 * ROW_H * u - sr, body.x + body.w - rx - 22.0 * u, 46.0 * u)).collect();
    let art = Rect::new(bar.x + 16.0 * u, bar.y + 12.0 * u, 72.0 * u, 72.0 * u);
    let c = bar.y + 54.0 * u;
    let play = Rect::new(bar.x + bar.w * 0.5 - 28.0 * u, c - 28.0 * u, 56.0 * u, 56.0 * u);
    let prev = Rect::new(play.x - 64.0 * u, c - 24.0 * u, 48.0 * u, 48.0 * u);
    let next = Rect::new(play.x + play.w + 16.0 * u, c - 24.0 * u, 48.0 * u, 48.0 * u);
    let vol = Rect::new(bar.x + bar.w - 190.0 * u, c - 5.0 * u, 140.0 * u, 10.0 * u);
    let vol_icon = Rect::new(vol.x - 34.0 * u, c - 14.0 * u, 28.0 * u, 28.0 * u);
    let wx = art.x + art.w + 14.0 * u + 40.0 * u;
    let wave = Rect::new(wx, bar.y + 62.0 * u, (prev.x - wx - 56.0 * u).max(60.0 * u), 22.0 * u);
    let mini_btn = Rect::new(bar.x + bar.w - 52.0 * u, bar.y + 8.0 * u, 40.0 * u, 30.0 * u);
    Lay { banner, albums, rows, bar, art, wave, prev, play, next, vol, vol_icon, mini_btn, view, max }
}

fn controls(cv: &mut Canvas, l: &Lay, u: f32, playing: bool, volume: f32, mini: bool) {
    // anterior / tocar-pausar / próxima
    let col = WHITE;
    let (pc, nc) = ((l.prev.cx(), l.prev.cy()), (l.next.cx(), l.next.cy()));
    cv.rrect(Rect::new(pc.0 - 11.0 * u, pc.1 - 10.0 * u, 3.0 * u, 20.0 * u), 1.0 * u, Paint::Solid(col), 1.0);
    cv.polyline(&[(pc.0 + 9.0 * u, pc.1 - 10.0 * u), (pc.0 - 5.0 * u, pc.1), (pc.0 + 9.0 * u, pc.1 + 10.0 * u), (pc.0 + 9.0 * u, pc.1 - 10.0 * u)], 2.4 * u, col);
    cv.rrect(Rect::new(nc.0 + 8.0 * u, nc.1 - 10.0 * u, 3.0 * u, 20.0 * u), 1.0 * u, Paint::Solid(col), 1.0);
    cv.polyline(&[(nc.0 - 9.0 * u, nc.1 - 10.0 * u), (nc.0 + 5.0 * u, nc.1), (nc.0 - 9.0 * u, nc.1 + 10.0 * u), (nc.0 - 9.0 * u, nc.1 - 10.0 * u)], 2.4 * u, col);
    cv.circle(l.play.cx(), l.play.cy(), 28.0 * u, Paint::Solid(argb(70, 255, 255, 255)), 1.0);
    let (mx, my) = (l.play.cx(), l.play.cy());
    if playing {
        cv.rrect(Rect::new(mx - 9.0 * u, my - 10.0 * u, 6.0 * u, 20.0 * u), 1.5 * u, Paint::Solid(col), 1.0);
        cv.rrect(Rect::new(mx + 3.0 * u, my - 10.0 * u, 6.0 * u, 20.0 * u), 1.5 * u, Paint::Solid(col), 1.0);
    } else {
        cv.polyline(&[(mx - 6.0 * u, my - 11.0 * u), (mx + 10.0 * u, my), (mx - 6.0 * u, my + 11.0 * u), (mx - 6.0 * u, my - 11.0 * u)], 3.0 * u, col);
    }
    // volume: alto-falante + trilho (o mesmo valor do painel de ajustes rápidos)
    let (sx, sy) = (l.vol_icon.cx(), l.vol_icon.cy());
    cv.rrect(Rect::new(sx - 9.0 * u, sy - 3.5 * u, 5.0 * u, 7.0 * u), 1.0 * u, Paint::Solid(DIM), 1.0);
    cv.tri((sx - 5.0 * u, sy - 3.5 * u), (sx + 1.0 * u, sy - 8.0 * u), (sx + 1.0 * u, sy + 8.0 * u), DIM);
    cv.tri((sx - 5.0 * u, sy + 3.5 * u), (sx + 1.0 * u, sy - 8.0 * u), (sx + 1.0 * u, sy + 8.0 * u), DIM);
    if volume > 0.0 { cv.arc(sx + 1.0 * u, sy, 6.0 * u, -0.9, 0.9, 1.6 * u, DIM); }
    if mini {
        // trilho fino e discreto, com alto-falante pequeno na esquerda e grande na direita
        cv.rrect(l.vol, 3.0 * u, Paint::Solid(rgb(0x34, 0x34, 0x3c)), 1.0);
        cv.rrect(Rect::new(l.vol.x, l.vol.y, (l.vol.w * volume).max(1.0), l.vol.h), 3.0 * u, Paint::Solid(WHITE), 1.0);
        if crate::theme::ferstyle() { super::stylekit::glow_knob(cv, l.vol.x + l.vol.w * volume, l.vol.cy(), 7.0 * u, crate::theme::fs::BLUE, u); }
        else { cv.circle(l.vol.x + l.vol.w * volume, l.vol.cy(), 7.0 * u, Paint::Solid(WHITE), 1.0); }
        let (bx, by) = (l.vol.x + l.vol.w + 26.0 * u, l.vol.cy());
        cv.rrect(Rect::new(bx - 9.0 * u, by - 3.5 * u, 5.0 * u, 7.0 * u), 1.0 * u, Paint::Solid(DIM), 1.0);
        cv.tri((bx - 5.0 * u, by - 3.5 * u), (bx + 1.0 * u, by - 8.0 * u), (bx + 1.0 * u, by + 8.0 * u), DIM);
        cv.tri((bx - 5.0 * u, by + 3.5 * u), (bx + 1.0 * u, by - 8.0 * u), (bx + 1.0 * u, by + 8.0 * u), DIM);
        cv.arc(bx + 1.0 * u, by, 6.0 * u, -0.9, 0.9, 1.6 * u, DIM);
        cv.arc(bx + 1.0 * u, by, 10.0 * u, -0.9, 0.9, 1.6 * u, DIM);
        return;
    }
    if crate::theme::ferstyle() {
        super::stylekit::ferstyle_track(cv, l.vol, volume, super::stylekit::FS_VOLUME);
        super::stylekit::glow_knob(cv, l.vol.x + l.vol.w * volume, l.vol.cy(), 10.0 * u, super::stylekit::FS_VOLUME, u);
        return;
    }
    cv.rrect(l.vol, 5.0 * u, Paint::Solid(rgb(0x30, 0x30, 0x38)), 1.0);
    cv.rrect(Rect::new(l.vol.x, l.vol.y, (l.vol.w * volume).max(1.0), l.vol.h), 5.0 * u, Paint::VGrad(ACCENT, rgb(0x1a, 0x5f, 0xd0)), 1.0);
    cv.circle(l.vol.x + l.vol.w * volume, l.vol.cy(), 10.0 * u, Paint::Solid(WHITE), 1.0);
}

/// Ícone do botão de modo: um cartãozinho (minimizar) / uma janela com listas (voltar).
fn mode_icon(cv: &mut Canvas, r: Rect, u: f32, mini: bool) {
    let (cx, cy) = (r.cx(), r.cy());
    cv.rrect(Rect::new(cx - 10.0 * u, cy - 8.0 * u, 20.0 * u, 16.0 * u), 4.0 * u, Paint::Solid(DIM), 1.0);
    cv.rrect(Rect::new(cx - 8.0 * u, cy - 6.0 * u, 16.0 * u, 12.0 * u), 3.0 * u, Paint::Solid(rgb(0x14, 0x14, 0x18)), 1.0);
    if mini { for k in 0..3 { cv.rrect(Rect::new(cx - 5.0 * u, cy - 4.5 * u + k as f32 * 3.6 * u, 10.0 * u, 1.6 * u), 0.8 * u, Paint::Solid(DIM), 1.0); } }
    else { cv.rrect(Rect::new(cx - 5.0 * u, cy - 3.0 * u, 10.0 * u, 6.0 * u), 2.0 * u, Paint::Solid(DIM), 1.0); }
}

fn draw_mini(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &MusicState, volume: f32, l: &Lay) {
    cv.rrect(body, 0.0, Paint::Solid(rgb(0x05, 0x05, 0x07)), 1.0);
    if !st.note.is_empty() {
        cv.rrect(l.banner, 15.0 * u, Paint::Solid(argb(46, 255, 159, 10)), 1.0);
        let t = fonts.fit(Weight::Regular, 13.0 * u, &st.note, l.banner.w - 24.0 * u);
        cv.text(fonts, Weight::Regular, 13.0 * u, &t, l.banner.cx(), l.banner.y + 7.0 * u, Align::Center, rgb(0xff, 0xb8, 0x4a));
    }
    let card = l.bar;
    cv.rrect(card, 30.0 * u, Paint::Solid(rgb(0x12, 0x12, 0x15)), 1.0);
    let cur = st.cur.and_then(|i| st.tracks.get(i));
    let frac = cur.map_or(0.0, |t| if t.secs > 0.0 { (st.pos / t.secs).clamp(0.0, 1.0) } else { 0.0 });
    cv.rrect(l.wave, 2.0 * u, Paint::Solid(rgb(0x2c, 0x2c, 0x33)), 1.0);
    if frac > 0.0 { cv.rrect(Rect::new(l.wave.x, l.wave.y, (l.wave.w * frac).max(2.0 * u), l.wave.h), 2.0 * u, Paint::Solid(WHITE), 1.0); }
    let tx = card.x + 28.0 * u;
    let tw = card.w - 56.0 * u - 44.0 * u;
    if let Some(t) = cur {
        let title = fonts.fit(Weight::Semi, 21.0 * u, &t.title, tw);
        cv.text(fonts, Weight::Semi, 21.0 * u, &title, tx, card.y + 44.0 * u, Align::Left, TEXT);
        let artist = fonts.fit(Weight::Regular, 14.0 * u, &t.artist, tw);
        cv.text(fonts, Weight::Regular, 14.0 * u, &artist, tx, card.y + 74.0 * u, Align::Left, DIM);
    } else {
        cv.text(fonts, Weight::Semi, 21.0 * u, "Nada tocando", tx, card.y + 44.0 * u, Align::Left, TEXT);
        cv.text(fonts, Weight::Regular, 14.0 * u, "Volte à lista e escolha uma música", tx, card.y + 74.0 * u, Align::Left, DIM);
    }
    mode_icon(cv, l.mini_btn, u, true);
    let ps = st.pos.max(0.0) as u32;
    cv.text(fonts, Weight::Light, 76.0 * u, &format!("{:02}:{:02}", ps / 60, ps % 60), card.cx(), card.y + 112.0 * u, Align::Center, TEXT);
    if let Some(t) = cur { cv.text(fonts, Weight::Regular, 13.0 * u, &format!("de {}", fmt_time(t.secs)), card.cx(), card.y + 202.0 * u, Align::Center, DIM); }
    controls(cv, l, u, st.playing, volume, true);
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, st: &MusicState, volume: f32) {
    let rows = st.albums.get(st.sel).map_or(0, |a| a.2.len());
    let l = lay(body, u, st.albums.len(), rows, st.scroll, st.mini);
    if st.mini { draw_mini(cv, fonts, u, body, st, volume, &l); return; }
    let lilac = rgb(0xc4, 0xab, 0xe6);
    cv.rrect(body, 0.0, Paint::Solid(rgb(0x0b, 0x0b, 0x0e)), 1.0);
    if !st.note.is_empty() {
        cv.rrect(l.banner, 15.0 * u, Paint::Solid(argb(46, 255, 159, 10)), 1.0);
        let t = fonts.fit(Weight::Regular, 13.0 * u, &st.note, l.banner.w - 24.0 * u);
        cv.text(fonts, Weight::Regular, 13.0 * u, &t, l.banner.cx(), l.banner.y + 7.0 * u, Align::Center, rgb(0xff, 0xb8, 0x4a));
    }
    if st.tracks.is_empty() {
        cv.text(fonts, Weight::Light, 24.0 * u, "Nenhuma música na biblioteca", body.cx(), body.y + 120.0 * u, Align::Center, TEXT);
        cv.text(fonts, Weight::Regular, 14.0 * u, "Espete um pendrive com músicas (.mp3, .m4a, .flac, .ogg, .opus, .wav)", body.cx(), body.y + 160.0 * u, Align::Center, DIM);
    }
    let saved_clip = cv.get_clip();
    cv.clip_intersect(l.view[0]);
    for (i, r) in l.albums.iter().enumerate() {
        if r.y + r.h < l.view[0].y || r.y > l.view[0].y + l.view[0].h { continue; }
        let on = i == st.sel;
        cv.rrect(*r, 16.0 * u, Paint::Solid(if on { rgb(0x3a, 0x2f, 0x54) } else { rgb(0x1b, 0x1b, 0x20) }), 1.0);
        let a = &st.albums[i];
        cover(cv, Rect::new(r.x + 8.0 * u, r.y + 8.0 * u, 60.0 * u, 60.0 * u), &a.1, u);
        let tw = r.w - 84.0 * u;
        let t = fonts.fit(Weight::Semi, 15.0 * u, &a.1, tw);
        cv.text(fonts, Weight::Semi, 15.0 * u, &t, r.x + 78.0 * u, r.y + 12.0 * u, Align::Left, TEXT);
        let t = fonts.fit(Weight::Regular, 13.0 * u, &a.0, tw);
        cv.text(fonts, Weight::Regular, 13.0 * u, &t, r.x + 78.0 * u, r.y + 34.0 * u, Align::Left, DIM);
        cv.text(fonts, Weight::Regular, 12.0 * u, &if a.2.len() == 1 { String::from("1 música") } else { format!("{} músicas", a.2.len()) }, r.x + 78.0 * u, r.y + 53.0 * u, Align::Left, rgb(0x6c, 0x6c, 0x78));
    }
    cv.set_clip_raw(saved_clip);
    cv.clip_intersect(l.view[1]);
    if let Some(a) = st.albums.get(st.sel) {
        for (n, (r, &ti)) in l.rows.iter().zip(&a.2).enumerate() {
            if r.y + r.h < l.view[1].y || r.y > l.view[1].y + l.view[1].h { continue; }
            let t = &st.tracks[ti];
            let now = st.cur == Some(ti);
            if now { cv.rrect(*r, 12.0 * u, Paint::Solid(argb(60, 196, 171, 230)), 1.0); }
            cv.text(fonts, Weight::Regular, 14.0 * u, &format!("{}", n + 1), r.x + 20.0 * u, r.y + 14.0 * u, Align::Center, if now { lilac } else { DIM });
            let title = fonts.fit(Weight::Regular, 16.0 * u, &t.title, r.w - 110.0 * u);
            cv.text(fonts, Weight::Regular, 16.0 * u, &title, r.x + 44.0 * u, r.y + 12.0 * u, Align::Left, if now { lilac } else { TEXT });
            cv.text(fonts, Weight::Regular, 14.0 * u, &fmt_time(t.secs), r.x + r.w - 16.0 * u, r.y + 14.0 * u, Align::Right, DIM);
        }
    }
    cv.set_clip_raw(saved_clip);
    // barras de rolagem (só quando a lista não cabe)
    for c in 0..2 {
        if l.max[c] > 0.0 {
            let track = Rect::new(l.view[c].x + l.view[c].w - 8.0 * u, l.view[c].y + 4.0 * u, 4.0 * u, l.view[c].h - 8.0 * u);
            let th = (track.h * track.h / (track.h + l.max[c])).max(24.0 * u).min(track.h);
            let top = (track.h - th) * (st.scroll[c].clamp(0.0, l.max[c]) / l.max[c]);
            cv.rrect(track, 2.0 * u, Paint::Solid(argb(40, 255, 255, 255)), 1.0);
            cv.rrect(Rect::new(track.x, track.y + top, track.w, th), 2.0 * u, Paint::Solid(argb(150, 196, 171, 230)), 1.0);
        }
    }
    // barra do player
    cv.rrect(l.bar, 0.0, Paint::Solid(rgb(0x14, 0x14, 0x18)), 1.0);
    cv.line(l.bar.x, l.bar.y, l.bar.x + l.bar.w, l.bar.y, 1.0, argb(40, 255, 255, 255));
    let cur = st.cur.and_then(|i| st.tracks.get(i));
    cover(cv, l.art, cur.map_or("", |t| t.album.as_str()), u);
    if let Some(t) = cur {
        let tw = (l.prev.x - l.art.x - l.art.w - 30.0 * u).max(60.0 * u);
        let title = fonts.fit(Weight::Semi, 16.0 * u, &t.title, tw);
        cv.text(fonts, Weight::Semi, 16.0 * u, &title, l.art.x + l.art.w + 14.0 * u, l.bar.y + 14.0 * u, Align::Left, TEXT);
        let artist = fonts.fit(Weight::Regular, 13.0 * u, &t.artist, tw);
        cv.text(fonts, Weight::Regular, 13.0 * u, &artist, l.art.x + l.art.w + 14.0 * u, l.bar.y + 38.0 * u, Align::Left, DIM);
        // forma de onda REAL do arquivo, tingida até a posição atual
        let frac = if t.secs > 0.0 { (st.pos / t.secs).clamp(0.0, 1.0) } else { 0.0 };
        let flat = alloc::vec![0u8; PEAKS];
        let peaks = if t.peaks.is_empty() { &flat } else { &t.peaks };
        let n = peaks.len().max(1);
        let bw = l.wave.w / n as f32;
        for (k, &p) in peaks.iter().enumerate() {
            let h = (3.0 + p as f32 / 255.0 * (l.wave.h - 3.0)).max(2.0);
            let x = l.wave.x + k as f32 * bw;
            cv.rrect(Rect::new(x, l.wave.cy() - h * 0.5, (bw * 0.7).max(1.0), h), 1.0, Paint::Solid(if (k as f32 / n as f32) < frac { lilac } else { rgb(0x4a, 0x44, 0x5c) }), 1.0);
        }
        cv.text(fonts, Weight::Regular, 11.0 * u, &fmt_time(st.pos), l.wave.x - 8.0 * u, l.wave.cy() - 7.0 * u, Align::Right, DIM);
        cv.text(fonts, Weight::Regular, 11.0 * u, &fmt_time(t.secs), l.wave.x + l.wave.w + 8.0 * u, l.wave.cy() - 7.0 * u, Align::Left, DIM);
    } else {
        cv.text(fonts, Weight::Regular, 14.0 * u, "Toque numa música", l.art.x + l.art.w + 14.0 * u, l.bar.y + 30.0 * u, Align::Left, DIM);
    }
    mode_icon(cv, l.mini_btn, u, false);
    controls(cv, &l, u, st.playing, volume, false);
    let _ = (PI, TAU);
}

impl Shell {
    pub(super) fn music_active(&self) -> bool { self.foreground() == Some(AppId::Music) }
    pub fn music_playing(&self) -> bool { self.music.external.as_ref().map_or(self.music.playing, |m| m.playing) }
    pub fn music_track(&self) -> Option<&str> { self.music.external.as_ref().map(|m| m.title.as_str()).or_else(|| self.music.cur.and_then(|i| self.music.tracks.get(i)).map(|t| t.title.as_str())) }
    pub fn music_pos(&self) -> f32 { self.music.external.as_ref().map_or(self.music.pos, |m| m.pos) }
    /// Caminho da saída de áudio ativa. O app Música mantém sua própria faixa em `self.music.cur`.
    pub fn music_path(&self) -> Option<&str> { self.music.external.as_ref().map(|m| m.path.as_str()).or_else(|| self.music.cur.and_then(|i| self.music.tracks.get(i)).map(|t| t.path.as_str())) }
    pub(super) fn music_external_owner(&self) -> Option<ExternalMediaOwner> { self.music.external.as_ref().map(|m| m.owner) }
    pub(super) fn music_external_start(&mut self, path: &str, owner: ExternalMediaOwner) {
        self.music_external_start_at(path, owner, 0.0);
    }
    pub(super) fn music_external_start_at(&mut self, path: &str, owner: ExternalMediaOwner, at: f32) {
        let at = if at.is_finite() { at.max(0.0) } else { 0.0 };
        if self.music.external.as_ref().is_some_and(|m| m.path == path && m.owner == owner) {
            if let Some(m) = self.music.external.as_mut() { m.playing = true; m.hold = true; m.pos = at; m.start_at = at; m.open_want = true; m.seek_lock = true; }
        } else {
            let resume_music = self.music.playing;
            self.music.playing = false;
            self.music.external = Some(ExternalPlayback { owner, path: path.into(), title: path.rsplit('/').next().unwrap_or(path).into(), artist: String::new(), secs: 0.0, pos: at, playing: true, hold: true, open_want: true, resume_music, start_at: at, seek_lock: false });
        }
        self.dirty = true;
    }
    pub(super) fn music_external_toggle(&mut self, path: &str, owner: ExternalMediaOwner) {
        let same = self.music.external.as_ref().is_some_and(|m| m.path == path && m.owner == owner);
        if same {
            if let Some(m) = self.music.external.as_mut() { m.playing = !m.playing; }
        } else { self.music_external_start(path, owner); }
        self.dirty = true;
    }
    pub(super) fn music_external_pause(&mut self, owner: ExternalMediaOwner) {
        if let Some(m) = self.music.external.as_mut().filter(|m| m.owner == owner) { m.playing = false; }
        self.dirty = true;
    }
    pub(super) fn music_external_seek(&mut self, f: f32, owner: ExternalMediaOwner) {
        if let Some(m) = self.music.external.as_mut().filter(|m| m.owner == owner) { m.pos = f.clamp(0.0, 1.0) * m.secs; m.seek_lock = true; self.dirty = true; }
    }
    pub(super) fn music_external_end(&mut self, owner: ExternalMediaOwner) {
        if self.music.external.as_ref().is_some_and(|m| m.owner == owner) {
            let m = self.music.external.take().unwrap();
            self.music.playing = m.resume_music;
            self.music.hold = false;
            self.dirty = true;
        }
    }
    /// Toca um arquivo de áudio escolhido no Arquivos. Se ele já está na biblioteca, toca na hora; senão pede à GUI para ler as tags
    /// (`take_music_open_request`) e responde com `music_opened`.
    pub(super) fn music_open_file(&mut self, path: &str, from: Rect) {
        if let Some(owner) = self.music_external_owner() { self.music_external_end(owner); }
        self.win_open(AppId::Music, from);
        if let Some(i) = self.music.tracks.iter().position(|t| t.path == path) { self.music_show_and_play(i); }
        else { self.music.open_want = Some(path.into()); self.say("Abrindo a música…".into()); }
        self.dirty = true;
    }
    /// Pula para a fração `f` (0..1) da faixa atual.
    #[cfg(test)]
    pub(super) fn music_seek_frac(&mut self, f: f32) {
        if let Some(secs) = self.music.current().map(|t| t.secs) { self.music.pos = f.clamp(0.0, 1.0) * secs; self.music.seek_lock = true; self.dirty = true; }
    }
    fn music_show_and_play(&mut self, ti: usize) {
        if let Some(a) = self.music.albums.iter().position(|a| a.2.contains(&ti)) { self.music.sel = a; self.music.scroll[1] = 0.0; }
        self.music_play_index(ti);
    }
    pub fn take_music_open_request(&mut self) -> Option<String> {
        if let Some(m) = self.music.external.as_mut() { if core::mem::replace(&mut m.open_want, false) { return Some(m.path.clone()); } }
        self.music.open_want.take()
    }
    /// Resposta de `take_music_open_request`: a faixa lida (com título, duração…) ou o motivo de não abrir.
    pub fn music_opened(&mut self, path: &str, res: Result<MusicTrack, String>) {
        if self.music.external.as_ref().is_some_and(|m| m.path == path) {
            let error = match res {
                Ok(t) => {
                    if let Some(m) = self.music.external.as_mut() { m.title = t.title; m.artist = t.artist; m.secs = t.secs; m.pos = m.start_at.min(t.secs.max(0.0)); m.hold = false; m.playing = true; }
                    None
                }
                Err(e) => {
                    if let Some(m) = self.music.external.as_mut() { m.playing = false; m.hold = false; }
                    Some(e)
                }
            };
            if let Some(e) = error { self.say(alloc::format!("Não consegui tocar: {e}")); }
            self.dirty = true;
            return;
        }
        match res {
            Ok(t) => {
                self.music_add(alloc::vec![t]);
                if let Some(i) = self.music.tracks.iter().position(|t| t.path == path) { self.music_show_and_play(i); }
            }
            Err(e) => self.say(alloc::format!("Não consegui tocar: {e}")),
        }
    }
    /// Para a reprodução (a GUI chama quando a faixa não abre).
    /// Liga/desliga o player minimalista (o botão do cartão faz o mesmo).
    pub fn music_set_mini(&mut self, on: bool) { if self.music.mini != on { self.music.mini = on; self.dirty = true; } }
    pub fn music_stop(&mut self) {
        if let Some(m) = self.music.external.as_mut() { m.playing = false; }
        else { self.music.playing = false; }
        self.dirty = true;
    }
    /// A GUI avisa: a faixa pedida ainda não começou a sair pelo som (carregando/esperando o driver/falhou). Enquanto `true`, o relógio não anda:
    /// antes ele corria "tocando" em silêncio (visto no aparelho: 0:53 de uma música que falhou ao ler o pendrive).
    /// C3.125: o relógio da faixa segue o som que DE FATO saiu (relógio de áudio do driver HDA). Diferença pequena é
    /// corrigida aqui; diferença grande é um pulo (seek) que o som ainda não seguiu e quem resolve é o driver de som.
    /// O vídeo do mesmo arquivo usa este relógio (`video_clock`), então imagem e som ficam presos ao áudio real.
    /// C3.125: relógio mestre = o áudio que realmente saiu pelo HDA (posição do mixer menos a fila do anel).
    ///
    /// Tocando, o relógio do som manda — mesmo que a estimativa pela tela tenha derivado mais que
    /// 0,4 s (um quadro longo ou o decodificador atrasado; antes, uma deriva grande travava a
    /// correção para sempre e o vídeo perdia o sincronismo). A única exceção é um pulo pendente:
    /// depois de um seek o mixer ainda reporta a posição antiga até a nova fonte chegar, então o
    /// relógio só volta a valer quando reportar algo a menos de 0,4 s do destino.
    pub fn music_audio_clock(&mut self, t: f32) {
        if !t.is_finite() { return; }
        fn follow(pos: &mut f32, seek_lock: &mut bool, t: f32) {
            if *seek_lock {
                if (t - *pos).abs() < 0.4 { *seek_lock = false; *pos = t; }
            } else {
                *pos = t;
            }
        }
        if let Some(m) = self.music.external.as_mut() {
            if m.playing && !m.hold { follow(&mut m.pos, &mut m.seek_lock, t); }
        } else if self.music.playing && !self.music.hold {
            follow(&mut self.music.pos, &mut self.music.seek_lock, t);
        }
    }
    pub fn music_hold(&mut self, on: bool) {
        if let Some(m) = self.music.external.as_mut() { if m.hold != on { m.hold = on; self.dirty = true; } }
        else if self.music.hold != on { self.music.hold = on; self.dirty = true; }
    }
    /// O app Música está aberto (em primeiro plano ou em segundo): só então a GUI varre pendrives atrás de músicas.
    pub fn music_window_open(&self) -> bool { self.win.wins.iter().any(|w| w.app == AppId::Music && !w.closing) }
    pub fn music_track_count(&self) -> usize { self.music.tracks.len() }
    /// Texto da faixa de status no alto do app (vazio esconde).
    pub fn set_music_note(&mut self, note: &str) { if self.music.note != note { self.music.note = note.into(); self.dirty = true; } }
    /// A GUI pergunta se alguma faixa tocando precisa de forma de onda (devolve o caminho uma vez).
    pub fn take_peaks_request(&mut self) -> Option<String> { self.music.peaks_want.take() }
    pub fn music_set_peaks(&mut self, path: &str, peaks: Vec<u8>) {
        if let Some(t) = self.music.tracks.iter_mut().find(|t| t.path == path) { t.peaks = peaks; self.dirty = true; }
    }
    /// Acrescenta faixas (de um pendrive, por exemplo) sem mexer no que está tocando.
    pub fn music_add(&mut self, tracks: Vec<MusicTrack>) {
        let key = self.music.albums.get(self.music.sel).map(|a| (a.0.clone(), a.1.clone()));
        for t in tracks { if t.path.is_empty() || !self.music.tracks.iter().any(|x| x.path == t.path) { self.music.tracks.push(t); } }
        self.music.albums = group(&self.music.tracks);
        if let Some(k) = key { if let Some(i) = self.music.albums.iter().position(|a| (a.0.clone(), a.1.clone()) == k) { self.music.sel = i; } }
        self.dirty = true;
    }
    /// Tira da biblioteca as faixas cujo caminho começa por `prefix` (pendrive removido). Se a faixa atual era uma delas, para.
    pub fn music_remove_under(&mut self, prefix: &str) {
        if self.music.external.as_ref().is_some_and(|m| m.path == prefix || m.path.starts_with(&alloc::format!("{}/", prefix.trim_end_matches('/')))) {
            if let Some(owner) = self.music_external_owner() { self.music_external_end(owner); }
        }
        let cur_path = self.music.cur.and_then(|i| self.music.tracks.get(i)).map(|t| t.path.clone());
        let key = self.music.albums.get(self.music.sel).map(|a| (a.0.clone(), a.1.clone()));
        self.music.tracks.retain(|t| t.path.is_empty() || !(t.path == prefix || t.path.starts_with(&alloc::format!("{}/", prefix.trim_end_matches('/')))));
        self.music.albums = group(&self.music.tracks);
        match cur_path.and_then(|p| if p.is_empty() { None } else { self.music.tracks.iter().position(|t| t.path == p) }) {
            Some(i) => self.music.cur = Some(i),
            None => {
                // era uma faixa embutida (indice continua valido porque elas vêm primeiro) ou foi removida
                let embedded = self.music.cur.is_some_and(|i| self.music.tracks.get(i).is_some_and(|t| t.path.is_empty()));
                if !embedded { self.music.cur = None; self.music.playing = false; self.music.pos = 0.0; }
            }
        }
        self.music.sel = key.and_then(|k| self.music.albums.iter().position(|a| (a.0.clone(), a.1.clone()) == k)).unwrap_or(0);
        self.dirty = true;
    }

    /// Biblioteca entregue pela GUI. Agrupa por (artista, álbum), mantendo a ordem recebida.
    pub fn set_music_library(&mut self, tracks: Vec<MusicTrack>) {
        let albums = group(&tracks);
        self.music.tracks = tracks;
        self.music.albums = albums;
        self.music.sel = 0;
        self.music.cur = None;
        self.music.playing = false;
        self.music.pos = 0.0;
        self.dirty = true;
    }

    pub(super) fn music_play_index(&mut self, ti: usize) {
        if self.music.tracks.get(ti).is_some_and(|t| !t.path.is_empty() && t.peaks.is_empty()) { self.music.peaks_want = Some(self.music.tracks[ti].path.clone()); }
        self.music.cur = Some(ti);
        self.music.pos = 0.0;
        // faixa nova: até o mixer trocar de fonte ele ainda reporta a posição da faixa anterior
        self.music.seek_lock = true;
        self.music.playing = true;
        self.dirty = true;
    }
    fn music_step(&mut self, dir: i32) {
        let Some(cur) = self.music.cur else { return };
        let Some(a) = self.music.albums.iter().find(|a| a.2.contains(&cur)) else { return };
        let p = a.2.iter().position(|&i| i == cur).unwrap_or(0) as i32 + dir;
        if p < 0 || p as usize >= a.2.len() {
            // fim do álbum: para (ou volta ao começo da faixa)
            self.music.pos = 0.0;
            if dir > 0 { self.music.playing = false; }
        } else {
            let ti = a.2[p as usize];
            self.music_play_index(ti);
        }
        self.dirty = true;
    }

    /// Avança o relógio da faixa (silenciosa) e passa para a próxima ao terminar.
    pub(super) fn music_update(&mut self, dt: f32) {
        // C3.156: cada sessão externa mantém seu próprio relógio. O HDA o corrige
        // quando disponível; este avanço é o fallback durante ausência de clock.
        if let Some(m) = self.music.external.as_mut() {
            if m.playing && !m.hold {
                m.pos += dt.max(0.0);
                if m.secs > 0.0 && m.pos >= m.secs { m.pos = m.secs; m.playing = false; }
            }
        }
        if !self.music.playing || self.music.hold { return; }
        let Some(secs) = self.music.cur.and_then(|i| self.music.tracks.get(i)).map(|t| t.secs) else { self.music.playing = false; return };
        self.music.pos += dt;
        if secs > 1.0 && self.music.pos >= secs { self.music_step(1); }
        self.music.tick += dt;
        if self.music.tick >= 0.1 && (self.music_active() || self.screen == Screen::Lock) { self.music.tick = 0.0; self.dirty = true; }
    }

    fn music_lay(&self) -> Lay {
        let rows = self.music.albums.get(self.music.sel).map_or(0, |a| a.2.len());
        lay(win::body_rect(self.w as f32, self.h as f32, self.u), self.u, self.music.albums.len(), rows, self.music.scroll, self.music.mini)
    }
    /// Começou um toque no corpo do app: qual lista (esquerda/direita) está sob o dedo e de onde ela partiu.
    pub(super) fn music_press(&mut self, x: f32, y: f32) {
        let l = self.music_lay();
        self.music.drag_col = (0..2).find(|&c| l.view[c].contains(x, y));
        if let Some(c) = self.music.drag_col { self.music.scroll0 = self.music.scroll[c].clamp(0.0, l.max[c]); }
    }
    pub(super) fn music_drag(&mut self, y: f32) {
        let Some(c) = self.music.drag_col else { return };
        let l = self.music_lay();
        self.music.scroll[c] = (self.music.scroll0 - (y - self.start.1)).clamp(0.0, l.max[c]);
        self.dirty = true;
    }
    /// Toque que começa sobre o controle de volume: ajusta e vira arraste. Devolve `true` se pegou.
    pub(super) fn music_down(&mut self, x: f32, y: f32) -> bool {
        let l = self.music_lay();
        if l.vol.inset(-16.0 * self.u).contains(x, y) { self.set_vol_frac((x - l.vol.x) / l.vol.w); true } else { false }
    }
    pub(super) fn music_vol_drag(&mut self, x: f32) {
        let l = self.music_lay();
        self.set_vol_frac((x - l.vol.x) / l.vol.w);
    }
    pub(super) fn music_tap(&mut self, x: f32, y: f32) {
        // Interação explícita com Música assume o controle do áudio e encerra a sessão externa anterior.
        if let Some(owner) = self.music_external_owner() { self.music_external_end(owner); }
        let l = self.music_lay();
        if l.mini_btn.inset(-6.0 * self.u).contains(x, y) { self.music.mini = !self.music.mini; self.dirty = true; return; }
        if l.view[0].contains(x, y) { if let Some(i) = l.albums.iter().position(|r| r.contains(x, y)) { self.music.sel = i; self.music.scroll[1] = 0.0; self.dirty = true; } return; }
        if l.view[1].contains(x, y) { if let Some(n) = l.rows.iter().position(|r| r.contains(x, y)) {
            if let Some(&ti) = self.music.albums.get(self.music.sel).and_then(|a| a.2.get(n)) { self.music_play_index(ti); }
        } return; }
        if l.play.inset(-8.0 * self.u).contains(x, y) {
            if self.music.cur.is_none() {
                if let Some(&ti) = self.music.albums.get(self.music.sel).and_then(|a| a.2.first()) { self.music_play_index(ti); }
            } else { self.music.playing = !self.music.playing; self.dirty = true; }
        } else if l.next.contains(x, y) { self.music_step(1); }
        else if l.prev.contains(x, y) {
            if self.music.pos > 3.0 { self.music.pos = 0.0; self.music.seek_lock = true; self.dirty = true; } else { self.music_step(-1); }
        } else if l.wave.inset(-12.0 * self.u).contains(x, y) {
            if let Some(t) = self.music.cur.and_then(|i| self.music.tracks.get(i)) { self.music.pos = ((x - l.wave.x) / l.wave.w).clamp(0.0, 1.0) * t.secs; self.music.seek_lock = true; self.dirty = true; }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wav(secs: f32, rate: u32, amp: i16) -> Vec<u8> {
        let n = (secs * rate as f32) as usize;
        let mut d = Vec::new();
        for i in 0..n { let v = if i < n / 2 { amp } else { amp / 10 }; d.extend_from_slice(&v.to_le_bytes()); d.extend_from_slice(&v.to_le_bytes()); }
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF"); b.extend_from_slice(&((36 + d.len()) as u32).to_le_bytes()); b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes()); b.extend_from_slice(&(rate * 4).to_le_bytes()); b.extend_from_slice(&4u16.to_le_bytes()); b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data"); b.extend_from_slice(&(d.len() as u32).to_le_bytes()); b.extend_from_slice(&d);
        b
    }
    #[test]
    fn wav_analysis_gives_duration_and_real_peaks() {
        let (s, p) = analyze_wav(&wav(2.0, 8000, 20000)).unwrap();
        assert!((s - 2.0).abs() < 0.01);
        assert_eq!(p.len(), PEAKS);
        assert!(p[10] > 150 && p[PEAKS - 10] < 40, "primeira metade alta, segunda baixa: {} {}", p[10], p[PEAKS - 10]);
        assert!(analyze_wav(b"RIFFxxxxWAVE").is_none() && analyze_wav(&[0; 4]).is_none());
    }
    fn lib() -> Vec<MusicTrack> {
        let t = |al: &str, ti: &str, secs: f32| MusicTrack { artist: "Art".into(), album: al.into(), title: ti.into(), secs, peaks: alloc::vec![100; PEAKS], path: String::new() };
        alloc::vec![t("A", "um", 3.0), t("A", "dois", 3.0), t("B", "tres", 5.0)]
    }
    #[test]
    fn library_groups_albums_plays_advances_and_stops_at_the_end() {
        let mut s = Shell::new(800, 600);
        s.set_music_library(lib());
        assert_eq!(s.music.albums.len(), 2);
        assert_eq!(s.music.albums[0].2, [0, 1]);
        s.music_play_index(0);
        assert!(s.music_playing());
        for _ in 0..40 { s.update(0.1); }
        assert_eq!(s.music_track(), Some("dois"), "a fila avancou sozinha");
        for _ in 0..40 { s.update(0.1); }
        assert!(!s.music_playing(), "fim do album: para");
    }
    fn usb(al: &str, ti: &str, path: &str) -> MusicTrack {
        MusicTrack { artist: "Pen".into(), album: al.into(), title: ti.into(), secs: 60.0, peaks: Vec::new(), path: path.into() }
    }
    #[test]
    fn usb_tracks_are_added_without_resetting_and_removed_with_the_drive() {
        let mut s = Shell::new(800, 600);
        s.set_music_library(lib());
        s.music_play_index(1);
        s.music_add(alloc::vec![usb("Rock", "a", "/usb/PEN/a.mp3"), usb("Rock", "b", "/usb/PEN/b.mp3")]);
        s.music_add(alloc::vec![usb("Rock", "a", "/usb/PEN/a.mp3")]);
        assert_eq!(s.music_track_count(), 5, "repetida não entra duas vezes");
        assert_eq!(s.music_track(), Some("dois"), "o que toca não é interrompido");
        assert_eq!(s.music_path(), Some(""));
        s.music_play_index(4);
        assert_eq!(s.take_peaks_request().as_deref(), Some("/usb/PEN/b.mp3"), "faixa sem forma de onda pede os picos");
        s.music_set_peaks("/usb/PEN/b.mp3", alloc::vec![9; PEAKS]);
        assert_eq!(s.music.tracks[4].peaks.len(), PEAKS);
        s.music_remove_under("/usb/PEN");
        assert_eq!(s.music_track_count(), 3);
        assert!(!s.music_playing() && s.music_track().is_none(), "pendrive saiu com a faixa tocando: para");
        // outra unidade cujo nome começa igual não é afetada
        s.music_add(alloc::vec![usb("X", "c", "/usb/PEN2/c.mp3")]);
        s.music_remove_under("/usb/PEN");
        assert_eq!(s.music_track_count(), 4);
    }
    #[test]
    fn removing_a_drive_keeps_an_embedded_track_playing() {
        let mut s = Shell::new(800, 600);
        s.set_music_library(lib());
        s.music_add(alloc::vec![usb("Rock", "a", "/usb/PEN/a.mp3")]);
        s.music_play_index(0);
        s.music_remove_under("/usb/PEN");
        assert!(s.music_playing() && s.music_track() == Some("um"));
    }
    #[test]
    fn long_lists_scroll_by_dragging_and_clamp() {
        let mut s = Shell::new(800, 600);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); }
        let many: Vec<MusicTrack> = (0..40).map(|i| usb("Big", &alloc::format!("t{i}"), &alloc::format!("/usb/P/{i}.mp3"))).collect();
        s.music_add(many);
        let u = s.u;
        let r = win::body_rect(s.w as f32, s.h as f32, u);
        s.win_open(AppId::Music, Rect::new(r.x + 10.0, r.y + 10.0, 100.0, 40.0));
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        let big = s.music.albums.iter().position(|a| a.1 == "Big").unwrap();
        s.music.sel = big;
        let l = s.music_lay();
        assert!(l.max[1] > 0.0 && l.max[0] == 0.0);
        let (x, y) = (l.view[1].x + 40.0, l.view[1].y + 100.0);
        s.pointer_down(x, y);
        s.pointer_move(x, y - 300.0);
        s.pointer_up(x, y - 300.0);
        assert!(s.music.scroll[1] > 200.0, "arrastar para cima rola a lista: {}", s.music.scroll[1]);
        assert_eq!(s.music.cur, None, "arrastar não toca nada");
        s.pointer_down(x, y);
        s.pointer_move(x, y - 100000.0);
        s.pointer_up(x, y - 100000.0);
        assert!(s.music.scroll[1] <= s.music_lay().max[1] + 0.01);
    }
    #[test]
    fn taps_play_pause_seek_and_volume_drag() {
        let mut s = Shell::new(800, 600);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); }
        s.set_music_library(lib());
        let u = s.u;
        let r = win::body_rect(s.w as f32, s.h as f32, u);
        s.win_open(AppId::Music, Rect::new(r.x + 10.0, r.y + 10.0, 100.0, 40.0));
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        let l = s.music_lay();
        let tap = |s: &mut Shell, rc: Rect| { s.pointer_down(rc.cx(), rc.cy()); s.pointer_up(rc.cx(), rc.cy()); };
        tap(&mut s, l.rows[1]);
        assert_eq!(s.music_track(), Some("dois"));
        tap(&mut s, l.play);
        assert!(!s.music_playing(), "pausa");
        tap(&mut s, l.play);
        assert!(s.music_playing());
        s.pointer_down(l.wave.x + l.wave.w * 0.5, l.wave.cy());
        s.pointer_up(l.wave.x + l.wave.w * 0.5, l.wave.cy());
        assert!((s.music_pos() - 1.5).abs() < 0.1, "tocar na onda busca");
        s.pointer_down(l.vol.x + l.vol.w * 0.2, l.vol.cy());
        s.pointer_move(l.vol.x + l.vol.w * 0.9, l.vol.cy());
        s.pointer_up(l.vol.x + l.vol.w * 0.9, l.vol.cy());
        assert!((s.volume() - 0.9).abs() < 0.02, "arrastar o volume: {}", s.volume());
        tap(&mut s, l.albums[1]);
        s.render();
        tap(&mut s, l.next);
    }

    #[test]
    fn mini_player_toggles_and_keeps_controls_working() {
        let mut s = Shell::new(800, 600);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); }
        s.set_music_library(lib());
        let u = s.u;
        let r = win::body_rect(s.w as f32, s.h as f32, u);
        s.win_open(AppId::Music, Rect::new(r.x + 10.0, r.y + 10.0, 100.0, 40.0));
        for _ in 0..300 { s.update(1.0 / 60.0); s.render(); }
        let tap = |s: &mut Shell, rc: Rect| { s.pointer_down(rc.cx(), rc.cy()); s.pointer_up(rc.cx(), rc.cy()); };
        let l = s.music_lay();
        tap(&mut s, l.rows[0]);
        tap(&mut s, l.mini_btn);
        assert!(s.music.mini);
        s.render();
        let m = s.music_lay();
        assert!(m.rows.is_empty() && m.bar.w < r.w);
        tap(&mut s, m.play);
        assert!(!s.music_playing(), "pausa no modo mini");
        tap(&mut s, m.next);
        assert_eq!(s.music_track(), Some("dois"));
        s.pointer_down(m.wave.x + m.wave.w * 0.5, m.wave.cy());
        s.pointer_up(m.wave.x + m.wave.w * 0.5, m.wave.cy());
        assert!(s.music_pos() > 0.5, "toque na linha de progresso busca");
        s.pointer_down(m.vol.x + m.vol.w * 0.25, m.vol.cy());
        s.pointer_move(m.vol.x + m.vol.w * 0.75, m.vol.cy());
        s.pointer_up(m.vol.x + m.vol.w * 0.75, m.vol.cy());
        assert!((s.volume() - 0.75).abs() < 0.03, "{}", s.volume());
        tap(&mut s, m.mini_btn);
        assert!(!s.music.mini, "volta para a lista");
    }

    #[test]
    fn unknown_duration_does_not_skip_the_track() {
        let mut s = Shell::new(800, 600);
        let mut t = lib();
        t[0].secs = 0.0;
        s.set_music_library(t);
        s.music_play_index(0);
        for _ in 0..120 { s.music_update(0.1); }
        assert_eq!(s.music_track(), Some("um"));
    }

    #[test]
    fn the_clock_stands_still_while_the_track_is_not_actually_playing() {
        let mut s = Shell::new(800, 600);
        s.set_music_library(lib());
        s.music_play_index(0);
        assert!(s.music_playing());
        s.music_hold(true);
        for _ in 0..120 { s.update(1.0 / 60.0); }
        assert!(s.music_pos() < 0.01, "carregando/falhou: o relógio não anda ({})", s.music_pos());
        assert!(s.music_playing(), "a intenção de tocar continua; só o tempo para");
        s.music_hold(false);
        for _ in 0..60 { s.update(1.0 / 60.0); }
        assert!(s.music_pos() > 0.9, "solto: volta a andar ({})", s.music_pos());
    }

    #[test]
    fn background_music_survives_minimize_and_app_switch_but_stops_on_close() {
        let mut s = Shell::new(800, 600);
        s.key(Key::Enter);
        for _ in 0..300 { s.update(1.0 / 60.0); }
        // faixas longas: cada `settle` avança 5 s, e as faixas de 3 s de `lib()` acabavam o álbum
        // (fim do álbum para a reprodução) antes da verificação
        s.set_music_library(lib().into_iter().map(|t| MusicTrack { secs: 600.0, ..t }).collect());
        let u = s.u;
        let r = win::body_rect(s.w as f32, s.h as f32, u);
        let from = Rect::new(r.x + 10.0, r.y + 10.0, 100.0, 40.0);
        let settle = |s: &mut Shell| { for _ in 0..300 { s.update(1.0 / 60.0); s.render(); } };
        // minimizar (setinha) mantém a reprodução e o relógio da faixa avança
        s.win_open(AppId::Music, from); settle(&mut s);
        s.music_play_index(0); s.music.pos = 1.5;
        assert!(s.music_playing());
        s.win_minimize(); settle(&mut s);
        let paused_at = s.music_pos();
        assert!(s.music_playing() && (paused_at - 1.5) > 0.1, "minimizar preserva a reprodução em segundo plano");
        // abrir outro app também não interrompe o áudio
        s.win_open(AppId::Music, from); settle(&mut s);
        s.music.playing = true;
        s.win_open(AppId::Notes, from); settle(&mut s);
        assert!(s.music_playing(), "trocar para outro app mantém o áudio em segundo plano");
        // fechar (X) encerra a reprodução
        s.win_open(AppId::Music, from); settle(&mut s);
        s.music.playing = true;
        let id = s.win.fg.unwrap();
        s.win_close(id); settle(&mut s);
        assert!(!s.music_playing());
        // fechar todas pausa
        s.win_open(AppId::Music, from); settle(&mut s);
        s.music.playing = true;
        s.win_close_all_windows();
        assert!(!s.music_playing());
    }

    #[test]
    fn audio_names_include_flac() {
        assert!(is_audio_name("Faixa.FLAC") && is_audio_name("a.mp3") && is_audio_name("b.wav"));
        assert!(is_audio_name("x.ogg") && is_audio_name("y.OGA"));
        assert!(is_audio_name("voz.opus") && is_audio_name("faixa.M4A") && is_audio_name("radio.aac") && !is_audio_name("._a.flac") && !is_audio_name("clipe.mp4"));
        assert!(is_audio_name("faixa.weba") && is_audio_name("show.MKA") && !is_audio_name("clipe.webm"));
    }

    #[test]
    fn c3125_track_clock_follows_the_audio_that_really_played_but_not_a_pending_seek() {
        let mut s = Shell::new(1024, 768);
        s.set_music_library(alloc::vec![MusicTrack { artist: "a".into(), album: "b".into(), title: "c".into(), secs: 60.0, peaks: Vec::new(), path: String::new() }]);
        s.music_play_index(0);
        s.music.playing = true;
        for _ in 0..60 { s.update(1.0 / 60.0); }
        let ui = s.music_pos();
        s.music_audio_clock(ui - 0.12); // o som saiu 120 ms atrás do relógio da tela
        assert!((s.music_pos() - (ui - 0.12)).abs() < 1e-4, "segue o áudio real");
        s.music_seek_frac(0.5); // pulo para 30 s: o som ainda não seguiu
        s.music_audio_clock(1.1);
        assert!((s.music_pos() - 30.0).abs() < 0.01, "não desfaz um pulo pendente");
        s.music.playing = false;
        s.music_audio_clock(31.0);
        assert!((s.music_pos() - 30.0).abs() < 0.01, "pausado: o relógio não anda");
    }
}
