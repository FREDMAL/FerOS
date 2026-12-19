//! Configurações e recordes (o `user://grid8.cfg` do Godot), num texto simples `chave=valor`.
use alloc::format;
use alloc::string::String;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub table_skin: usize,
    pub cue_skin: usize,
    pub ball_skin: usize,
    pub sfx_volume: f32,
    pub music_on: bool,
    pub guide_mode: usize,
    pub crt: bool,
    pub quality: usize,
    pub fullscreen: bool,
    pub wins: [u32; 3],
    pub difficulty: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { table_skin: 0, cue_skin: 0, ball_skin: 0, sfx_volume: 0.8, music_on: true, guide_mode: 0, crt: false, quality: 1, fullscreen: true, wins: [0; 3], difficulty: 1 }
    }
}

pub const GUIDE_NAMES: [&str; 3] = ["COMPLETA", "CURTA", "DESLIGADA"];
pub const QUALITY_NAMES: [&str; 2] = ["LEVE", "ALTA"];
pub const DIFF_NAMES: [&str; 3] = ["FÁCIL", "MÉDIO", "DIFÍCIL"];

impl Settings {
    pub fn to_text(&self) -> String {
        format!("versao=1\nmesa={}\ntaco={}\nbolas={}\nefeitos={:.2}\nmusica={}\nguia={}\ncrt={}\nqualidade={}\ntela_cheia={}\nvitorias={},{},{}\ndificuldade={}\n",
            self.table_skin, self.cue_skin, self.ball_skin, self.sfx_volume, self.music_on as u8, self.guide_mode, self.crt as u8, self.quality, self.fullscreen as u8,
            self.wins[0], self.wins[1], self.wins[2], self.difficulty)
    }
    pub fn from_text(t: &str) -> Settings {
        let mut s = Settings::default();
        for line in t.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let n = |max: usize| v.parse::<usize>().ok().map(|x| x.min(max));
            match k {
                "mesa" => if let Some(x) = n(7) { s.table_skin = x },
                "taco" => if let Some(x) = n(7) { s.cue_skin = x },
                "bolas" => if let Some(x) = n(7) { s.ball_skin = x },
                "efeitos" => if let Ok(x) = v.parse::<f32>() { if x.is_finite() { s.sfx_volume = x.clamp(0.0, 1.0) } },
                "musica" => s.music_on = v != "0",
                "guia" => if let Some(x) = n(2) { s.guide_mode = x },
                "crt" => s.crt = v == "1",
                "qualidade" => if let Some(x) = n(1) { s.quality = x },
                "tela_cheia" => s.fullscreen = v != "0",
                "dificuldade" => if let Some(x) = n(2) { s.difficulty = x },
                "vitorias" => {
                    for (i, p) in v.split(',').take(3).enumerate() { if let Ok(x) = p.trim().parse::<u32>() { s.wins[i] = x; } }
                }
                _ => {}
            }
        }
        s
    }
}
