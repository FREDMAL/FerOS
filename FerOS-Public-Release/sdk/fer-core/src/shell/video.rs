//! **Player de vídeo** (estado puro; quem decodifica é a GUI). O navegador mostra um `.mp4`, `.webm` ou `.mkv`
//! (baixado ou aberto pelo Arquivos) neste player: o shell pede à GUI para abrir/pular/fechar (`take_video_cmd`), diz em que tamanho quer os
//! quadros (`video_view`) e que instante mostrar (`video_clock`), e a GUI entrega o quadro já convertido
//! (`video_frame`). O áudio do mesmo arquivo (AAC, Opus ou Vorbis) toca pelo player de música; o relógio do vídeo segue o dele,
//! então som e imagem ficam juntos. Sem áudio, o relógio é o do próprio shell.
use super::*;
use core::cell::Cell;
use super::music::ExternalMediaOwner;

/// Pedido para a GUI.
#[derive(Clone, Debug, PartialEq)]
pub enum VideoCmd { Open(String), Seek(f32), /// C3.181: prévia do arraste da barra: mostra o quadro-chave antes do instante
    /// (aparece na hora) e vai refinando até ele; o pulo exato vem no `Seek` quando o dedo solta.
    Preview(f32), Close }

/// C3.181: arraste da barra de progresso em andamento.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scrub {
    /// Posição do dedo (0..1 da duração).
    pub frac: f32,
    /// Estava tocando antes do arraste (volta a tocar ao soltar).
    was_playing: bool,
    /// Última prévia pedida à GUI: instante (s) e quando (`Shell::time`).
    sent_t: f32,
    sent_at: f32,
}
/// Prévias do arraste: no máximo uma a cada 0,12 s, e só se o dedo andou pelo menos um quadro (0,04 s) desde a última.
const SCRUB_EVERY: f32 = 0.12;
const SCRUB_MIN_MOVE: f32 = 0.04;
/// Pulos dos botões e das setas.
pub const SKIP_SECS: f32 = 10.0;

/// O que a GUI informa ao abrir.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoInfo { pub width: u32, pub height: u32, pub secs: f32, pub has_audio: bool, /// "H.264", "VP8", "VP9", "AV1"
    /// ou o formato do som quando o arquivo só tem áudio (`width == 0`).
    pub codec: &'static str }

#[derive(Default)]
pub(super) struct VideoState {
    pub path: Option<String>,
    pub info: Option<VideoInfo>,
    pub frame: Option<Canvas>,
    /// C3.108: pixels do quadro anterior, devolvidos à GUI para o próximo (sem alocar 7 MB por quadro).
    spare: Option<Vec<u32>>,
    /// Instante do quadro mostrado e relógio próprio (vídeo sem áudio).
    pub shown: f32,
    pub clock: f32,
    /// C3.179: o som do arquivo acabou antes da imagem: o vídeo segue no relógio próprio a partir de onde o som parou,
    /// até o último quadro (antes, o fim do som encerrava o vídeo e a imagem parava antes do fim).
    pub audio_done: bool,
    pub playing: bool,
    pub ended: bool,
    pub status: String,
    out: Vec<VideoCmd>,
    /// Área (em pixels da tela) onde o quadro é desenhado; a GUI escala para caber.
    pub area: Option<Rect>,
    /// Aberto pelo navegador (ele fecha quando a aba deixa de mostrar o vídeo).
    pub from_browser: bool,
    // ───── C3.121: plano de vídeo ─────
    /// A GUI consegue escrever o vídeo direto no framebuffer (framebuffer linear, sem rotação). Sobrevive a abrir/fechar.
    pub overlay_cap: bool,
    /// Instante (`frame`) do quadro RGB guardado: se ficou para trás do `shown` (o plano mostrou outros), está velho.
    frame_pts: f32,
    /// Retângulo (canvas) onde este desenho deixou o buraco com a cor-chave; conferido no fim do `render`.
    pub(super) plane_try: Cell<Option<(usize, usize, usize, usize)>>,
    /// O desenho atual vai direto para o canvas principal em 1:1 (janela parada), não para uma cópia escalada ou miniatura.
    pub(super) direct: Cell<bool>,
    /// Algum desenho precisou do quadro em RGB e ele não existe/está velho: a GUI converte e redesenha.
    pub(super) want_rgb: Cell<bool>,
    /// Plano conferido no último `render` (retângulo do canvas inteiramente com a cor-chave, nada por cima).
    pub plane: Option<(usize, usize, usize, usize)>,
    /// Depois de algo cobrir o vídeo, fica no caminho RGB até este instante (`Shell::time`) antes de tentar o plano de novo.
    rgb_until: f32,
    rgb_mode: bool,
    /// C3.181: o dedo está arrastando a barra de progresso.
    pub(super) scrub: Option<Scrub>,
    /// C3.190: algum desenho deste `render` pôs o quadro do vídeo na tela (janela, miniatura do seletor de abertos).
    pub(super) drawn: Cell<bool>,
    /// C22.9: área (canvas) da interface que depende do instante mostrado (barra de progresso e "m:ss / m:ss"), como
    /// o último `render` a desenhou; `None` = nada na tela mostra o tempo (controles escondidos). A virada do segundo
    /// redesenha só ela, e não a tela inteira (o redesenho inteiro de 1800x1200 a cada segundo passava da borda do
    /// vblank seguinte e era o "engasgo" uma vez por segundo).
    pub(super) pos_rect: Cell<Option<Rect>>,
    /// C22.9: os controles desenhados somem neste instante (`Shell::time`); 0 = nada para esconder.
    pub(super) ui_until: Cell<f32>,
    /// C3.190: o último `render` não mostrou o vídeo (janela minimizada, outro app na frente): a GUI não pede, não
    /// converte e não apresenta quadros; o motor para de decodificar sozinho (fica sem superfície livre). O som continua.
    pub hidden: bool,
}

