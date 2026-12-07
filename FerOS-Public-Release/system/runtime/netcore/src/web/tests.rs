use super::*;
use alloc::string::ToString;

/// Fonte de teste: cada letra mede metade do tamanho (negrito um pouco mais).
struct Mono;
impl Measure for Mono {
    fn width(&mut self, s: &str, size: f32, f: Font) -> f32 { s.chars().count() as f32 * size * if f == Font::Bold { 0.6 } else { 0.5 } }
}
const VP: Viewport = Viewport { w: 800.0, h: 600.0 };

fn page(html: &str) -> Page { page_with(html, &[]) }
fn page_with(html: &str, ext: &[&str]) -> Page {
    let (_, p) = render(html.as_bytes(), ext, VP, &mut Mono, &|_| None);
    p
}
fn text_at<'a>(p: &'a Page, t: &str) -> (f32, f32, &'a Item) {
    p.items.iter().find_map(|i| match i { Item::Text { x, y, text, .. } if text.contains(t) => Some((*x, *y, i)), _ => None }).unwrap_or_else(|| panic!("texto {t:?} ausente: {:#?}", p.items))
}
fn rect_with(p: &Page, color: u32) -> R {
    p.items.iter().find_map(|i| match i { Item::Rect { r, color: c, .. } if *c == color => Some(*r), _ => None }).unwrap_or_else(|| panic!("ret {color:#x} ausente"))
}

#[test]
fn blocks_stack_with_collapsed_margins_and_auto_centering() {
    let p = page("<style>body{margin:0} .a{height:50px;margin-bottom:30px;background:#f00} .b{height:20px;margin-top:10px;background:#0f0}\
        .c{width:200px;height:10px;margin:0 auto;background:#00f}</style><div class=a></div><div class=b></div><div class=c></div>");
    let a = rect_with(&p, 0xffff0000);
    let b = rect_with(&p, 0xff00ff00);
    let c = rect_with(&p, 0xff0000ff);
    assert_eq!((a.x, a.y, a.w, a.h), (0.0, 0.0, 800.0, 50.0));
    assert_eq!(b.y, 80.0, "margens 30 e 10 se juntam em 30");
    assert_eq!((c.x, c.w), (300.0, 200.0), "margin: 0 auto centraliza");
}

#[test]
fn text_wraps_inside_padding_and_aligns() {
    let p = page("<style>body{margin:0} p{width:100px;padding:10px;font-size:10px;line-height:20px;margin:0;text-align:center}</style>\
        <p>aaaa bbbb cccc dddd eeee ffff</p>");
    // 5 px por letra: "aaaa bbbb cccc" = 70 px cabe em 100; a 4a palavra iria a 95, a 5a passa
    let (x1, y1, _) = text_at(&p, "aaaa");
    let (_, y2, _) = text_at(&p, "eeee");
    assert!(x1 >= 10.0 && x1 < 15.0, "centralizado dentro do preenchimento: {x1}");
    assert_eq!(y2 - y1, 20.0, "segunda linha 20 px abaixo");
    assert!(y1 >= 10.0);
}

#[test]
fn flex_row_justify_between_and_align_center() {
    let p = page("<style>body{margin:0} .f{display:flex;justify-content:space-between;align-items:center;height:100px}\
        .f div{width:100px;height:40px} .x{background:#111111} .y{background:#222222} .z{background:#333333}</style>\
        <div class=f><div class=x></div><div class=y></div><div class=z></div></div>");
    let (x, y, z) = (rect_with(&p, 0xff111111), rect_with(&p, 0xff222222), rect_with(&p, 0xff333333));
    assert_eq!((x.x, y.x, z.x), (0.0, 350.0, 700.0));
    assert_eq!(x.y, 30.0, "centralizado na altura de 100");
}

