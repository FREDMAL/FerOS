//! Capacidades e escolha do motor: **GPU primeiro**, CPU de reserva.
//!
//! | Codec        | Antes (C3.125)   | HD 615 (Kaby Lake, Gen9.5)          | FerMedia C3.126                          |
//! |--------------|------------------|-------------------------------------|------------------------------------------|
//! | H.264        | CPU              | VDBox/MFX (Baseline/Main/High 8-bit)| GPU, com volta automática para a CPU     |
//! | VP8          | CPU              | VDBox/MFX                           | CPU (programa MFX do VP8: próxima etapa) |
//! | VP9 perfil 0 | CPU              | VDBox/HCP                           | **GPU** desde a C3.127                   |
//! | VP9 perfil 2 | CPU              | VDBox/HCP (10 bits, P010)           | CPU (superfícies P010: próxima etapa)    |
//! | HEVC         | não implementado | VDBox/HCP (Main e Main10)           | reconhecido e roteado; precisa da GPU    |
//! | AV1          | CPU              | sem decodificação dedicada          | CPU (software, SIMD onde há)             |
//!
//! A tabela do hardware (`HwCaps`) diz o que o silício faz; `Backend` diz o que o FerMedia já sabe programar nele.
//! [`route`] cruza os dois com o estado do motor e o perfil do arquivo e explica a escolha (vai para a serial e para a
//! tela de informações do vídeo).

/// Codec do arquivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec { H264, Vp8, Vp9, Hevc, Av1 }

impl Codec {
    pub fn name(self) -> &'static str {
        match self { Codec::H264 => "H.264", Codec::Vp8 => "VP8", Codec::Vp9 => "VP9", Codec::Hevc => "HEVC", Codec::Av1 => "AV1" }
    }
    pub fn from_name(s: &str) -> Option<Codec> {
        Some(match s { "H.264" => Codec::H264, "VP8" => Codec::Vp8, "VP9" => Codec::Vp9, "HEVC" | "H.265" => Codec::Hevc, "AV1" => Codec::Av1, _ => return None })
    }
    /// Existe decodificador por software no Fer?
    /// C27.6: agora todos (o HEVC ganhou a reserva em software, `third_party/filmcraft-hevc`).
    pub fn has_software(self) -> bool { matches!(self, Codec::H264 | Codec::Vp8 | Codec::Vp9 | Codec::Hevc | Codec::Av1) }
}

/// O que se sabe do fluxo antes de decodificar (do contêiner e dos parâmetros: SPS, cabeçalho VP9, etc.).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    pub codec: Codec,
    /// H.264: `profile_idc` (66/77/100/...); VP9: perfil 0..3; HEVC: `general_profile_idc` (1 = Main, 2 = Main10); VP8/AV1: 0.
    pub profile: u8,
    pub bit_depth: u8,
    /// 4:2:0 (o único que o MFX/HCP do Gen9 decodifica, além do monocromático).
    pub chroma_420: bool,
    pub width: u32,
    pub height: u32,
    /// H.264 com campos (PAFF/MBAFF). O caminho de hardware do FerMedia começa só com quadros progressivos.
    pub interlaced: bool,
}

impl StreamInfo {
    pub fn simple(codec: Codec, width: u32, height: u32) -> StreamInfo {
        StreamInfo { codec, profile: 0, bit_depth: 8, chroma_420: true, width, height, interlaced: false }
    }
}

/// O que o silício decodifica.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwCaps {
    pub device: u16,
    pub name: &'static str,
    pub h264: bool,
    pub vp8: bool,
    pub vp9_8bit: bool,
    pub vp9_10bit: bool,
    pub hevc_main: bool,
    pub hevc_main10: bool,
    pub max_width: u32,
    pub max_height: u32,
}