/// C3.121: cor do buraco do plano de vídeo (quase preto). Se qualquer coisa da interface pintar por cima (menu, sombra,
/// cursor, escurecimento, animação), algum pixel deixa de ter esta cor e o plano é recusado naquele quadro.
pub const PLANE_KEY: u32 = 0xFF01_0203;

impl VideoState {
    /// Desenha o quadro do vídeo centrado em `a`. Com o plano: só o buraco com a cor-chave (o vídeo vai direto ao
    /// framebuffer pela GUI). Sem o plano: o quadro RGB, como antes. Devolve `false` se não há quadro nenhum (a tela mostra
    /// a mensagem de "abrindo"/erro).
    pub(super) fn draw_frame(&self, cv: &mut Canvas, a: Rect) -> bool {
        self.drawn.set(true);
        let size = match (self.info, self.area) { (Some(i), Some(area)) if i.width > 0 => Some(fit(i.width, i.height, area.w, area.h)), _ => None };
        let place = |w: f32, h: f32| ((a.x + (a.w - w) * 0.5).round() as i32, (a.y + (a.h - h) * 0.5).round() as i32);
        if self.overlay_cap {
            let (w, h) = match size { Some((w, h)) => ((w as usize).max(1) as f32, (h as usize).max(1) as f32), None => return self.blit_rgb(cv, a) };
            let (x, y) = place(w, h);
            if self.direct.get() && !self.rgb_mode {
                if let Some(r) = cv.fill_ix(x, y, w as i32, h as i32, PLANE_KEY) {
                    if self.plane_try.get().is_none() { self.plane_try.set(Some(r)); }
                }
                return true;
            }
            // caminho RGB com o plano disponível: o quadro RGB pode estar velho (o plano mostrou os seguintes)
            let fresh = self.frame.is_some() && self.frame_pts >= self.shown;
            if !fresh { self.want_rgb.set(true); }
            if self.frame.is_none() { cv.fill_ix(x, y, w as i32, h as i32, PLANE_KEY); return true; }
        }
        self.blit_rgb(cv, a)
    }
    fn blit_rgb(&self, cv: &mut Canvas, a: Rect) -> bool {
        let Some(f) = self.frame.as_ref() else { return false };
        let (x, y) = (a.x + (a.w - f.w as f32) * 0.5, a.y + (a.h - f.h as f32) * 0.5);
        cv.blit_region(f, 0, 0, x.round() as i32, y.round() as i32, f.w as i32, f.h as i32);
        true
    }
}

/// Arquivo que o player de vídeo do navegador abre: MP4 (H.264, AV1) e WebM/Matroska (VP8, VP9, AV1).
pub fn is_video_name(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [".mp4", ".m4v", ".mov", ".webm", ".mkv"].iter().any(|e| l.ends_with(e)) && !l.starts_with("._")
}

fn fit(vw: u32, vh: u32, bw: f32, bh: f32) -> (f32, f32) {
    if vw == 0 || vh == 0 { return (bw, bh); }
    let k = (bw / vw as f32).min(bh / vh as f32);
    (vw as f32 * k, vh as f32 * k)
}