#[test]
fn flex_grow_shrink_gap_and_wrap() {
    let p = page("<style>body{margin:0} .f{display:flex;gap:10px} .a{flex:1;height:5px;background:#aaaaaa} .b{flex:2;height:5px;background:#bbbbbb} .c{width:200px;flex-shrink:0;height:5px;background:#cccccc}</style>\
        <div class=f><div class=a></div><div class=b></div><div class=c></div></div>");
    let (a, b, c) = (rect_with(&p, 0xffaaaaaa), rect_with(&p, 0xffbbbbbb), rect_with(&p, 0xffcccccc));
    // 800 - 200 - 20 de gap = 580 em 1:2
    assert!((a.w - 193.33).abs() < 0.5 && (b.w - 386.67).abs() < 0.5 && c.w == 200.0, "{} {} {}", a.w, b.w, c.w);
    assert!((c.x - 600.0).abs() < 0.5);
    let p = page("<style>body{margin:0} .f{display:flex;flex-wrap:wrap} .f div{width:300px;height:10px;background:#123456}</style><div class=f><div></div><div></div><div></div></div>");
    let ys: Vec<f32> = p.items.iter().filter_map(|i| match i { Item::Rect { r, color: 0xff123456, .. } => Some(r.y), _ => None }).collect();
    assert_eq!(ys, [0.0, 0.0, 10.0], "a terceira quebra de linha");
}

#[test]
fn flex_column_and_row_reverse() {
    let p = page("<style>body{margin:0} .c{display:flex;flex-direction:column;align-items:center} .c div{width:100px;height:20px;background:#abcdef}</style><div class=c><div></div><div></div></div>");
    let rs: Vec<R> = p.items.iter().filter_map(|i| match i { Item::Rect { r, color: 0xffabcdef, .. } => Some(*r), _ => None }).collect();
    assert_eq!((rs[0].x, rs[0].y, rs[1].y), (350.0, 0.0, 20.0));
}

#[test]
fn grid_columns_with_fr_gap_and_span() {
    let p = page("<style>body{margin:0} .g{display:grid;grid-template-columns:repeat(3,1fr);gap:20px} .g div{height:30px;background:#0a0a0a} .w{grid-column:span 2}</style>\
        <div class=g><div></div><div></div><div></div><div class=w></div><div></div></div>");
    let rs: Vec<R> = p.items.iter().filter_map(|i| match i { Item::Rect { r, color: 0xff0a0a0a, .. } => Some(*r), _ => None }).collect();
    let cw = (800.0 - 40.0) / 3.0;
    assert!((rs[1].x - (cw + 20.0)).abs() < 0.5 && (rs[0].w - cw).abs() < 0.5);
    assert_eq!(rs[3].y, 50.0, "segunda linha depois do gap");
    assert!((rs[3].w - (cw * 2.0 + 20.0)).abs() < 0.5, "span 2");
}

#[test]
fn inline_elements_links_images_and_inline_blocks() {
    let p = page("<style>body{margin:0;font-size:10px} .btn{display:inline-block;padding:5px 10px;background:#ff0000;border-radius:4px}</style>\
        <p>veja <a href=/x>o link</a> e <span class=btn>clique</span> <img src=a.png width=40 height=20></p>");
    let (lx, _, it) = text_at(&p, "o link");
    assert!(matches!(it, Item::Text { link: 1, underline: true, .. }), "link sublinhado e marcado");
    assert_eq!(p.links, ["/x".to_string()]);
    let btn = rect_with(&p, 0xffff0000);
    assert!(btn.x > lx && btn.w == 10.0 * 0.5 * 6.0 + 20.0, "inline-block do tamanho do texto + preenchimento: {:?}", btn);
    let img = p.items.iter().find_map(|i| match i { Item::Image { r, img, .. } => Some((*r, *img)), _ => None }).unwrap();
    assert_eq!((img.0.w, img.0.h, img.1), (40.0, 20.0, 1));
    assert_eq!(p.images[0].src, "a.png");
}

#[test]
fn absolute_inside_relative_and_fixed() {
    let p = page("<style>body{margin:0} .r{position:relative;margin-top:100px;height:200px} .a{position:absolute;right:10px;bottom:20px;width:50px;height:30px;background:#010203}</style>\
        <div class=r><div class=a></div></div>");
    let a = rect_with(&p, 0xff010203);
    assert_eq!((a.x, a.y), (800.0 - 10.0 - 50.0, 100.0 + 200.0 - 20.0 - 30.0));
}

#[test]
fn forms_produce_fields_and_buttons() {
    let p = page("<form><input name=q placeholder=Buscar><button>Ir</button><input type=submit value=Enviar><input type=hidden name=h value=1><input type=checkbox checked></form>");
    let kinds: Vec<(FieldKind, &str)> = p.fields.iter().map(|f| (f.kind, f.name.as_str())).collect();
    assert_eq!(kinds, [(FieldKind::Text, "q"), (FieldKind::Submit, ""), (FieldKind::Submit, "")]);
    assert_eq!(p.fields[0].placeholder, "Buscar");
    assert_eq!(p.fields[1].value, "Ir");
    assert!(p.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "Ir")), "rótulo do botão desenhado");
}