/// Kaby Lake GT2 (a HD 615 do Surface Go é a 0x591E) e parentes Gen9.5 com o mesmo VDBox.
const KBL: [(u16, &str); 9] = [
    (0x591E, "HD Graphics 615"), (0x5916, "HD Graphics 620"), (0x5917, "UHD Graphics 620"), (0x5912, "HD Graphics 630"),
    (0x591B, "HD Graphics 630"), (0x5921, "HD Graphics 620"), (0x591D, "HD Graphics P630"), (0x5926, "Iris Plus 640"), (0x5927, "Iris Plus 650"),
];

/// Capacidades do VDBox para o id PCI da GPU Intel. `None` = GPU que o FerMedia não conhece (fica tudo na CPU).
pub fn hw_caps(device: u16) -> Option<HwCaps> {
    if let Some(&(d, name)) = KBL.iter().find(|k| k.0 == device) {
        return Some(HwCaps { device: d, name, h264: true, vp8: true, vp9_8bit: true, vp9_10bit: true, hevc_main: true, hevc_main10: true, max_width: 4096, max_height: 4096 });
    }
    // Skylake GT2 (Gen9): H.264, VP8 e HEVC Main de verdade; VP9 e HEVC 10-bit eram "híbridos" (shaders): CPU aqui.
    if (0x1900..0x1940).contains(&device) {
        return Some(HwCaps { device, name: "Skylake (Gen9)", h264: true, vp8: true, vp9_8bit: false, vp9_10bit: false, hevc_main: true, hevc_main10: false, max_width: 4096, max_height: 4096 });
    }
    None
}

/// O que o FerMedia já programa no VDBox (cresce etapa a etapa; o resto continua na CPU).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backend { pub h264: bool, pub vp8: bool, pub vp9: bool, pub vp9_10bit: bool, pub hevc: bool }

/// C3.126: o programa MFX do H.264.
pub const BACKEND_C3126: Backend = Backend { h264: true, vp8: false, vp9: false, vp9_10bit: false, hevc: false };
/// C3.127: + o programa HCP do VP9 perfil 0. VP9 10 bits (P010), HEVC (HCP) e VP8 (MFX) vêm depois.
pub const BACKEND_C3127: Backend = Backend { h264: true, vp8: false, vp9: true, vp9_10bit: false, hevc: false };

/// C27.6: + o programa HCP do HEVC (Main e Main 10) e o VP9 de 10 bits (perfil 2), com superfícies P010.
pub const BACKEND_C276: Backend = Backend { hevc: true, vp9_10bit: true, ..BACKEND_C3127 };

/// Estado do motor de hardware no `media-svc`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwState {
    /// Não há GPU Intel conhecida (QEMU, outra placa).
    Absent,
    /// Ainda não ligado (sobe na primeira vez que um vídeo precisa).
    Cold,
    /// Anel do VCS respondeu ao autoteste.
    Ready,
    /// Desligado para esta sessão (autoteste, travamento ou imagem diferente da do software). O texto diz por quê.
    Failed(&'static str),
    /// Desligado pelo usuário (`/downloads/fermedia.txt` com `gpu=0`).
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine { Gpu, Cpu }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    /// `None` = não dá para tocar (nenhum motor faz).
    pub engine: Option<Engine>,
    pub why: &'static str,
}

fn silicon_ok(i: &StreamInfo, c: &HwCaps) -> Result<(), &'static str> {
    if i.width > c.max_width || i.height > c.max_height { return Err("maior que o VDBox da GPU decodifica"); }
    if !i.chroma_420 { return Err("croma 4:2:2/4:4:4: o VDBox do Gen9 só faz 4:2:0"); }
    match i.codec {
        Codec::H264 => {
            if !c.h264 { return Err("esta GPU não decodifica H.264"); }
            if i.bit_depth != 8 { return Err("H.264 de 10 bits: o MFX só faz 8 bits"); }
            // Baseline/Constrained (66), Main (77), Extended (88, sem partições de dados), High (100). High 10/4:2:2/4:4:4 não.
            if !matches!(i.profile, 66 | 77 | 88 | 100 | 0) { return Err("perfil H.264 que o MFX não decodifica (High 10/4:2:2/4:4:4)"); }
            if i.interlaced { return Err("H.264 entrelaçado: o caminho de GPU do FerMedia começa pelos quadros progressivos"); }
            Ok(())
        }
        Codec::Vp8 => if c.vp8 { Ok(()) } else { Err("esta GPU não decodifica VP8") },
        Codec::Vp9 => match (i.profile, i.bit_depth) {
            (0, 8) if c.vp9_8bit => Ok(()),
            (2, 10) if c.vp9_10bit => Ok(()),
            (1 | 3, _) => Err("VP9 perfil 1/3 (4:2:2/4:4:4): sem hardware"),
            _ => Err("perfil VP9 sem decodificação na GPU"),
        },
        Codec::Hevc => match (i.profile, i.bit_depth) {
            (1, 8) if c.hevc_main => Ok(()),
            (2, 8 | 10) if c.hevc_main10 => Ok(()),
            _ => Err("perfil HEVC sem decodificação na GPU (só Main e Main10)"),
        },
        Codec::Av1 => Err("a HD 615 não tem decodificação dedicada de AV1"),
    }
}

