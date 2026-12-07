//! Ícones minimalistas do Explorador de arquivos: traço fino de pontas arredondadas numa grade de 24×24, um tom por
//! categoria e um preenchimento muito suave. **Uma única definição** serve ao desenho na tela (`draw`) e à exportação
//! em SVG (`svg`); os `.svg` de `assets/icons/files/` são gerados daqui e um teste garante que continuam iguais.
use crate::gfx::*;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Peças de um ícone (grade 24×24; só traço, exceto `Fill`/`Tint`/`Dot`).
#[derive(Clone, Copy, Debug)]
pub enum Op {
    Line(f32, f32, f32, f32),
    /// Linha poligonal aberta.
    Poly(&'static [(f32, f32)]),
    /// Retângulo arredondado (traço): x, y, w, h, raio.
    Rect(f32, f32, f32, f32, f32),
    Circle(f32, f32, f32),
    Dot(f32, f32),
    /// Polígono fechado, preenchido de leve (sem traço).
    Fill(&'static [(f32, f32)]),
    /// Retângulo arredondado preenchido de leve.
    Tint(f32, f32, f32, f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon { Folder, File, Text, Image, Audio, Video, Archive, Code, Home, Drive, Download, Settings, Search, Plus, More, Grid }

pub const ALL: [Icon; 16] = [Icon::Folder, Icon::File, Icon::Text, Icon::Image, Icon::Audio, Icon::Video, Icon::Archive, Icon::Code, Icon::Home, Icon::Drive, Icon::Download, Icon::Settings, Icon::Search, Icon::Plus, Icon::More, Icon::Grid];

impl Icon {
    pub fn name(self) -> &'static str {
        match self {
            Icon::Folder => "pasta", Icon::File => "arquivo", Icon::Text => "texto", Icon::Image => "imagem", Icon::Audio => "audio",
            Icon::Video => "video", Icon::Archive => "compactado", Icon::Code => "codigo", Icon::Home => "inicio", Icon::Drive => "disco",
            Icon::Download => "downloads", Icon::Settings => "configuracoes", Icon::Search => "buscar", Icon::Plus => "novo", Icon::More => "mais", Icon::Grid => "grade",
        }
    }
    /// Cor do tema do ícone (0xRRGGBB).
    pub fn color(self) -> u32 {
        match self {
            Icon::Folder => 0xf2b84b, Icon::File => 0xaab0bd, Icon::Text => 0x8fa8d8, Icon::Image => 0x5fc08a, Icon::Audio => 0xe879a6,
            Icon::Video => 0xa78bfa, Icon::Archive => 0xf08a4b, Icon::Code => 0x5aa9f0,
            _ => 0xc4c4ce,
        }
    }
    /// Categoria pelo nome do arquivo (extensão).
    pub fn for_file(name: &str) -> Icon {
        let ext = match name.rsplit_once('.') { Some((stem, e)) if !stem.is_empty() => e.to_ascii_lowercase(), _ => return Icon::File };
        match ext.as_str() {
            "txt" | "md" | "log" | "csv" | "rtf" | "ini" | "cfg" => Icon::Text,
            "rs" | "c" | "h" | "cpp" | "js" | "ts" | "py" | "html" | "htm" | "css" | "json" | "toml" | "yaml" | "yml" | "sh" | "s" | "xml" => Icon::Code,
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "svg" | "webp" | "ico" => Icon::Image,
            "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" => Icon::Audio,
            "mp4" | "mkv" | "webm" | "avi" | "mov" => Icon::Video,
            "zip" | "tar" | "gz" | "xz" | "bz2" | "7z" | "rar" | "iso" | "nximg" => Icon::Archive,
            _ => Icon::File,
        }
    }
    /// Ícone da barra lateral para uma pasta da raiz (pelo nome).
    pub fn for_place(label: &str) -> Icon {
        match label.to_ascii_lowercase().as_str() {
            "início" | "inicio" => Icon::Home,
            "downloads" | "download" | "baixados" => Icon::Download,
            "system" | "sistema" => Icon::Settings,
            "imagens" | "imagem" | "fotos" | "pictures" => Icon::Image,
            "videos" | "vídeos" | "video" => Icon::Video,
            "musicas" | "música" | "músicas" | "musica" | "music" => Icon::Audio,
            "documentos" | "documents" => Icon::Text,
            _ => Icon::Folder,
        }
    }
    pub fn ops(self) -> &'static [Op] {
        use Op::*;
        const PAGE: Op = Fill(&[(7.0, 3.0), (14.0, 3.0), (19.0, 8.0), (19.0, 20.0), (5.0, 20.0), (5.0, 5.0)]);
        const PAGE_LINE: Op = Poly(&[(14.0, 3.0), (7.0, 3.0), (5.0, 5.0), (5.0, 20.0), (19.0, 20.0), (19.0, 8.0), (14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
        match self {
            Icon::Folder => &[Tint(2.5, 8.0, 19.0, 12.5, 3.0), Rect(2.5, 8.0, 19.0, 12.5, 3.0), Poly(&[(2.6, 11.0), (2.6, 6.5), (8.6, 6.5), (10.4, 8.0)])],
            Icon::File => &[PAGE, PAGE_LINE],
            Icon::Text => &[PAGE, PAGE_LINE, Line(8.5, 12.0, 15.5, 12.0), Line(8.5, 15.0, 15.5, 15.0), Line(8.5, 17.5, 12.5, 17.5)],
            Icon::Image => &[PAGE, PAGE_LINE, Circle(9.6, 12.4, 1.3), Poly(&[(6.5, 18.2), (10.6, 14.6), (13.0, 16.6), (15.0, 15.0), (17.5, 18.2)])],
            Icon::Audio => &[PAGE, PAGE_LINE, Circle(10.4, 16.8, 1.7), Poly(&[(12.1, 16.8), (12.1, 10.8), (15.4, 12.4)])],
            Icon::Video => &[PAGE, PAGE_LINE, Poly(&[(10.2, 11.6), (10.2, 17.0), (15.0, 14.3), (10.2, 11.6)])],
            Icon::Archive => &[PAGE, PAGE_LINE, Dot(11.0, 5.4), Dot(11.0, 7.8), Dot(11.0, 10.2), Rect(9.0, 12.4, 4.0, 5.0, 1.2)],
            Icon::Code => &[PAGE, PAGE_LINE, Poly(&[(10.2, 11.6), (7.8, 14.6), (10.2, 17.6)]), Poly(&[(13.8, 11.6), (16.2, 14.6), (13.8, 17.6)])],
            Icon::Home => &[Poly(&[(3.5, 11.2), (12.0, 3.8), (20.5, 11.2)]), Poly(&[(5.8, 9.6), (5.8, 20.0), (18.2, 20.0), (18.2, 9.6)]), Poly(&[(10.0, 20.0), (10.0, 14.6), (14.0, 14.6), (14.0, 20.0)])],
            Icon::Drive => &[Rect(3.0, 12.0, 18.0, 7.5, 2.5), Poly(&[(5.0, 12.0), (7.2, 5.6), (16.8, 5.6), (19.0, 12.0)]), Dot(17.0, 15.75), Line(6.5, 15.75, 10.5, 15.75)],
            Icon::Download => &[Line(12.0, 4.0, 12.0, 15.0), Poly(&[(7.6, 10.6), (12.0, 15.0), (16.4, 10.6)]), Poly(&[(4.5, 16.0), (4.5, 19.5), (19.5, 19.5), (19.5, 16.0)])],
            Icon::Settings => &[
                Circle(12.0, 12.0, 5.4), Circle(12.0, 12.0, 1.9),
                Line(12.0, 4.8, 12.0, 2.6), Line(12.0, 19.2, 12.0, 21.4), Line(4.8, 12.0, 2.6, 12.0), Line(19.2, 12.0, 21.4, 12.0),
                Line(17.1, 6.9, 18.7, 5.3), Line(6.9, 6.9, 5.3, 5.3), Line(17.1, 17.1, 18.7, 18.7), Line(6.9, 17.1, 5.3, 18.7),
            ],
            Icon::Search => &[Circle(10.5, 10.5, 6.5), Line(15.3, 15.3, 20.5, 20.5)],
            Icon::Plus => &[Line(12.0, 5.0, 12.0, 19.0), Line(5.0, 12.0, 19.0, 12.0)],
            Icon::More => &[Dot(5.0, 12.0), Dot(12.0, 12.0), Dot(19.0, 12.0)],
            Icon::Grid => &[Rect(4.0, 4.0, 6.5, 6.5, 1.6), Rect(13.5, 4.0, 6.5, 6.5, 1.6), Rect(4.0, 13.5, 6.5, 6.5, 1.6), Rect(13.5, 13.5, 6.5, 6.5, 1.6)],
        }
    }
}

const FILL_ALPHA: f32 = 0.14;

/// Desenha `icon` centrado em (`cx`,`cy`) com lado `size` (px). `stroke` em unidades da grade (1,6 = padrão);
/// `color` 0xRRGGBB. Só usa os primitivos do `Canvas` (traço, círculo, retângulo), sem imagens.
pub fn draw(cv: &mut Canvas, icon: Icon, cx: f32, cy: f32, size: f32, stroke: f32, color: u32) {
    let k = size / 24.0;
    let (ox, oy) = (cx - size * 0.5, cy - size * 0.5);
    let col = rgb((color >> 16) as u8, (color >> 8) as u8, color as u8);
    let t = stroke * k;
    let p = |x: f32, y: f32| (ox + x * k, oy + y * k);
    for op in icon.ops() {
        match *op {
            Op::Line(a, b, c, d) => { let (x0, y0) = p(a, b); let (x1, y1) = p(c, d); cv.line(x0, y0, x1, y1, t, col); }
            Op::Poly(pts) => { let v: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| p(x, y)).collect(); cv.polyline(&v, t, col); }
            Op::Rect(x, y, w, h, r) => { let (x0, y0) = p(x, y); cv.rrect_stroke(Rect::new(x0, y0, w * k, h * k), r * k, t, col); }
            Op::Circle(x, y, r) => { let (x0, y0) = p(x, y); cv.ring(x0, y0, r * k, t, col); }
            Op::Dot(x, y) => { let (x0, y0) = p(x, y); cv.circle(x0, y0, t * 0.62, Paint::Solid(col), 1.0); }
            Op::Fill(pts) => { let v: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| p(x, y)).collect(); cv.polys(&[v], col, FILL_ALPHA); }
            Op::Tint(x, y, w, h, r) => { let (x0, y0) = p(x, y); cv.rrect(Rect::new(x0, y0, w * k, h * k), r * k, Paint::Solid(col), FILL_ALPHA); }
        }
    }
}

fn n(v: f32) -> String {
    let s = format!("{:.2}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    String::from(if s.is_empty() { "0" } else { s })
}

/// O mesmo ícone como SVG (24×24, traço `stroke`, cor do tema do ícone).
pub fn svg(icon: Icon, stroke: f32) -> String {
    let c = format!("#{:06x}", icon.color());
    let mut o = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"{c}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n", n(stroke));
    let pts = |v: &[(f32, f32)]| v.iter().map(|&(x, y)| format!("{},{}", n(x), n(y))).collect::<Vec<_>>().join(" ");
    for op in icon.ops() {
        match *op {
            Op::Line(a, b, c2, d) => o.push_str(&format!("  <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"/>\n", n(a), n(b), n(c2), n(d))),
            Op::Poly(v) => o.push_str(&format!("  <polyline points=\"{}\"/>\n", pts(v))),
            Op::Rect(x, y, w, h, r) => o.push_str(&format!("  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\"/>\n", n(x), n(y), n(w), n(h), n(r))),
            Op::Circle(x, y, r) => o.push_str(&format!("  <circle cx=\"{}\" cy=\"{}\" r=\"{}\"/>\n", n(x), n(y), n(r))),
            Op::Dot(x, y) => o.push_str(&format!("  <circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{c}\" stroke=\"none\"/>\n", n(x), n(y), n(stroke * 0.62))),
            Op::Fill(v) => o.push_str(&format!("  <polygon points=\"{}\" fill=\"{c}\" fill-opacity=\"{}\" stroke=\"none\"/>\n", pts(v), n(FILL_ALPHA))),
            Op::Tint(x, y, w, h, r) => o.push_str(&format!("  <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"{c}\" fill-opacity=\"{}\" stroke=\"none\"/>\n", n(x), n(y), n(w), n(h), n(r), n(FILL_ALPHA))),
        }
    }
    o.push_str("</svg>\n");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_map_to_their_category_and_places_to_their_icon() {
        assert_eq!(Icon::for_file("nota.TXT"), Icon::Text);
        assert_eq!(Icon::for_file("main.rs"), Icon::Code);
        assert_eq!(Icon::for_file("foto.jpeg"), Icon::Image);
        assert_eq!(Icon::for_file("a.b.mp3"), Icon::Audio);
        assert_eq!(Icon::for_file("filme.mkv"), Icon::Video);
        assert_eq!(Icon::for_file("pacote.tar"), Icon::Archive);
        assert_eq!(Icon::for_file("dados.bin"), Icon::File);
        assert_eq!(Icon::for_file("semextensao"), Icon::File);
        assert_eq!(Icon::for_file(".oculto"), Icon::File, "arquivo oculto nao tem extensao");
        assert_eq!(Icon::for_place("Início"), Icon::Home);
        assert_eq!(Icon::for_place("downloads"), Icon::Download);
        assert_eq!(Icon::for_place("public"), Icon::Folder);
        assert_eq!(Icon::for_place("Imagens"), Icon::Image);
        assert_eq!(Icon::for_place("Vídeos"), Icon::Video);
        assert_eq!(Icon::for_place("Música"), Icon::Audio);
        assert_eq!(Icon::for_place("Documentos"), Icon::Text);
    }

    #[test]
    fn every_icon_stays_inside_the_24_grid_and_has_a_unique_name() {
        let mut names = alloc::collections::BTreeSet::new();
        for i in ALL {
            assert!(names.insert(i.name()), "nome repetido {}", i.name());
            assert!(!i.ops().is_empty());
            let inside = |x: f32, y: f32| (0.0..=24.0).contains(&x) && (0.0..=24.0).contains(&y);
            for op in i.ops() {
                match *op {
                    Op::Line(a, b, c, d) => assert!(inside(a, b) && inside(c, d)),
                    Op::Poly(v) | Op::Fill(v) => assert!(v.iter().all(|&(x, y)| inside(x, y)), "{:?}", i),
                    Op::Rect(x, y, w, h, _) | Op::Tint(x, y, w, h, _) => assert!(inside(x, y) && inside(x + w, y + h)),
                    Op::Circle(x, y, r) => assert!(inside(x - r, y - r) && inside(x + r, y + r), "{:?}", i),
                    Op::Dot(x, y) => assert!(inside(x, y)),
                }
            }
        }
    }

    #[test]
    fn drawing_paints_only_inside_the_icon_box_at_several_sizes() {
        for size in [16.0f32, 22.0, 64.0] {
            for i in ALL {
                let mut cv = Canvas::new(120, 120);
                cv.fill(rgb(0x1c, 0x1c, 0x1e));
                let before = cv.px.clone();
                draw(&mut cv, i, 60.0, 60.0, size, 1.6, i.color());
                let margin = (size / 24.0 * 1.6).ceil() as i32 + 1;
                let (lo, hi) = (60 - (size as i32) / 2 - margin, 60 + (size as i32) / 2 + margin);
                let mut changed = 0;
                for y in 0..120i32 { for x in 0..120i32 {
                    if cv.px[(y * 120 + x) as usize] != before[(y * 120 + x) as usize] {
                        changed += 1;
                        assert!(x >= lo && x <= hi && y >= lo && y <= hi, "{:?} pintou fora da caixa em ({x},{y}) a {size}px", i);
                    }
                } }
                assert!(changed > 6, "{:?} nao desenhou nada a {size}px", i);
            }
        }
    }

    #[test]
    fn svg_is_well_formed_and_uses_the_icon_color() {
        for i in ALL {
            let s = svg(i, 1.6);
            assert!(s.starts_with("<svg ") && s.trim_end().ends_with("</svg>"));
            assert!(s.contains("viewBox=\"0 0 24 24\"") && s.contains(&format!("#{:06x}", i.color())));
            assert_eq!(s.matches('<').count(), s.matches('>').count());
            assert!(!s.contains("NaN") && !s.contains("inf"));
        }
        assert!(svg(Icon::Plus, 1.6).contains("<line x1=\"12\" y1=\"5\" x2=\"12\" y2=\"19\"/>"));
    }
}