#[test]
fn display_none_lists_tables_and_external_css() {
    let p = page_with("<link rel=stylesheet href=s.css><ul><li>um<li>dois</ul><div class=h>escondido</div><table><tr><td>A</td><td>B</td></tr></table>", &[".h{display:none}"]);
    assert!(!p.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text.contains("escondido"))));
    assert!(p.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "\u{2022}")), "marcador de lista");
    let (ax, ay, _) = text_at(&p, "A");
    let (bx, by, _) = text_at(&p, "B");
    assert!(bx > ax && (ay - by).abs() < 0.01, "células lado a lado");
}

#[test]
fn background_propagates_and_huge_words_break() {
    let p = page("<style>body{background:#202124;margin:0;font-size:10px}</style><div style='width:50px'>aaaaaaaaaaaaaaaaaaaa</div>");
    assert_eq!(p.bg, 0xff202124);
    let ws: Vec<&str> = p.items.iter().filter_map(|i| match i { Item::Text { text, .. } => Some(text.as_str()), _ => None }).collect();
    assert_eq!(ws, ["aaaaaaaaaa", "aaaaaaaaaa"], "palavra maior que a caixa quebra por letra");
}

#[test]
fn opacity_visibility_and_overflow_clip() {
    let p = page("<style>body{margin:0} .o{opacity:.5;background:#ff0000;height:10px} .v{visibility:hidden;background:#00ff00;height:10px} .c{overflow:hidden;height:20px}</style>\
        <div class=o></div><div class=v></div><div class=c><p>x</p></div>");
    assert!(p.items.iter().any(|i| matches!(i, Item::Rect { color, .. } if *color == 0x7fff0000)), "metade da opacidade");
    assert!(!p.items.iter().any(|i| matches!(i, Item::Rect { color, .. } if *color == 0xff00ff00)), "invisível não desenha");
    assert!(p.items.iter().any(|i| matches!(i, Item::PushClip(r) if r.h == 20.0)) && p.items.iter().any(|i| matches!(i, Item::PopClip)));
}