/// Escolhe o motor: GPU se o silício faz, o FerMedia sabe programar e o motor está de pé; senão CPU, se existe.
pub fn route(i: &StreamInfo, hw: Option<&HwCaps>, state: HwState, backend: Backend) -> Route {
    let cpu = |why: &'static str| -> Route {
        if i.codec.has_software() { Route { engine: Some(Engine::Cpu), why } } else { Route { engine: None, why } }
    };
    let Some(c) = hw else { return cpu("sem GPU Intel conhecida: decodificação por software") };
    if let Err(why) = silicon_ok(i, c) { return cpu(why); }
    let programmed = match i.codec { Codec::H264 => backend.h264, Codec::Vp8 => backend.vp8, Codec::Vp9 => backend.vp9 && (i.bit_depth == 8 || backend.vp9_10bit), Codec::Hevc => backend.hevc, Codec::Av1 => false };
    if !programmed {
        return cpu(match i.codec {
            Codec::Vp8 => "VP8: a GPU suporta; o programa MFX do VP8 ainda não está no FerMedia (software por enquanto)",
            Codec::Vp9 if backend.vp9 => "VP9 10 bits: a GPU suporta; o FerMedia ainda não tem superfícies P010 (software por enquanto)",
            Codec::Vp9 => "VP9: a GPU suporta este perfil; o programa HCP do VP9 ainda não está no FerMedia (software por enquanto)",
            Codec::Hevc => "HEVC: a GPU suporta; o programa HCP do HEVC não está ligado (software)",
            _ => "software",
        });
    }
    match state {
        HwState::Ready | HwState::Cold => Route { engine: Some(Engine::Gpu), why: "decodificação pela GPU (VDBox)" },
        HwState::Failed(why) => cpu(why),
        HwState::Disabled => cpu("GPU desligada em /downloads/fermedia.txt (gpu=0)"),
        HwState::Absent => cpu("sem GPU Intel: decodificação por software"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h264(profile: u8) -> StreamInfo { StreamInfo { profile, ..StreamInfo::simple(Codec::H264, 1920, 1080) } }

    #[test]
    fn the_surface_go_gpu_is_known_and_h264_goes_to_it_first() {
        let c = hw_caps(0x591E).expect("HD 615");
        assert_eq!(c.name, "HD Graphics 615");
        let r = route(&h264(100), Some(&c), HwState::Ready, BACKEND_C3126);
        assert_eq!(r.engine, Some(Engine::Gpu));
        assert_eq!(route(&h264(77), Some(&c), HwState::Cold, BACKEND_C3126).engine, Some(Engine::Gpu), "sobe sob demanda");
        // falhou no autoteste: volta para o software com o motivo
        let f = route(&h264(100), Some(&c), HwState::Failed("anel do VCS parado"), BACKEND_C3126);
        assert_eq!((f.engine, f.why), (Some(Engine::Cpu), "anel do VCS parado"));
        // High 10 e entrelaçado ficam na CPU
        assert_eq!(route(&h264(110), Some(&c), HwState::Ready, BACKEND_C3126).engine, Some(Engine::Cpu));
        let mut il = h264(100); il.interlaced = true;
        assert_eq!(route(&il, Some(&c), HwState::Ready, BACKEND_C3126).engine, Some(Engine::Cpu));
        assert!(hw_caps(0x1234).is_none());
    }

    #[test]
    fn vp9_vp8_hevc_and_av1_follow_the_table() {
        let c = hw_caps(0x591E).unwrap();
        let all = Backend { h264: true, vp8: true, vp9: true, vp9_10bit: true, hevc: true };
        let vp9 = |p, d| StreamInfo { profile: p, bit_depth: d, ..StreamInfo::simple(Codec::Vp9, 1280, 720) };
        assert_eq!(route(&vp9(0, 8), Some(&c), HwState::Ready, all).engine, Some(Engine::Gpu), "VP9 perfil 0");
        assert_eq!(route(&vp9(2, 10), Some(&c), HwState::Ready, all).engine, Some(Engine::Gpu), "VP9 perfil 2 (KBL)");
        assert_eq!(route(&vp9(1, 8), Some(&c), HwState::Ready, all).engine, Some(Engine::Cpu), "perfil 1: 4:4:4");
        // C3.126: VP9 na CPU, explicando por quê; C3.127: perfil 0 na GPU, perfil 2 ainda na CPU
        let r = route(&vp9(0, 8), Some(&c), HwState::Ready, BACKEND_C3126);
        assert_eq!(r.engine, Some(Engine::Cpu));
        assert!(r.why.contains("HCP"));
        assert_eq!(route(&vp9(0, 8), Some(&c), HwState::Ready, BACKEND_C3127).engine, Some(Engine::Gpu));
        let p2 = route(&vp9(2, 10), Some(&c), HwState::Ready, BACKEND_C3127);
        assert_eq!(p2.engine, Some(Engine::Cpu));
        assert!(p2.why.contains("P010"));
        // HEVC: com hardware programado, GPU; senão (C27.6) o software
        let hevc = StreamInfo { profile: 1, ..StreamInfo::simple(Codec::Hevc, 1920, 1080) };
        assert_eq!(route(&hevc, Some(&c), HwState::Ready, all).engine, Some(Engine::Gpu));
        assert_eq!(route(&hevc, Some(&c), HwState::Ready, BACKEND_C3126).engine, Some(Engine::Cpu));
        assert_eq!(route(&hevc, None, HwState::Absent, all).engine, Some(Engine::Cpu), "sem GPU, por software");
        assert_eq!(route(&hevc, Some(&c), HwState::Ready, BACKEND_C276).engine, Some(Engine::Gpu));
        assert_eq!(route(&StreamInfo { profile: 2, bit_depth: 10, ..hevc }, Some(&c), HwState::Cold, BACKEND_C276).engine, Some(Engine::Gpu), "Main 10");
        assert_eq!(route(&StreamInfo { profile: 4, ..hevc }, Some(&c), HwState::Ready, BACKEND_C276).engine, Some(Engine::Cpu), "extensões: software, que recusa com o motivo");
        assert_eq!(route(&vp9(0, 8), Some(&c), HwState::Ready, BACKEND_C276).engine, Some(Engine::Gpu));
        assert_eq!(route(&vp9(2, 10), Some(&c), HwState::Ready, BACKEND_C276).engine, Some(Engine::Gpu));
        assert_eq!(route(&vp9(2, 12), Some(&c), HwState::Ready, BACKEND_C276).engine, Some(Engine::Cpu));
        // AV1: sempre CPU
        let av1 = StreamInfo::simple(Codec::Av1, 1920, 1080);
        assert_eq!(route(&av1, Some(&c), HwState::Ready, all).engine, Some(Engine::Cpu));
        // Skylake: VP9 é híbrido -> CPU
        let skl = hw_caps(0x1916).unwrap();
        assert_eq!(route(&vp9(0, 8), Some(&skl), HwState::Ready, all).engine, Some(Engine::Cpu));
    }
}
