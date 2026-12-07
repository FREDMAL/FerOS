//! **Visor de diagnóstico da música** (`/downloads/mp3-diagnostico.txt`): por que um MP3 não toca e um WAV toca.
//! Tudo aqui é lógica pura (testada no host): contadores do decodificador, a explicação do que há no começo do arquivo,
//! o registro cronológico de uma faixa e o **veredito** (a causa mais provável, escolhida por regras).
use crate::Source;
use alloc::{format, string::String, vec::Vec};
use nanomp3::DecodeError;

/// Contadores do decodificador MP3 (um por `Stream`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecStats {
    /// chamadas a `Stream::read`
    pub calls: u32,
    /// quadros que produziram áudio
    pub frames_ok: u32,
    /// quadros "ok" mas sem amostras (os 1-2 primeiros depois de abrir/buscar são assim)
    pub silent: u32,
    pub no_frame: u32,
    /// quadros que usam o reservatório de bits de quadros anteriores (normal só no começo)
    pub reservoir: u32,
    pub corrupt: u32,
    pub other_err: u32,
    /// amostras (por canal) entregues
    pub samples: u64,
    /// bytes consumidos pelo decodificador
    pub bytes: u64,
    /// vezes que a leitura desistiu depois de 2000 tentativas seguidas sem áudio
    pub gave_up: u32,
    /// o decodificador chegou ao fim do arquivo normalmente
    pub end_seen: bool,
    /// primeiro erro "de verdade" (não reservatório): posição no arquivo e tipo
    pub first_err: Option<(u64, &'static str)>,
}

impl DecStats {
    pub fn note(&mut self, r: &Result<nanomp3::FrameInfo, DecodeError>, at: u64) {
        let kind = match r {
            Ok(_) => { self.silent += 1; return; }
            Err(DecodeError::NoFrame) => { self.no_frame += 1; "sem quadro" }
            Err(DecodeError::ReservoirUnavailable(_)) => { self.reservoir += 1; return; }
            Err(DecodeError::Corrupt(_)) => { self.corrupt += 1; "quadro corrompido" }
            Err(_) => { self.other_err += 1; "outro erro" }
        };
        if self.first_err.is_none() { self.first_err = Some((at, kind)); }
    }
    pub fn errors(&self) -> u32 { self.no_frame + self.corrupt + self.other_err }
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{:02x}", x)).collect::<Vec<_>>().join(" ") }

/// Explica, passo a passo, o que há no começo do arquivo e se o MP3 seria reconhecido (mesma lógica de `open`).
pub fn explain(s: &mut dyn Source) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let len = s.len();
    v.push(format!("tamanho do arquivo: {} bytes", len));
    let mut head = [0u8; 16];
    let n = { let mut g = 0; while g < head.len() { match s.read_at(g as u64, &mut head[g..]) { Ok(0) | Err(_) => break, Ok(k) => g += k } } g };
    v.push(format!("primeiros {} bytes: {}", n, hex(&head[..n])));
    // ID3v2
    let mut from = 0u64;
    if n >= 10 && &head[0..3] == b"ID3" {
        let ok = head[5] & 0x0F == 0 && head[6..10].iter().all(|&b| b & 0x80 == 0);
        let size = head[6..10].iter().fold(0usize, |a, &x| (a << 7) | (x & 0x7F) as usize);
        if ok {
            from = 10 + size as u64 + if head[5] & 0x10 != 0 { 10 } else { 0 };
            v.push(format!("ID3v2.{}: marcas {:#04x}, {} bytes de tags; o áudio deveria começar em {}", head[3], head[5], size, from));
            if from > len { v.push(format!("PROBLEMA: o ID3 diz {} bytes mas o arquivo só tem {}", from, len)); }
        } else {
            v.push(format!("ID3 com cabeçalho inválido (marcas {:#04x}, tamanho {}): tratado como se não houvesse ID3", head[5], size));
        }
    } else {
        v.push("sem ID3v2 no começo".into());
    }
    // procura o 1º quadro (janelas de 32 KiB, até 4 MiB depois do ID3)
    let mut buf = alloc::vec![0u8; 32 * 1024];
    let mut got = 0;
    while got < buf.len() { match s.read_at(from + got as u64, &mut buf[got..]) { Ok(0) | Err(_) => break, Ok(k) => got += k } }
    buf.truncate(got);
    let (mut n1, mut n2, mut n3) = (0u32, 0u32, 0u32);
    for f in nanomp3::frames(&buf).take(400) { match f.layer { 1 => n1 += 1, 2 => n2 += 1, 3 => n3 += 1, _ => {} } }
    v.push(format!("quadros nos primeiros 32 KiB depois de {} (até 400): camada III {}, camada II {}, camada I {}", from, n3, n2, n1));
    match crate::find_first(s, from) {
        None => {
            let sync = buf.windows(2).filter(|w| w[0] == 0xFF && w[1] & 0xE0 == 0xE0).count();
            let at = from.min(len);
            let mut h = [0u8; 16];
            let k = { let mut g = 0; while g < h.len() { match s.read_at(at + g as u64, &mut h[g..]) { Ok(0) | Err(_) => break, Ok(x) => g += x } } g };
            v.push(format!("NENHUM quadro MPEG reconhecido em 4 MiB ({} candidatos FF Ex nos primeiros 32 KiB). Bytes em {}: {}", sync, at, hex(&h[..k])));
        }
        Some(f) => {
            v.push(format!("1º quadro em {} ({} bytes depois do fim do ID3), camada {}, {} Hz, {} canal(is), {} kbps, {} bytes{}", f.off, f.off - from, f.layer, f.rate, f.ch, f.kbps, f.size, if f.vbr.is_some() { ", com cabeçalho Xing/Info" } else { "" }));
            if f.off - from > 4096 { v.push(format!("ATENÇÃO: {} bytes de preenchimento/lixo entre as tags e o primeiro quadro", f.off - from)); }
            if f.layer != 3 { v.push(format!("ATENÇÃO: camada {} (MP{}): este decodificador só faz a camada III", f.layer, f.layer)); }
            if f.rate == 0 { v.push("PROBLEMA: taxa de amostragem 0".into()); }
            if f.kbps == 0 { v.push("taxa de bits 0 (formato livre): a duração será desconhecida".into()); }
        }
    }
    let mut m = crate::Meta::default();
    match crate::open_with_meta(s, &mut m) {
        Some(_) => v.push(format!("abriu: {} Hz, {} canal(is), {:.1} s", m.sample_rate, m.channels, m.secs)),
        None => v.push("`open` devolveu None: o arquivo NÃO é aceito como MP3".into()),
    }
    v
}