#[test]
fn a_realistic_header_with_nav_and_cards() {
    let html = r#"<!doctype html><html><head><style>
        :root{--brand:#1a73e8;--gap:16px}
        *{box-sizing:border-box}
        body{margin:0;font-family:Arial,sans-serif;color:#202124}
        header{display:flex;align-items:center;justify-content:space-between;padding:0 24px;height:64px;background:var(--brand);color:#fff}
        nav a{color:#fff;text-decoration:none;margin-left:var(--gap)}
        .hero{text-align:center;padding:48px 16px}
        .hero h1{font-size:40px;margin:0 0 8px}
        .cards{display:grid;grid-template-columns:repeat(auto-fill,minmax(220px,1fr));gap:var(--gap);padding:0 24px;max-width:1000px;margin:0 auto}
        .card{border:1px solid #dadce0;border-radius:8px;padding:16px;background:#fff}
        .card a{display:block;margin-top:8px}
    </style></head><body>
    <header><b class=logo>Fer</b><nav><a href=/a>Notícias</a><a href=/b>Vídeos</a></nav></header>
    <section class=hero><h1>Olá, mundo</h1><p>Um site de verdade.</p></section>
    <div class=cards><div class=card>Um<a href=/1>Abrir</a></div><div class=card>Dois<a href=/2>Abrir</a></div><div class=card>Três<a href=/3>Abrir</a></div></div>
    </body></html>"#;
    let p = page(html);
    let header = rect_with(&p, 0xff1a73e8);
    assert_eq!((header.x, header.y, header.w, header.h), (0.0, 0.0, 800.0, 64.0));
    let (lx, ly, _) = text_at(&p, "Fer");
    assert!(lx >= 24.0 && ly > 10.0 && ly < 40.0, "logo à esquerda, centralizado na altura: {lx} {ly}");
    let (nx, _, nav) = text_at(&p, "Vídeos");
    assert!(nx > 600.0, "nav à direita: {nx}");
    assert!(matches!(nav, Item::Text { color: 0xffffffff, underline: false, .. }));
    let (hx, hy, h1) = text_at(&p, "Olá, mundo");
    assert!(hy > 64.0 + 40.0 && matches!(h1, Item::Text { size, .. } if *size == 40.0));
    assert!(hx > 150.0 && hx < 400.0, "título centralizado: {hx}");
    // 3 cartões lado a lado (800 - 48 de padding, colunas de no mínimo 220)
    let cards: Vec<R> = p.items.iter().filter_map(|i| match i { Item::Border { r, .. } => Some(*r), _ => None }).collect();
    assert_eq!(cards.len(), 3);
    assert!(cards[0].y == cards[1].y && cards[1].x > cards[0].x + 200.0, "{:?}", cards);
    assert_eq!(p.links.len(), 5);
    assert!(p.items.iter().any(|i| matches!(i, Item::Hit { link: 3, .. })), "o link em bloco tem área de toque");
}

/// `WEB_BENCH_HTML=pagina.html WEB_BENCH_CSS=folha.css cargo test --release -p netcore web::tests::bench -- --nocapture`
#[test]
fn bench() {
    let (Ok(h), Ok(c)) = (std::env::var("WEB_BENCH_HTML"), std::env::var("WEB_BENCH_CSS")) else { return };
    let html = std::fs::read(h).unwrap();
    let css = std::fs::read_to_string(c).unwrap();
    let vp = Viewport { w: 1200.0, h: 800.0 };
    let t0 = std::time::Instant::now();
    let d = dom::parse(&html);
    let t1 = std::time::Instant::now();
    let mut ua = css::Sheet::default();
    ua.add(style::UA_CSS, vp);
    let mut au = css::Sheet::default();
    au.add(&css, vp);
    let t2 = std::time::Instant::now();
    let st = style::compute(&d, &ua, &au, vp);
    let t3 = std::time::Instant::now();
    let p = Prepared { dom: d, styled: st, vp, title: String::new(), sheets: Vec::new() };
    let page = layout(&p, &mut Mono, &|_| None);
    let t4 = std::time::Instant::now();
    std::println!("dom {:?} css {:?} ({} regras) estilo {:?} layout {:?} ({} itens, {} nos)", t1 - t0, t2 - t1, au.rules.len(), t3 - t2, t4 - t3, page.items.len(), p.dom.nodes.len());
}

#[test]
fn a_card_inside_a_link_takes_the_whole_line_and_svg_icons_keep_their_space() {
    let p = page("<style>body{margin:0;font-size:10px} .card{padding:10px;background:#eeeeee}</style><div><a href=/c><div class=card>titulo</div></a>\
        <svg width=24 height=24 viewBox='0 0 24 24'><path d='M0 0'/></svg><span>depois</span></div>");
    let card = rect_with(&p, 0xffeeeeee);
    assert_eq!((card.x, card.w), (0.0, 800.0), "o cartão ocupa a linha inteira");
    assert!(p.items.iter().any(|i| matches!(i, Item::Hit { link: 1, .. })), "o cartão inteiro é o link");
    let (dx, dy, _) = text_at(&p, "depois");
    assert!(dy > card.y + card.h - 1.0, "o que vem depois fica abaixo do cartão");
    assert!(dx >= 24.0, "o ícone SVG ocupa os 24 px dele: {dx}");
}

/// Páginas aleatórias e malformadas nunca derrubam o motor (o navegador inteiro cairia junto).
#[test]
fn random_and_broken_pages_never_panic() {
    let tags = ["div", "span", "p", "a href=/x", "ul", "li", "table", "tr", "td", "img src=a.png", "input", "button", "b", "h1", "svg width=10", "br", "section", "form", "select", "textarea", "pre", "</div>", "</p>", "</td>", "<", ">", "&amp;", "&#9999999;", "\"", "'"];
    let styles = ["display:flex", "display:grid;grid-template-columns:repeat(auto-fill,minmax(50px,1fr))", "position:absolute;right:0;bottom:-10px", "float:left;width:30%",
        "margin:0 auto;width:120px", "padding:calc(10% - 4px)", "flex:1 1 0", "flex-direction:column;justify-content:space-around", "width:-50px;height:1e9px",
        "font-size:0", "font-size:500px", "line-height:0", "white-space:pre", "display:none", "visibility:hidden", "opacity:0", "overflow:hidden;height:0",
        "border:9999px solid red", "margin:-100px", "display:table-row", "display:inline-block;width:200%", "grid-column:span 99", "max-width:0", "min-height:100vh",
        "display:contents", "position:fixed;top:0;left:0", "text-transform:uppercase", "background:linear-gradient(red", "color:var(--x,var(--y,var(--z)))"];
    let mut seed = 0x1234_5678u64;
    let mut rnd = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed % n as u64) as usize };
    for _ in 0..400 {
        let mut h = String::from("<style>:root{--x:var(--x)} .a{");
        h.push_str(styles[rnd(styles.len())]);
        h.push_str("} *{");
        h.push_str(styles[rnd(styles.len())]);
        h.push_str("}</style>");
        for _ in 0..rnd(60) {
            let t = tags[rnd(tags.len())];
            match rnd(4) {
                0 => { h.push('<'); h.push_str(t); h.push_str(" class=a style='"); h.push_str(styles[rnd(styles.len())]); h.push_str("'>"); }
                1 => { h.push_str("texto com palavras "); }
                2 => { h.push_str("</"); h.push_str(t.split(' ').next().unwrap()); h.push('>'); }
                _ => { h.push('<'); h.push_str(t); h.push('>'); }
            }
        }
        for w in [0.0f32, 1.0, 320.0, 1400.0] {
            let vp = Viewport { w, h: 500.0 };
            let (_, p) = render(h.as_bytes(), &["div{width:50%}"], vp, &mut Mono, &|_| Some((100.0, 0.0)));
            assert!(p.height.is_finite());
            for it in &p.items { if let Item::Text { x, y, .. } = it { assert!(x.is_finite() && y.is_finite(), "{h}"); } }
        }
    }
}

#[test]
fn deep_nesting_does_not_overflow_the_stack() {
    let mut h = String::new();
    for _ in 0..5000 { h.push_str("<div><span><b>"); }
    h.push_str("fundo");
    let (_, p) = render(h.as_bytes(), &[], VP, &mut Mono, &|_| None);
    assert!(p.height.is_finite());
    let mut h = String::new();
    for _ in 0..20000 { h.push_str("<i>"); }
    h.push_str("x");
    let (_, p) = render(h.as_bytes(), &[], VP, &mut Mono, &|_| None);
    assert!(p.height.is_finite());
}

// ───────────── C3.195 ─────────────

#[test]
fn c3195_text_flows_around_a_left_float_and_returns_below_it() {
    // flutuante de 100x60 à esquerda; linhas de 20 px: as 3 primeiras começam em x=100, a 4ª volta para x=0
    let p = page("<style>body{margin:0} .f{float:left;width:100px;height:60px;background:#ff0000} p{margin:0;width:300px;font-size:10px;line-height:20px}</style>\
        <p><span class=f></span>aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm nnnn oooo pppp qqqq rrrr ssss tttt uuuu vvvv wwww xxxx yyyy zzzz 1111 2222 3333 4444 5555 6666</p>");
    let f = rect_with(&p, 0xffff0000);
    assert_eq!((f.x, f.y, f.w, f.h), (0.0, 0.0, 100.0, 60.0));
    let (x1, y1, _) = text_at(&p, "aaaa");
    assert_eq!((x1, y1 - y1.floor() >= 0.0), (100.0, true), "primeira linha ao lado do flutuante");
    // linhas ao lado: 200 px livres = 8 palavras de 4 letras (5 px) com espaço (cabem 8: 8*20+7*5=195)
    let lines: Vec<(f32, f32)> = p.items.iter().filter_map(|i| match i { Item::Text { x, y, .. } => Some((*x, *y)), _ => None }).collect();
    let beside: Vec<_> = lines.iter().filter(|l| l.1 < 60.0).collect();
    let below: Vec<_> = lines.iter().filter(|l| l.1 >= 60.0).collect();
    assert!(beside.iter().all(|l| l.0 == 100.0), "ao lado começam em 100: {lines:?}");
    assert!(!below.is_empty() && below.iter().all(|l| l.0 == 0.0), "abaixo voltam a 0: {lines:?}");
}

#[test]
fn c3195_right_float_and_paragraphs_after_it_wrap_too_and_clear_goes_below() {
    let p = page("<style>body{margin:0;width:400px} img{float:right;width:150px;height:100px;margin-left:10px} p{margin:0;font-size:10px;line-height:20px} .c{clear:both;height:5px;background:#00ff00}</style>\
        <img src=a.png><p>um dois tres</p><p>quatro cinco</p><div class=c></div>");
    let (x, y, it) = text_at(&p, "um");
    let Item::Text { .. } = it else { unreachable!() };
    assert_eq!((x, y < 20.0), (0.0, true));
    let img = p.items.iter().find_map(|i| match i { Item::Image { r, .. } => Some(*r), _ => None });
    let _ = img; // imagem sem tamanho baixado: sem item; o flutuante ocupa o lugar do mesmo jeito
    // o segundo parágrafo também está ao lado (largura 400 - 160): uma linha cada
    let (_, y2, _) = text_at(&p, "quatro");
    assert!(y2 < 100.0, "segundo parágrafo ao lado do flutuante: {y2}");
    let c = rect_with(&p, 0xff00ff00);
    assert_eq!(c.y, 100.0, "clear: both desce para depois do flutuante");
}

#[test]
fn c3195_floats_line_up_side_by_side_then_drop_and_overflow_hidden_contains_them() {
    let p = page("<style>body{margin:0} .row{overflow:hidden;width:300px;background:#123456} .col{float:left;width:100px;height:30px} .a{background:#aa0000} .b{background:#bb0000} .c{background:#cc0000} .d{background:#dd0000;height:10px}</style>\
        <div class=row><div class='col a'></div><div class='col b'></div><div class='col c'></div><div class='col d'></div></div><p id=after style='margin:0'>depois</p>");
    let (a, b, c, d) = (rect_with(&p, 0xffaa0000), rect_with(&p, 0xffbb0000), rect_with(&p, 0xffcc0000), rect_with(&p, 0xffdd0000));
    assert_eq!((a.x, b.x, c.x), (0.0, 100.0, 200.0));
    assert_eq!((a.y, b.y, c.y), (0.0, 0.0, 0.0));
    assert_eq!((d.x, d.y), (0.0, 30.0), "o quarto não cabe: desce para baixo dos outros");
    let row = rect_with(&p, 0xff123456);
    assert_eq!(row.h, 40.0, "overflow: hidden contém os flutuantes");
    let (_, y, _) = text_at(&p, "depois");
    assert!(y >= 40.0);
}

#[test]
fn c3195_media_object_box_sits_beside_the_float() {
    let p = page("<style>body{margin:0;width:500px} .pic{float:left;width:80px;height:80px;margin-right:20px;background:#010101} .body{overflow:hidden;background:#020202;height:10px}</style>\
        <div class=pic></div><div class=body>texto</div>");
    let b = rect_with(&p, 0xff020202);
    assert_eq!((b.x, b.w), (100.0, 400.0), "caixa com overflow fica ao lado do flutuante");
}

#[test]
fn c3195_before_and_after_create_boxes_with_content() {
    let p = page("<style>body{margin:0} .q::before{content:'\\201C';color:#ff0000} .q::after{content:\"\\201D  fim\"} .b::before{content:'';display:block;width:30px;height:4px;background:#00ff00}\
        a[href]::after{content:' (' attr(href) ')'} .icon::before{content:'\\f101'} .no::before{content:none} *,*::before,*::after{box-sizing:border-box}</style>\
        <p class=q>frase</p><div class=b>abaixo</div><p><a href=/x>ir</a></p><span class=icon>i</span><p class=no>nada</p>");
    let (xq, _, it) = text_at(&p, "\u{201c}");
    let Item::Text { color, .. } = it else { unreachable!() };
    assert_eq!(*color, 0xffff0000, "estilo do ::before");
    let (xf, _, _) = text_at(&p, "frase");
    assert!(xf > xq, "::before vem antes do texto");
    let (_, _, _) = text_at(&p, "\u{201d} fim");
    let bar = rect_with(&p, 0xff00ff00);
    assert_eq!((bar.w, bar.h), (30.0, 4.0), "::before com display:block e tamanho");
    let (_, yb, _) = text_at(&p, "abaixo");
    assert!(yb >= bar.y + 4.0, "o bloco do ::before fica em cima do texto");
    text_at(&p, "(/x)");
    assert!(!p.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text.contains('\u{f101}'))), "ícone de fonte de ícones não vira quadrado");
    let all: alloc::string::String = p.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.clone()) } else { None }).collect();
    assert!(all.contains("nada") && !all.contains("none"));
}