impl Shell {
    // ───────────── para a GUI ─────────────
    pub fn take_video_cmd(&mut self) -> Option<VideoCmd> { if self.video.out.is_empty() { None } else { Some(self.video.out.remove(0)) } }
    /// Resposta ao `Open`: dimensões e duração, ou o motivo de não abrir.
    pub fn video_opened(&mut self, path: &str, r: Result<VideoInfo, String>) {
        if self.video.path.as_deref() != Some(path) { return; }
        match r {
            Ok(info) => {
                self.video.info = Some(info);
                self.video.status.clear();
                self.video.clock = 0.0;
                self.video.audio_done = false;
                self.video.playing = true;
                self.video.ended = false;
                // o som do mesmo arquivo toca pelo player de música (o MP4 tem a faixa AAC)
                if info.has_audio { self.music_external_start(path, ExternalMediaOwner::Video); }
            }
            Err(e) => { self.video.status = e; self.video.playing = false; }
        }
        self.dirty = true;
    }
    /// Instante (s) que deve estar na tela agora, se o vídeo está tocando.
    pub fn video_clock(&self) -> Option<f32> {
        let _path = self.video.path.as_deref()?;
        if !self.video.playing { return None; }
        let info = self.video.info?;
        if info.has_audio && self.music_external_owner() == Some(ExternalMediaOwner::Video) && self.music_playing() { return Some(self.music_pos()); }
        Some(self.video.clock)
    }
    /// C3.181: vídeo parado (pausa, arraste da barra, fim): o instante cujo quadro deve ficar na tela. Pular com o vídeo
    /// pausado atualiza a imagem (antes, o caminho do FerMedia só mostrava quadro com o vídeo tocando). `None` tocando.
    pub fn video_still(&self) -> Option<f32> {
        let _path = self.video.path.as_deref()?;
        let info = self.video.info?;
        if self.video.playing || info.width == 0 { return None; }
        Some(self.video.scrub.map_or(self.video.clock, |s| s.sent_t.max(0.0)))
    }
    /// Arquivo e tamanho (pixels) em que a GUI deve entregar os quadros.
    pub fn video_view(&self) -> Option<(String, usize, usize)> {
        if self.video.hidden { return None; }
        let (p, info, a) = (self.video.path.clone()?, self.video.info?, self.video.area?);
        let (w, h) = fit(info.width, info.height, a.w, a.h);
        Some((p, (w as usize).max(1), (h as usize).max(1)))
    }
    /// Quadro novo (já no tamanho de `video_view`), do instante `pts`.
    pub fn video_frame(&mut self, path: &str, pts: f32, w: usize, h: usize, px: Vec<u32>) {
        if self.video.path.as_deref() != Some(path) || px.len() != w * h { self.video.spare = Some(px); return; }
        if let Some(old) = self.video.frame.replace(Canvas::from_px(w, h, px)) { self.video.spare = Some(old.px); }
        self.video.shown = pts;
        self.video.frame_pts = pts;
        self.dirty = true;
    }

    // ───────────── C3.121: plano de vídeo (para a GUI) ─────────────
    /// A GUI diz se consegue escrever o vídeo direto no framebuffer (framebuffer linear sem rotação).
    pub fn set_video_overlay(&mut self, cap: bool) {
        if self.video.overlay_cap != cap { self.video.overlay_cap = cap; self.video.plane = None; self.dirty = true; }
    }
    /// Retângulo do canvas onde o vídeo deve ir direto ao framebuffer, conferido no último `render` (nada por cima).
    /// `None`: o vídeo vai em RGB pelo canvas, como antes.
    pub fn video_plane(&self) -> Option<(usize, usize, usize, usize)> { self.video.plane }
    /// O último `render` precisou do quadro em RGB (algo cobriu o vídeo, ou o RGB guardado estava velho). A GUI converte o
    /// quadro atual (`video_frame`) e chama `render` de novo ANTES de apresentar, para não piscar o buraco.
    pub fn take_video_wants_rgb(&mut self) -> bool { self.video.want_rgb.take() }
    /// A GUI escreveu o quadro `pts` no plano (sem passar pelo canvas). Só pede redesenho da interface quando o segundo
    /// mostrado muda (relógio e barra de progresso); o resto da tela não é redesenhado a cada quadro de vídeo.
    pub fn video_plane_frame(&mut self, path: &str, pts: f32) {
        if self.video.path.as_deref() != Some(path) { return; }
        if pts.floor() != self.video.shown.floor() {
            if let Some(r) = self.video.pos_rect.get() { self.request_redraw_rect(r); }
        }
        self.video.shown = pts;
        // C3.122: com o plano mostrando o vídeo, os buffers RGB (quadro + reserva, até ~8 MB cada na tela cheia) não servem
        // para nada e já estão velhos: devolvidos ao heap. Se algo cobrir o vídeo, a GUI converte o quadro atual de novo.
        self.video.frame = None;
        self.video.spare = None;
    }
    /// Fim do `render`: confere o buraco. Se algo pintou por cima, recusa o plano, pede o quadro em RGB e redesenho.
    pub(super) fn video_plane_finish(&mut self, partial: bool) {
        let tried = self.video.plane_try.take();
        // C22.9: redesenho parcial fora do plano: o buraco do quadro anterior continua igual (nada foi pintado nele)
        if partial && tried.is_none() { self.video.hidden = self.video.path.is_some() && !self.video.drawn.get(); return; }
        self.video.plane = None;
        // C3.190: vídeo aberto que nenhum desenho mostrou = escondido (volta na hora em que um desenho o mostrar)
        self.video.hidden = self.video.path.is_some() && !self.video.drawn.get();
        let Some(r) = tried else { return };
        if self.cv.all_eq(r, PLANE_KEY) {
            self.video.plane = Some(r);
        } else {
            self.video.rgb_until = self.time + 0.5;
            self.video.want_rgb.set(true);
            self.dirty = true;
        }
    }
    /// Começo do `render`: decide se este quadro tenta o plano.
    pub(super) fn video_plane_begin(&mut self) {
        self.video.plane_try.set(None);
        self.video.drawn.set(false);
        self.video.pos_rect.set(None);
        self.video.ui_until.set(0.0);
        self.video.rgb_mode = self.time < self.video.rgb_until;
    }
    /// Buffer para a GUI converter o próximo quadro (os pixels do penúltimo, ou um vazio).
    /// C3.190: o vídeo aberto não está na tela (a GUI pausa a apresentação e a decodificação).
    pub fn video_hidden(&self) -> bool { self.video.hidden }
    pub fn video_buffer(&mut self) -> Vec<u32> { self.video.spare.take().unwrap_or_default() }
    /// O vídeo acabou (não há mais quadros).
    pub fn video_ended(&mut self, path: &str) {
        if self.video.path.as_deref() != Some(path) { return; }
        let has_audio = self.video.info.is_some_and(|i| i.has_audio);
        // com áudio, quem manda é o som: o vídeo termina quando a música termina
        if !has_audio || !self.music_playing() { self.video.playing = false; self.video.ended = true; self.music_external_end(ExternalMediaOwner::Video); self.dirty = true; }
    }

