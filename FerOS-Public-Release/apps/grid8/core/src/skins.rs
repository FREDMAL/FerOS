//! As 24 skins do GRID8 (8 mesas, 8 tacos, 8 jogos de bolas), com as mesmas cores do `global.gd`.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RailMat { Lacquer, Wood, Metal }

pub struct TableSkin {
    pub name: &'static str, pub desc: &'static str, pub rail_mat: RailMat, pub trim: u32, pub trim_metal: bool, pub glow: Option<u32>,
    pub cloth: u32, pub cloth_dark: u32, pub cloth_light: u32, pub cushion: u32,
    pub rail: u32, pub rail_dark: u32, pub rail_light: u32, pub diamond: u32, pub pocket: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pattern { Plain, Rings, Diamonds, Points, Rainbow }

pub struct CueSkin {
    pub name: &'static str, pub desc: &'static str, pub accent_metal: f32, pub accent_emit: f32, pub butt_metal: f32, pub shaft_wood: f32, pub carbon: bool,
    pub tip: u32, pub ferrule: u32, pub shaft: u32, pub shaft_light: u32, pub butt: u32, pub accent: u32, pub wrap: u32, pub cap: u32, pub pattern: Pattern,
}

pub struct BallSkin {
    pub name: &'static str, pub desc: &'static str, pub rough: f32, pub metal: f32, pub coat: f32, pub emit: f32,
    pub colors: [u32; 7], pub eight: u32, pub cue: u32, pub white: u32, pub numbg: u32, pub num: u32,
}

macro_rules! table {
    ($n:expr, $d:expr, $m:ident, $trim:expr, $tm:expr, $glow:expr, $c:expr, $cd:expr, $cl:expr, $cu:expr, $r:expr, $rd:expr, $rl:expr, $di:expr, $p:expr) => {
        TableSkin { name: $n, desc: $d, rail_mat: RailMat::$m, trim: $trim, trim_metal: $tm, glow: $glow, cloth: $c, cloth_dark: $cd, cloth_light: $cl, cushion: $cu, rail: $r, rail_dark: $rd, rail_light: $rl, diamond: $di, pocket: $p }
    };
}

pub const TABLES: [TableSkin; 8] = [
    table!("CLÁSSICA", "FELTRO VERDE DE SALÃO", Lacquer, 0xc8ccd2, true, None, 0x2c6e45, 0x225636, 0x347d50, 0x245c39, 0x262828, 0x171818, 0x343737, 0x6c716e, 0x070707),
    table!("TORNEIO", "AZUL DE CAMPEONATO", Wood, 0xc8ccd2, true, None, 0x245a86, 0x1b4467, 0x2b689a, 0x1d4a70, 0x2b2420, 0x1a1512, 0x3d332c, 0xd8d0b8, 0x080808),
    table!("CASSINO", "VERMELHO COM DETALHES EM OURO", Wood, 0xe6b84a, true, None, 0x7d2230, 0x5e1824, 0x8f2a39, 0x651a27, 0x3a2416, 0x24150c, 0x523420, 0xe6b84a, 0x0a0505),
    table!("NEON", "ROXO COM BRILHO ROSA", Lacquer, 0xff3df0, false, Some(0xff3df0), 0x34205a, 0x251643, 0x3f2870, 0x2a1a4a, 0x120e1c, 0x07050c, 0xff3df0, 0x39f0ff, 0x050308),
    table!("MADEIRA", "MOGNO ENVERNIZADO", Wood, 0xd8b070, true, None, 0x2f6b3e, 0x245332, 0x377a48, 0x275a35, 0x6b4423, 0x45290f, 0x8a5a30, 0xefe2b0, 0x0b0806),
    table!("GELO", "AZUL GLACIAL E PRATA", Metal, 0xeef6fa, true, None, 0x4f8fa8, 0x3d7389, 0x5ea2bc, 0x437d94, 0xc8d6de, 0x8a9ba6, 0xeef6fa, 0x3d7389, 0x10161a),
    table!("CARVÃO", "PRETO FOSCO E DOURADO", Lacquer, 0xe6b84a, true, None, 0x2b2b30, 0x1f1f23, 0x34343a, 0x232327, 0x111112, 0x050505, 0x2a2a2c, 0xe6b84a, 0x000000),
    table!("DESERTO", "AREIA QUENTE", Wood, 0xc89a5a, true, None, 0xb08a52, 0x94723f, 0xc29a60, 0x9c7a46, 0x4a3020, 0x2e1d12, 0x62402a, 0xf0e0b0, 0x120c08),
];

macro_rules! cue {
    ($n:expr, $d:expr, $am:expr, $ae:expr, $bm:expr, $sw:expr, $cb:expr, $tip:expr, $fe:expr, $sh:expr, $sl:expr, $bu:expr, $ac:expr, $wr:expr, $cap:expr, $pat:ident) => {
        CueSkin { name: $n, desc: $d, accent_metal: $am, accent_emit: $ae, butt_metal: $bm, shaft_wood: $sw, carbon: $cb, tip: $tip, ferrule: $fe, shaft: $sh, shaft_light: $sl, butt: $bu, accent: $ac, wrap: $wr, cap: $cap, pattern: Pattern::$pat }
    };
}

pub const CUES: [CueSkin; 8] = [
    cue!("CLÁSSICO", "MADEIRA CLARA COM ANÉIS", 0.0, 0.0, 0.0, 1.0, false, 0x3a6fb0, 0xf0ede0, 0xdcbc88, 0xecd4a8, 0x5a3519, 0xe8c890, 0x1e1e1e, 0x111111, Rings),
    cue!("ÉBANO", "PRETO COM LOSANGOS DE OURO", 1.0, 0.0, 0.0, 1.0, false, 0x3a6fb0, 0xf0ede0, 0xd8c094, 0xead8b4, 0x151515, 0xe6b84a, 0x2a2a2a, 0xe6b84a, Diamonds),
    cue!("NEON", "CIANO E MAGENTA", 0.0, 1.6, 0.0, 0.4, false, 0x39f0ff, 0xffffff, 0xc8d8f0, 0xe8f0ff, 0x1a1033, 0xff3df0, 0x39f0ff, 0xff3df0, Rings),
    cue!("CARBONO", "FIBRA DE CARBONO", 1.0, 0.0, 0.0, 0.0, true, 0x222222, 0xd0d4da, 0x8a8d92, 0xb0b4ba, 0x2a2b2e, 0xc8ccd2, 0x111214, 0xc8ccd2, Plain),
    cue!("DRAGÃO", "VERMELHO COM PONTAS DE FOGO", 1.0, 0.0, 0.0, 1.0, false, 0x3a6fb0, 0xf0ede0, 0xe2c48e, 0xf0d8a8, 0x8a1a1a, 0xf0b030, 0x2a0a0a, 0xf0b030, Points),
    cue!("OCEANO", "AZUL PROFUNDO", 0.6, 0.0, 0.0, 1.0, false, 0x3a6fb0, 0xf0ede0, 0xe8dcc0, 0xf6eedc, 0x1a4a7a, 0x7fd8ff, 0x0e2a44, 0x7fd8ff, Points),
    cue!("ARCO-ÍRIS", "TODAS AS CORES", 0.0, 0.0, 0.0, 1.0, false, 0x3a6fb0, 0xffffff, 0xf0e6d0, 0xfff8ec, 0x222222, 0xffffff, 0x222222, 0xffffff, Rainbow),
    cue!("DOURADO", "OURO MACIÇO", 1.0, 0.0, 1.0, 0.6, false, 0x3a6fb0, 0xfff6d0, 0xf0d890, 0xfff0c0, 0xc8961e, 0xfff0b0, 0x6a4a10, 0xfff0b0, Diamonds),
];

macro_rules! balls {
    ($n:expr, $d:expr, $r:expr, $m:expr, $c:expr, $e:expr, [$($col:expr),*], $ei:expr, $cue:expr, $wh:expr, $nb:expr, $nu:expr) => {
        BallSkin { name: $n, desc: $d, rough: $r, metal: $m, coat: $c, emit: $e, colors: [$($col),*], eight: $ei, cue: $cue, white: $wh, numbg: $nb, num: $nu }
    };
}

pub const BALLS: [BallSkin; 8] = [
    balls!("CLÁSSICA", "AS CORES TRADICIONAIS", 0.1, 0.0, 1.0, 0.0, [0xe8b52a, 0x2856b0, 0xc83228, 0x5a3896, 0xe2701e, 0x2a7a46, 0x7a2620], 0x141414, 0xf2eee2, 0xf2eee2, 0xf2eee2, 0x141414),
    balls!("NEON", "BRILHAM NO ESCURO", 0.12, 0.0, 1.0, 0.45, [0xfff23a, 0x2ee8ff, 0xff2e63, 0xb43aff, 0xff8a1e, 0x3aff6a, 0xff3ad0], 0x0c0c18, 0xffffff, 0xffffff, 0x101018, 0xffffff),
    balls!("PASTEL", "TONS SUAVES", 0.28, 0.0, 0.6, 0.0, [0xf6df8a, 0x9cc2f0, 0xf2a0a0, 0xc6a8ea, 0xf8c090, 0xa0e0bc, 0xe6a6c8], 0x4a4658, 0xfffaf0, 0xfffaf0, 0xfffaf0, 0x4a4658),
    balls!("RETRÔ", "PALETA DE PORTÁTIL ANTIGO", 0.55, 0.0, 0.2, 0.0, [0xc4d64a, 0x8bac0f, 0x306230, 0x9bbc0f, 0x5a8a1e, 0x0f380f, 0x4a6a1a], 0x0f380f, 0xe0f0b0, 0xe0f0b0, 0xe0f0b0, 0x0f380f),
    balls!("VULCÃO", "LAVA E BRASA", 0.15, 0.0, 1.0, 0.18, [0xffd23a, 0xff9a1e, 0xff5a1e, 0xe0281e, 0xb01e2a, 0xff7a50, 0x8a1410], 0x1a0a08, 0xfff0e0, 0xfff0e0, 0xfff0e0, 0x1a0a08),
    balls!("OCEANO", "AZUIS E TURQUESAS", 0.1, 0.25, 1.0, 0.0, [0x7fe8ff, 0x2ec4e8, 0x1e8ab0, 0x1e5a9a, 0x4a7aff, 0x2ad0a8, 0x1a3a6a], 0x06121e, 0xf0fbff, 0xf0fbff, 0xf0fbff, 0x06121e),
    balls!("LUXO", "OURO E PRATA", 0.18, 0.85, 0.6, 0.0, [0xf0d060, 0xe0b040, 0xc89020, 0xb07818, 0xf6e4a0, 0xd0a848, 0x906010], 0x121212, 0xf8f4e8, 0xc8ccd6, 0xf8f4e8, 0x121212),
    balls!("DOCES", "BALAS E CONFEITOS", 0.2, 0.0, 1.0, 0.0, [0xffe08a, 0xff8ab8, 0xff5a8a, 0xc86aff, 0xffb86a, 0x7ae0d0, 0xff6a6a], 0x5a2a4a, 0xfff4fa, 0xfff4fa, 0xfff4fa, 0x5a2a4a),
];

impl BallSkin {
    /// Cor principal da bola `n` (0 branca, 8 preta).
    pub fn base(&self, n: u8) -> u32 {
        match n { 0 => self.cue, 8 => self.eight, n if n < 8 => self.colors[n as usize - 1], n => self.colors[n as usize - 9] }
    }
}