/// Uma tentativa de tocar uma faixa (MP3 ou WAV): o que aconteceu, em ordem, e os números para o veredito.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub kind: &'static str,
    pub path: String,
    pub size: u64,
    pub log: Vec<String>,
    pub explain: Vec<String>,
    pub recognized: Option<bool>,
    pub rate: u32,
    pub channels: u8,
    pub secs: f32,
    pub sound_ready: bool,
    pub load_ms: u64,
    pub decoded: u64,
    pub decode_ms: u64,
    pub stats: Option<DecStats>,
    pub eof_at: Option<f32>,
    pub fail: Option<String>,
    /// (segundos desde que começou a tocar, segundos já decodificados à frente, posição que o som já tocou)
    pub marks: Vec<(f32, f32, f32)>,
    pub t_play_ms: Option<u64>,
    /// segundos efetivamente tocando (o relógio só anda com a música em reprodução)
    pub played_s: f32,
    /// o que o driver USB diz da unidade (tamanho de leitura, tempos esgotados) no momento de uma falha
    pub usb: Vec<String>,
}

impl Run {
    pub fn new(kind: &'static str, path: &str) -> Run { Run { kind, path: path.into(), ..Default::default() } }
    pub fn log(&mut self, now_ms: u64, msg: impl Into<String>) {
        if self.log.len() < 60 { self.log.push(format!("{:>7.1} s  {}", now_ms as f32 / 1000.0, msg.into())); }
    }
    /// segundos de áudio já decodificados
    pub fn audio_secs(&self) -> f32 { if self.rate > 0 { self.decoded as f32 / self.rate as f32 } else { 0.0 } }
    /// quantas vezes mais rápido que o tempo real o decodificador trabalha (None = ainda pouca medida)
    pub fn speed(&self) -> Option<f32> { if self.decode_ms >= 150 { Some(self.audio_secs() / (self.decode_ms as f32 / 1000.0)) } else { None } }

    /// A causa mais provável, pela ordem em que as coisas têm que dar certo.
    pub fn verdict(&self) -> String {
        if let Some(why) = &self.fail {
            if self.recognized == Some(false) && self.kind == "MP3" {
                let why2 = self.explain.iter().find(|l| l.starts_with("NENHUM") || l.starts_with("ATENÇÃO") || l.starts_with("PROBLEMA")).map(|l| format!(" Detalhe: {l}")).unwrap_or_default();
                return format!("O ARQUIVO NÃO FOI RECONHECIDO COMO MP3 ({why}).{why2}");
            }
            return format!("FALHOU: {why}");
        }
        if !self.sound_ready && self.t_play_ms.is_none() { return "ESPERANDO O DRIVER DE SOM: a faixa nem começou (o WAV também não tocaria agora).".into(); }
        if let Some(st) = &self.stats {
            if self.explain.iter().any(|l| l.starts_with("ATENÇÃO: camada")) && st.samples == 0 { return "O ARQUIVO É MPEG CAMADA I/II (não é MP3 camada III): este decodificador só faz a camada III.".into(); }
            if st.samples == 0 && (st.errors() > 0 || st.gave_up > 0) {
                let (at, k) = st.first_err.unwrap_or((0, "?"));
                return format!("O DECODIFICADOR NÃO CONSEGUIU DECODIFICAR NENHUM QUADRO: {} sem-quadro, {} corrompidos, {} outros; 1º erro ({k}) em {at}. A música \"acaba\" na hora.", st.no_frame, st.corrupt, st.other_err);
            }
            if st.samples == 0 && st.calls > 0 && self.eof_at.is_some() { return "O decodificador chegou ao fim do arquivo sem produzir som (arquivo sem quadros de áudio depois das tags?).".into(); }
            if let (Some(eof), true) = (self.eof_at, self.secs > 3.0) {
                if eof < self.secs * 0.5 { return format!("A DECODIFICAÇÃO PAROU CEDO: terminou em {:.1} s de {:.1} s ({} erros, 1º em {:?}).", eof, self.secs, st.errors(), st.first_err); }
            }
        }
        if let Some(sp) = self.speed() {
            if sp < 1.2 { return format!("DECODIFICADOR LENTO DEMAIS: {:.2}× o tempo real (precisa de mais que 1×); o som falha por falta de dados.", sp); }
        }
        if let (Some(a), Some(b)) = (self.marks.first(), self.marks.last()) {
            if self.marks.len() >= 2 && b.0 - a.0 >= 1.5 && b.2 - a.2 < 0.5 && b.1 > 0.5 { return "O DRIVER DE SOM NÃO CONSOME O ÁUDIO: há dados decodificados à frente mas a posição do som não anda.".into(); }
        }
        if self.t_play_ms.is_some() {
            if self.marks.is_empty() { return "Começou a tocar; ainda sem medidas (espere 1-3 s tocando e abra de novo).".into(); }
            return format!("SEM FALHA DETECTADA: decodificou {:.1} s de áudio{}.", self.audio_secs(), self.speed().map(|s| format!(" a {:.1}× o tempo real", s)).unwrap_or_default());
        }
        "Ainda carregando/abrindo a faixa.".into()
    }

    pub fn render(&self) -> String {
        let mut o = String::new();
        o.push_str(&format!("== {} == {}\n", self.kind, self.path));
        o.push_str(&format!("VEREDITO: {}\n", self.verdict()));
        o.push_str(&format!("tamanho {} bytes | {} Hz {} canal(is) | duração {:.1} s | som pronto: {}\n", self.size, self.rate, self.channels, self.secs, if self.sound_ready { "sim" } else { "não" }));
        o.push_str(&format!("tocou {:.1} s (relógio do app)\n", self.played_s));
        if self.load_ms > 0 { o.push_str(&format!("carregado para a RAM em {} ms ({} KB/s)\n", self.load_ms, if self.load_ms > 0 { self.size / self.load_ms.max(1) } else { 0 })); }
        o.push_str(&format!("decodificado {:.1} s de áudio em {} ms{}\n", self.audio_secs(), self.decode_ms, self.speed().map(|s| format!(" ({:.1}× tempo real)", s)).unwrap_or_default()));
        if let Some(st) = &self.stats {
            o.push_str(&format!("decodificador: {} leituras, {} quadros ok, {} mudos, {} reservatório, {} sem-quadro, {} corrompidos, {} outros, desistiu {}×, bytes {}\n",
                st.calls, st.frames_ok, st.silent, st.reservoir, st.no_frame, st.corrupt, st.other_err, st.gave_up, st.bytes));
            if let Some((at, k)) = st.first_err { o.push_str(&format!("primeiro erro: {k} em {at}\n")); }
        }
        for (t, buf, pos) in &self.marks { o.push_str(&format!("aos {:.0} s tocando: {:.1} s decodificados à frente, som na posição {:.1} s\n", t, buf, pos)); }
        if let Some(e) = self.eof_at { o.push_str(&format!("fim do arquivo alcançado aos {:.1} s decodificados\n", e)); }
        if !self.explain.is_empty() { o.push_str("-- o arquivo --\n"); for l in &self.explain { o.push_str("  "); o.push_str(l); o.push('\n'); } }
        if !self.usb.is_empty() { o.push_str("-- pendrive (driver USB) --\n"); for l in &self.usb { o.push_str("  "); o.push_str(l); o.push('\n'); } }
        o.push_str("-- passos --\n");
        for l in &self.log { o.push_str("  "); o.push_str(l); o.push('\n'); }
        o
    }
}

/// O texto inteiro do arquivo: um bloco para o último MP3 e outro para o último WAV (para comparar), mais o estado do som.
pub fn report(mp3: Option<&Run>, wav: Option<&Run>, extra: &[String]) -> String {
    let mut o = String::from("VISOR DA MÚSICA — por que o MP3 não toca e o WAV toca\n");
    o.push_str("(toque uma música MP3 e depois um WAV; este arquivo se atualiza durante a reprodução)\n\n");
    for l in extra { o.push_str(l); o.push('\n'); }
    if !extra.is_empty() { o.push('\n'); }
    match mp3 { Some(r) => o.push_str(&r.render()), None => o.push_str("== MP3 == nenhuma faixa MP3 foi tocada ainda\n") }
    o.push('\n');
    match wav { Some(r) => o.push_str(&r.render()), None => o.push_str("== WAV == nenhuma faixa WAV foi tocada ainda\n") }
    o
}