    // ───────────── para o navegador ─────────────
    /// Abre `path` no player (se ainda não for o atual).
    pub(super) fn video_open(&mut self, path: &str) {
        if self.video.path.as_deref() == Some(path) { return; }
        if self.video.path.is_some() { self.video.out.push(VideoCmd::Close); }
        self.music_external_end(ExternalMediaOwner::Video);
        self.music_external_end(ExternalMediaOwner::Browser);
        self.video = VideoState { path: Some(path.into()), status: "Abrindo o vídeo…".into(), area: self.video.area, overlay_cap: self.video.overlay_cap, ..Default::default() };
        self.video.out.push(VideoCmd::Open(path.into()));
        self.dirty = true;
    }
    pub(super) fn video_close(&mut self) {
        let Some(_p) = self.video.path.take() else { return };
        self.music_external_end(ExternalMediaOwner::Video);
        self.video = VideoState { area: self.video.area, overlay_cap: self.video.overlay_cap, ..Default::default() };
        self.video.out.push(VideoCmd::Close);
        self.dirty = true;
    }
    pub(super) fn video_toggle(&mut self) {
        let Some(p) = self.video.path.clone() else { return };
        let Some(info) = self.video.info else { return };
        if self.video.ended {
            self.video_seek_frac(0.0);
            self.video.ended = false;
            self.video.playing = true;
            if info.has_audio { self.music_external_start_at(&p, ExternalMediaOwner::Video, 0.0); }
            self.dirty = true;
            return;
        }
        self.video.playing = !self.video.playing;
        if info.has_audio {
            if self.music_external_owner() == Some(ExternalMediaOwner::Video) {
                if self.music_playing() != self.video.playing { self.music_external_toggle(&p, ExternalMediaOwner::Video); }
            } else if self.video.playing {
                // C3.156: retoma o áudio no mesmo PTS em que a janela foi deixada.
                let at = self.video.clock;
                self.music_external_start_at(&p, ExternalMediaOwner::Video, at);
                self.video.out.push(VideoCmd::Seek(at));
            }
        }
        self.dirty = true;
    }
    pub(super) fn video_seek_frac(&mut self, f: f32) {
        let Some(info) = self.video.info else { return };
        let t = f.clamp(0.0, 1.0) * info.secs;
        self.video.clock = t;
        self.video.ended = false;
        if self.video.audio_done && info.has_audio {
            // o som tinha acabado: voltar para tras religa o som do arquivo nesse ponto
            self.video.audio_done = false;
            if let Some(p) = self.video.path.clone() { self.music_external_start_at(&p, ExternalMediaOwner::Video, t); }
        } else if info.has_audio { self.music_external_seek(f, ExternalMediaOwner::Video); }
        self.video.out.push(VideoCmd::Seek(t));
        self.dirty = true;
    }
    // ───────────── C3.181: controle completo (arrastar a barra, pular 10 s) ─────────────
    /// Liga/desliga a reprodução sem mexer na posição (o som do arquivo acompanha).
    fn video_set_playing(&mut self, on: bool) {
        let (Some(p), Some(info)) = (self.video.path.clone(), self.video.info) else { return };
        self.video.playing = on;
        if on { self.video.ended = false; }
        if info.has_audio && !self.video.audio_done {
            if self.music_external_owner() == Some(ExternalMediaOwner::Video) {
                if self.music_playing() != on { self.music_external_toggle(&p, ExternalMediaOwner::Video); }
            } else if on {
                let at = self.video.clock;
                self.music_external_start_at(&p, ExternalMediaOwner::Video, at);
            }
        }
        self.dirty = true;
    }
    /// Posição mostrada na barra (s): a do dedo durante o arraste, senão a do quadro na tela.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn video_bar_pos(&self) -> f32 {
        let secs = self.video.info.map_or(0.0, |i| i.secs);
        match self.video.scrub { Some(s) => s.frac * secs, None => self.video.shown.max(0.0).min(secs) }
    }
    /// Instante atual para os pulos relativos (relógio do som tocando; o guardado na pausa).
    fn video_now(&self) -> f32 { self.video.scrub.map(|s| s.frac * self.video.info.map_or(0.0, |i| i.secs)).or_else(|| self.video_clock()).unwrap_or(self.video.clock) }
    /// Dedo encostou na barra em `f` (0..1): pausa som e imagem e mostra a prévia daquele ponto.
    pub(super) fn video_scrub_begin(&mut self, f: f32) {
        let Some(info) = self.video.info else { return };
        if info.secs <= 0.0 { return; }
        let was = match self.video.scrub { Some(s) => s.was_playing, None => self.video.playing && !self.video.ended };
        if self.video.playing { self.video_set_playing(false); }
        self.video.scrub = Some(Scrub { frac: f.clamp(0.0, 1.0), was_playing: was, sent_t: -1.0, sent_at: f32::NEG_INFINITY });
        self.video_scrub_preview(true);
        self.dirty = true;
    }
    /// Dedo andando na barra.
    pub(super) fn video_scrub_move(&mut self, f: f32) {
        let Some(s) = self.video.scrub.as_mut() else { return };
        let f = f.clamp(0.0, 1.0);
        if (s.frac - f).abs() > 1e-5 { s.frac = f; self.dirty = true; }
        self.video_scrub_preview(false);
    }
    /// Pede a prévia do ponto do dedo (limitada a uma a cada `SCRUB_EVERY`; a última sai quando o dedo para).
    fn video_scrub_preview(&mut self, force: bool) {
        let Some(info) = self.video.info else { return };
        let Some(s) = self.video.scrub.as_mut() else { return };
        let t = s.frac * info.secs;
        if !force && ((t - s.sent_t).abs() < SCRUB_MIN_MOVE || self.time - s.sent_at < SCRUB_EVERY) { return; }
        s.sent_t = t;
        s.sent_at = self.time;
        self.video.clock = t;
        self.video.ended = false;
        self.video.out.push(VideoCmd::Preview(t));
    }
    /// Dedo soltou: pulo exato para onde ele parou (imagem e som) e volta a tocar se tocava.
    pub(super) fn video_scrub_end(&mut self) {
        let Some(s) = self.video.scrub.take() else { return };
        let Some(info) = self.video.info else { return };
        self.video_seek_frac(s.frac);
        let at_end = s.frac * info.secs >= info.secs - 0.05;
        if s.was_playing && !at_end { self.video_set_playing(true); }
        else {
            // parado (ou solto no fim): o som do arquivo não pode ter religado sozinho no pulo
            self.video.playing = true;
            self.video_set_playing(false);
            // solto no fim: como se tivesse acabado (tocar recomeça do início)
            if at_end { self.video.ended = true; }
        }
        self.dirty = true;
    }
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn video_scrubbing(&self) -> bool { self.video.scrub.is_some() }
    /// Pula `d` segundos (negativo volta), imagem e som juntos; tocando continua tocando.
    pub(super) fn video_skip(&mut self, d: f32) {
        let Some(info) = self.video.info else { return };
        if info.secs <= 0.0 || self.video.scrub.is_some() { return; }
        let t = (self.video_now() + d).clamp(0.0, info.secs);
        let was = self.video.playing;
        self.video_seek_frac(t / info.secs);
        // pausado continua pausado (o pulo pode ter religado o som que tinha acabado)
        if !was { self.video.playing = true; self.video_set_playing(false); }
    }

    /// Relógio próprio (vídeo sem áudio) e redesenho enquanto toca.
    pub(super) fn video_update(&mut self, dt: f32) {
        // C22.9: os controles desenhados venceram: um redesenho os esconde (antes, a virada do segundo fazia isso)
        let until = self.video.ui_until.get();
        if until > 0.0 && self.time >= until { self.video.ui_until.set(0.0); self.dirty = true; }
        let Some(info) = self.video.info else { return };
        // C3.181: o dedo parou na barra: a última prévia sai mesmo sem movimento novo
        if self.video.scrub.is_some() { self.video_scrub_preview(false); }
        if !self.video.playing { return; }
        if info.has_audio && !self.video.audio_done && self.music_external_owner() == Some(ExternalMediaOwner::Video) {
            if self.music_playing() {
                // C3.179: guarda onde o som esta, para continuar dali se ele acabar antes da imagem
                self.video.clock = self.music_pos();
            } else {
                self.music_external_end(ExternalMediaOwner::Video);
                if self.video.clock + 0.25 < info.secs {
                    // o som acabou e a imagem nao: segue no relogio proprio ate o ultimo quadro (a GUI avisa o fim real)
                    self.video.audio_done = true;
                } else {
                    self.video.clock = info.secs;
                    self.video.playing = false;
                    self.video.ended = true;
                }
                self.dirty = true;
            }
        } else if !info.has_audio || self.video.audio_done {
            self.video.clock += dt;
            if self.video.clock >= info.secs { self.video.clock = info.secs; self.video.playing = false; self.video.ended = true; self.dirty = true; }
        }
        // C3.121: com o plano ativo, quadro novo NÃO redesenha a interface inteira (`video_plane_frame` cuida do relógio)
        // C3.190: escondido (janela minimizada, outro app na frente), nada do vídeo está na tela: não redesenha. Antes
        // um vídeo tocando minimizado redesenhava a interface inteira a cada volta (o plano fica desligado quando o vídeo
        // não aparece), e era isso o "Desenho" alto com o vídeo minimizado.
        if self.video.plane.is_none() && !self.video.hidden { self.dirty = true; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// C3.190: vídeo que nenhum desenho mostrou fica escondido: sem quadros pedidos, sem redesenho a cada volta; um
    /// desenho que o mostre traz de volta na hora.
    #[test]
    fn c3190_video_not_drawn_is_hidden_and_stops_redrawing() {
        let mut s = Shell::new(1024, 768);
        s.video.area = Some(Rect::new(0.0, 100.0, 800.0, 450.0));
        s.video_open("/downloads/clipe.mp4");
        s.take_video_cmd();
        s.video_opened("/downloads/clipe.mp4", Ok(VideoInfo { width: 640, height: 360, secs: 60.0, has_audio: false, codec: "H.264" }));
        assert!(s.video_view().is_some());
        // um render sem desenhar o vídeo (janela minimizada)
        s.video_plane_begin();
        s.video_plane_finish(false);
        assert!(s.video_hidden() && s.video_view().is_none(), "escondido: a GUI nao pede quadro");
        s.dirty = false;
        s.video_update(1.0 / 60.0);
        assert!(!s.dirty, "escondido: tocando nao redesenha a interface");
        assert!(s.video_clock().is_some(), "o relogio (e o som) continuam");
        // um render que mostra o vídeo
        s.video_plane_begin();
        let mut cv = Canvas::new(1024, 768);
        s.video.draw_frame(&mut cv, Rect::new(0.0, 100.0, 800.0, 450.0));
        s.video_plane_finish(false);
        assert!(!s.video_hidden() && s.video_view().is_some(), "voltou para a tela: quadros de novo");
    }

    #[test]
    fn open_seek_toggle_and_clock_follow_the_audio() {
        let mut s = Shell::new(1024, 768);
        s.video.area = Some(Rect::new(0.0, 100.0, 800.0, 450.0));
        s.video_open("/downloads/clipe.mp4");
        assert_eq!(s.take_video_cmd(), Some(VideoCmd::Open("/downloads/clipe.mp4".into())));
        // sem resposta ainda: nada para mostrar
        assert!(s.video_clock().is_none() && s.video_view().is_none());
        s.video_opened("/downloads/clipe.mp4", Ok(VideoInfo { width: 1280, height: 720, secs: 10.0, has_audio: true, codec: "H.264" }));
        assert_eq!(s.video_view(), Some(("/downloads/clipe.mp4".into(), 800, 450)), "16:9 cabendo na área");
        // o áudio é pedido ao player de música; quando ele toca, o relógio do vídeo é o dele
        assert_eq!(s.take_music_open_request().as_deref(), Some("/downloads/clipe.mp4"));
        s.music_opened("/downloads/clipe.mp4", Ok(crate::shell::MusicTrack { artist: String::new(), album: "downloads".into(), title: "clipe".into(), secs: 10.0, peaks: Vec::new(), path: "/downloads/clipe.mp4".into() }));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        let c = s.video_clock().unwrap();
        assert!((c - s.music_pos()).abs() < 1e-6 && c > 0.9, "{c}");
        // quadro chega
        s.video_frame("/downloads/clipe.mp4", 1.0, 800, 450, alloc::vec![0xFF112233; 800 * 450]);
        assert!(s.video.frame.is_some());
        // C3.108: o quadro seguinte usa os pixels do anterior (nada de alocar 1,4 MB por quadro aqui; 7 MB em 1080p)
        assert!(s.video_buffer().is_empty(), "ainda não há quadro anterior");
        s.video_frame("/downloads/clipe.mp4", 1.04, 800, 450, alloc::vec![0xFF445566; 800 * 450]);
        let back = s.video_buffer();
        assert_eq!((back.len(), back[0]), (800 * 450, 0xFF112233), "o shell devolve os pixels do quadro anterior");
        assert_eq!(s.video.frame.as_ref().unwrap().px[0], 0xFF445566);
        s.video_frame("/downloads/clipe.mp4", 1.08, 800, 450, back);
        // pausa: som e vídeo juntos
        s.video_toggle();
        assert!(!s.music_playing() && s.video_clock().is_none());
        s.video_toggle();
        assert!(s.music_playing());
        // seek: os dois pulam
        s.video_seek_frac(0.5);
        assert_eq!(s.take_video_cmd(), Some(VideoCmd::Seek(5.0)));
        assert!((s.music_pos() - 5.0).abs() < 0.01);
        // fechar para o som
        s.video_close();
        assert!(!s.music_playing());
        assert_eq!(s.take_video_cmd(), Some(VideoCmd::Close));
    }
    #[test]
    fn video_audio_uses_an_external_session_without_overwriting_music_library_progress() {
        let mut s = Shell::new(1024, 768);
        let track = MusicTrack { artist: "Artista".into(), album: "Álbum".into(), title: "Minha música".into(), secs: 180.0, peaks: Vec::new(), path: "/music/minha.mp3".into() };
        s.music_add(alloc::vec![track]);
        s.music_play_index(0);
        s.music.pos = 42.0;
        s.video.area = Some(Rect::new(0.0, 0.0, 800.0, 450.0));
        s.video_open("/videos/clipe.mp4");
        s.video_opened("/videos/clipe.mp4", Ok(VideoInfo { width: 1920, height: 1080, secs: 90.0, has_audio: true, codec: "H.264" }));
        assert_eq!(s.take_music_open_request().as_deref(), Some("/videos/clipe.mp4"));
        s.music_opened("/videos/clipe.mp4", Ok(MusicTrack { artist: String::new(), album: "Vídeo".into(), title: "Clipe de teste".into(), secs: 90.0, peaks: Vec::new(), path: "/videos/clipe.mp4".into() }));
        assert_eq!(s.music.tracks.len(), 1, "áudio do vídeo não entra na biblioteca Música");
        assert_eq!(s.music.tracks[0].title, "Minha música");
        assert!((s.music.pos - 42.0).abs() < 0.001, "progresso da música permanece independente");
        assert_eq!(s.music_path(), Some("/videos/clipe.mp4"), "o decoder recebe a sessão externa ativa");
        assert_eq!(s.music_track(), Some("Clipe de teste"));
        s.music_audio_clock(7.0);
        assert!((s.video_clock().unwrap() - 7.0).abs() < 0.001, "clock externo atualiza o relógio da sessão de vídeo");
        assert!((s.music.pos - 42.0).abs() < 0.001, "clock externo não altera a faixa da biblioteca");
        s.video_close();
        assert_eq!(s.music_path(), Some("/music/minha.mp3"), "ao fechar vídeo, a sessão de música volta a ser a ativa");
    }

    /// Vídeo de 60 s com som, tocando há ~1 s; fila de pedidos esvaziada.
    fn playing_60s() -> Shell {
        let mut s = Shell::new(1024, 768);
        s.video.area = Some(Rect::new(0.0, 0.0, 800.0, 450.0));
        s.video_open("/v/filme.mp4");
        s.video_opened("/v/filme.mp4", Ok(VideoInfo { width: 1920, height: 1080, secs: 60.0, has_audio: true, codec: "H.264" }));
        s.take_music_open_request();
        s.music_opened("/v/filme.mp4", Ok(MusicTrack { artist: String::new(), album: String::new(), title: "filme".into(), secs: 60.0, peaks: Vec::new(), path: "/v/filme.mp4".into() }));
        for _ in 0..60 { s.update(1.0 / 60.0); }
        while s.take_video_cmd().is_some() {}
        s
    }
    fn cmds(s: &mut Shell) -> Vec<VideoCmd> { let mut v = Vec::new(); while let Some(c) = s.take_video_cmd() { v.push(c); } v }

    #[test]
    fn c3181_dragging_the_bar_pauses_previews_the_finger_and_jumps_on_release() {
        let mut s = playing_60s();
        assert!(s.music_playing() && s.video.playing);
        s.video_scrub_begin(0.25);
        // som e imagem param enquanto o dedo arrasta; a prévia do ponto do dedo é pedida na hora
        assert!(!s.music_playing() && !s.video.playing && s.video_clock().is_none());
        assert_eq!(cmds(&mut s), [VideoCmd::Preview(15.0)]);
        assert_eq!(s.video_still(), Some(15.0), "o quadro de 15 s fica na tela parado");
        assert!((s.video_bar_pos() - 15.0).abs() < 1e-3);
        // o dedo anda rápido: a barra segue na hora, as prévias no máximo a cada 0,12 s
        for k in 1..=5 { s.video_scrub_move(0.25 + k as f32 * 0.01); }
        assert!(cmds(&mut s).is_empty(), "sem enxurrada de pulos");
        assert!((s.video_bar_pos() - 18.0).abs() < 1e-3, "a barra segue o dedo");
        s.update(0.07); s.update(0.07);
        assert_eq!(cmds(&mut s), [VideoCmd::Preview(18.0)], "o dedo parado: a última posição sai sozinha");
        assert_eq!(s.video_still(), Some(18.0));
        s.update(0.2);
        assert!(cmds(&mut s).is_empty(), "nada novo enquanto o dedo não anda");
        s.video_scrub_move(0.5);
        s.update(0.07); s.update(0.07);
        assert_eq!(cmds(&mut s), [VideoCmd::Preview(30.0)]);
        // soltar: pulo exato e volta a tocar, som junto
        s.video_scrub_end();
        assert_eq!(cmds(&mut s), [VideoCmd::Seek(30.0)]);
        assert!(s.video.playing && s.music_playing() && !s.video_scrubbing());
        assert!((s.music_pos() - 30.0).abs() < 0.01 && (s.video_clock().unwrap() - 30.0).abs() < 0.01);
        assert!(s.video_still().is_none());
    }

    #[test]
    fn c3181_paused_scrub_stays_paused_and_the_image_follows() {
        let mut s = playing_60s();
        s.video_toggle();
        assert!(!s.video.playing && !s.music_playing());
        assert!(s.video_still().is_some(), "pausado: a GUI continua mostrando o quadro parado");
        s.video_scrub_begin(0.1);
        s.video_scrub_move(0.8);
        s.update(0.2);
        s.video_scrub_end();
        assert_eq!(cmds(&mut s).last(), Some(&VideoCmd::Seek(48.0)));
        assert!(!s.video.playing && !s.music_playing(), "estava pausado: continua pausado");
        assert_eq!(s.video_still(), Some(48.0), "a imagem do novo ponto aparece mesmo pausado");
        s.video_toggle();
        assert!(s.video.playing && s.music_playing() && (s.music_pos() - 48.0).abs() < 0.01, "tocar segue dali");
    }

    #[test]
    fn c3181_releasing_at_the_end_finishes_and_play_restarts() {
        let mut s = playing_60s();
        s.video_scrub_begin(0.5);
        s.video_scrub_move(1.0);
        s.video_scrub_end();
        assert!(s.video.ended && !s.video.playing && !s.music_playing());
        s.video_toggle();
        assert!(s.video.playing && s.music_playing() && s.music_pos() < 0.01, "tocar recomeça do início");
    }

    #[test]
    fn c3181_skip_buttons_jump_ten_seconds_and_keep_the_state() {
        let mut s = playing_60s();
        let t0 = s.video_clock().unwrap();
        s.video_skip(SKIP_SECS);
        assert!(matches!(cmds(&mut s).as_slice(), [VideoCmd::Seek(t)] if (t - (t0 + 10.0)).abs() < 0.01));
        assert!(s.video.playing && s.music_playing() && (s.music_pos() - (t0 + 10.0)).abs() < 0.01);
        s.video_skip(-30.0);
        assert_eq!(cmds(&mut s), [VideoCmd::Seek(0.0)], "não passa do começo");
        // pausado continua pausado e a imagem anda junto
        s.video_toggle();
        s.video_skip(SKIP_SECS);
        assert_eq!(cmds(&mut s), [VideoCmd::Seek(10.0)]);
        assert!(!s.video.playing && !s.music_playing() && s.video_still() == Some(10.0));
        // depois de o som do arquivo acabar (imagem seguindo sozinha), voltar religa o som no ponto, se estiver tocando
        let mut a = playing_60s();
        a.video.clock = 50.0;
        if let Some(m) = a.music.external.as_mut() { m.playing = false; }
        a.update(1.0 / 60.0);
        assert!(a.video.audio_done);
        a.video_skip(-10.0);
        assert!(a.music_playing() && a.video.playing && !a.video.audio_done);
    }

    #[test]
    fn a_silent_video_runs_on_its_own_clock_and_ends() {
        let mut s = Shell::new(1024, 768);
        s.video.area = Some(Rect::new(0.0, 0.0, 400.0, 400.0));
        s.video_open("/v.mp4");
        s.video_opened("/v.mp4", Ok(VideoInfo { width: 480, height: 640, secs: 1.0, has_audio: false, codec: "VP9" }));
        assert!(s.take_music_open_request().is_none(), "sem áudio, sem player de música");
        assert_eq!(s.video_view().map(|v| (v.1, v.2)), Some((300, 400)), "retrato");
        for _ in 0..30 { s.update(1.0 / 60.0); }
        assert!((s.video_clock().unwrap() - 0.5).abs() < 0.02);
        for _ in 0..60 { s.update(1.0 / 60.0); }
        assert!(s.video.ended && s.video_clock().is_none());
        // C3.179: com som, se o som acaba antes da imagem, a imagem segue no relogio proprio ate o fim
        let mut a = Shell::new(1024, 768);
        a.video.area = Some(Rect::new(0.0, 0.0, 400.0, 400.0));
        a.video_open("/c.mp4");
        a.video_opened("/c.mp4", Ok(VideoInfo { width: 640, height: 360, secs: 2.0, has_audio: true, codec: "H.264" }));
        a.video.clock = 1.0;
        // o player de musica chegou ao fim da faixa do video (continua dono, mas parado)
        if let Some(m) = a.music.external.as_mut() { m.playing = false; }
        a.update(1.0 / 60.0);
        assert!(a.video.audio_done && a.video.playing && !a.video.ended, "som acabou em 1 s de 2 s: a imagem continua");
        let c0 = a.video_clock().unwrap();
        for _ in 0..30 { a.update(1.0 / 60.0); }
        assert!(a.video_clock().unwrap() > c0 + 0.4, "anda no relogio proprio");
        for _ in 0..120 { a.update(1.0 / 60.0); }
        assert!(a.video.ended && a.video_clock().is_none(), "termina na duracao do video");
        s.video_toggle();
        assert!(s.video.playing && s.video.clock < 0.01, "tocar de novo recomeça");
        assert!(is_video_name("a.MP4") && is_video_name("b.mov") && is_video_name("c.webm") && is_video_name("e.MKV") && !is_video_name("f.ogv") && !is_video_name("._d.mp4"));
        s.video_opened("/outro.mp4", Err("x".into()));
        assert!(s.video.status.is_empty(), "resposta de outro arquivo é ignorada");
    }
}