#[test]
fn c3195_clearfix_after_makes_the_parent_hold_its_floats() {
    let p = page("<style>body{margin:0} .cf::after{content:'';display:table;clear:both} .box{background:#0000ff} .fl{float:left;width:50px;height:70px}</style>\
        <div class='cf box'><div class=fl></div><div class=fl></div></div>");
    let b = rect_with(&p, 0xff0000ff);
    assert_eq!(b.h, 70.0, "o ::after com clear estica o pai até o fim dos flutuantes");
}

#[test]
fn c3195_background_images_with_size_position_and_repeat() {
    let html = "<style>body{margin:0} .hero{height:200px;background:#222 url(/img/capa.jpg) no-repeat center / cover;padding:10px}\
        .tile{height:50px;background-image:url('t.png');background-repeat:repeat-x;background-position:right 0;background-size:20px} .grad{height:10px;background:url(a.png), linear-gradient(#fff,#000)}</style>\
        <div class=hero>oi</div><div class=tile></div><div class=grad></div>";
    let (_, p) = render(html.as_bytes(), &[], VP, &mut Mono, &|s| if s == "/img/capa.jpg" { Some((400.0, 100.0)) } else { None });
    let bgs: alloc::vec::Vec<_> = p.items.iter().filter_map(|i| if let Item::BgImage { r, clip, img, size, pos, rx, ry } = i { Some((*r, *clip, *img, *size, *pos, *rx, *ry)) } else { None }).collect();
    assert_eq!(bgs.len(), 3);
    let (r, clip, img, size, pos, rx, ry) = bgs[0];
    assert_eq!(p.images[img as usize - 1].src, "/img/capa.jpg", "a imagem de fundo entra na lista para baixar");
    assert_eq!((clip.w, clip.h), (800.0, 220.0));
    assert_eq!((r.x, r.y, r.w, r.h), (0.0, 0.0, 800.0, 220.0));
    assert_eq!((size, rx, ry), (BgSize::Cover, false, false));
    assert_eq!(pos[0].pct, 50.0);
    // cover: 400x100 em 800x220 -> escala 2.2 (pela altura) = 880x220, centralizada: x = (800-880)/2 = -40
    let t = bg_tile(r, (400.0, 100.0), size, pos);
    assert_eq!((t.x, t.y, t.w, t.h), (-40.0, 0.0, 880.0, 220.0));
    rect_with(&p, 0xff222222);
    let (_, _, _, size2, pos2, rx2, ry2) = bgs[1];
    assert_eq!((rx2, ry2), (true, false));
    assert_eq!(size2, BgSize::Len(Some(BgLen { px: 20.0, pct: 0.0 }), None));
    assert_eq!((pos2[0].pct, pos2[1].px), (100.0, 0.0));
    let t2 = bg_tile(R::new(0.0, 0.0, 100.0, 50.0), (10.0, 5.0), size2, pos2);
    assert_eq!((t2.x, t2.w, t2.h), (80.0, 20.0, 10.0), "20px de largura, altura proporcional, encostada à direita");
    // url + gradiente: os dois (o gradiente embaixo)
    assert!(p.items.iter().any(|i| matches!(i, Item::Rect { grad: Some(_), .. })));
}

#[test]
fn c3195_font_family_picks_ferui_ferlibri_or_fercon() {
    let p = page("<style>.a{font-family:Calibri, sans-serif} .b{font-family:'Segoe UI', Arial} .c{font-family:'MyWebFont', Consolas, monospace} .d{font-family:Helvetica, Arial;font-weight:bold} .e{font-family:Unknown}</style>\
        <p class=a>doc</p><p class=b>ui</p><p class=c>code</p><p class=d>docb</p><p class=e>herda</p>");
    let f = |t: &str| match text_at(&p, t).2 { Item::Text { font, .. } => *font, _ => unreachable!() };
    assert_eq!(f("doc"), Font::Doc);
    assert_eq!(f("ui"), Font::Regular);
    assert_eq!(f("code"), Font::Mono);
    assert_eq!(f("docb"), Font::DocBold);
    assert_eq!(f("herda"), Font::Regular);
}
