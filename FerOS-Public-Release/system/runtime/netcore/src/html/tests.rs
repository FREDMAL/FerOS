use super::*;

fn texts(d: &Doc) -> Vec<(Kind, String)> { d.blocks.iter().map(|b| (b.kind, b.text())).collect() }
fn t(d: &Doc) -> Vec<String> { d.blocks.iter().map(|b| b.text()).collect() }

#[test]
fn extracts_title_headings_items_and_paragraphs() {
    let d = parse(b"<!DOCTYPE html><html><head><title> Minha  P&aacute;gina </title><style>p{color:red}</style></head>\
        <body><h1>Ol\xc3\xa1</h1><p>Um   texto <b>forte</b> e <a href='x'>link</a>.</p><ul><li>um</li><li>dois &amp; tres</li></ul>\
        <script>alert('x')</script><p>fim</p></body></html>");
    assert_eq!(d.title, "Minha Página");
    assert_eq!(texts(&d), [(Kind::Heading(1), "Olá".into()), (Kind::Text, "Um texto forte e link.".into()), (Kind::Item, "um".into()), (Kind::Item, "dois & tres".into()), (Kind::Text, "fim".into())]);
    assert_eq!(d.blocks[2].marker, "•");
}

#[test]
fn scripts_styles_comments_and_unknown_garbage_never_leak_into_the_text() {
    let d = parse(b"<p>a<!-- <p>oculto</p> -->b</p><script>if (a<b) { document.write('<p>x</p>') }</script><style>.x{}</style><p>c</p><noscript>js</noscript>");
    assert_eq!(t(&d), ["ab", "c"]);
    assert!(parse(b"<<<>>>&&&;;;<p").blocks.len() <= 1, "lixo nao derruba");
    assert_eq!(parse(b"").blocks.len(), 0);
    assert_eq!(parse(b"<p>unterminated <b").blocks.len(), 1);
    assert_eq!(parse(b"<p>x<script>sem fim <p>y").blocks.len(), 1, "script sem fechar engole o resto, nao vaza");
}

#[test]
fn decodes_numeric_entities_and_keeps_unknown_ones_literal() {
    let d = parse(b"<p>&#65;&#x42;&#233; &nbsp;x &foo; &amp</p>");
    assert_eq!(t(&d)[0], "ABé x &foo; &amp");
}

#[test]
fn long_inputs_are_bounded() {
    let big = "<p>x</p>".repeat(MAX_BLOCKS + 50);
    let d = parse(big.as_bytes());
    assert_eq!(d.blocks.len(), MAX_BLOCKS);
    assert!(d.cut);
    let one = alloc::format!("<p>{}</p>", "y".repeat(MAX_BLOCK_CHARS + 500));
    assert_eq!(t(&parse(one.as_bytes()))[0].chars().count(), MAX_BLOCK_CHARS);
    let links = "<a href=/x>l</a>".repeat(MAX_LINKS + 20);
    assert_eq!(parse(links.as_bytes()).links.len(), MAX_LINKS);
    let deep = "<div>".repeat(5000) + "oi";
    assert!(parse(deep.as_bytes()).blocks.len() <= 1);
}

#[test]
fn detects_html_versus_plain_text_and_handles_bad_utf8() {
    assert!(looks_like_html(b"  <!DOCTYPE HTML><html>"));
    assert!(looks_like_html(b"<h1>oi</h1>"));
    assert!(!looks_like_html(b"apenas texto\nlinha 2"));
    assert!(looks_like_html(b"\n<form action=x><input></form>"), "fragmento que comeca por <form e HTML");
    assert!(looks_like_html(b"<!-- c --><table><tr><td>x"));
    assert!(!looks_like_html(b"a < b e c > d\n2 <3 amor"));
    assert!(!looks_like_html(b"< espaco depois"));
    let p = plain(b"linha 1\r\nlinha\t2\n\xff\xfe");
    assert_eq!(p.blocks.len(), 3);
    assert_eq!(p.blocks[1].text(), "linha 2");
    let d = parse(b"<p>ok \xff\xfe fim</p>");
    assert!(t(&d)[0].starts_with("ok"));
}

#[test]
fn links_are_collected_and_unsafe_ones_are_ignored() {
    let d = parse(b"<p>ir <a href=\"/a?x=1&amp;y=2\">aqui</a> ou <a href='#topo'>topo</a>, <a href=\"javascript:alert(1)\">js</a>, <a href=mailto:a@b>m</a> e <a href=sem-aspas.html>sem</a></p>");
    assert_eq!(d.links, ["/a?x=1&y=2", "sem-aspas.html"]);
    let runs = &d.blocks[0].runs;
    let aqui = runs.iter().find(|r| r.text.contains("aqui")).unwrap();
    assert_eq!(aqui.link, 1);
    assert!(aqui.underline && aqui.color != 0);
    assert_eq!(runs.iter().find(|r| r.text.contains("sem")).unwrap().link, 2);
    assert!(runs.iter().filter(|r| r.text.contains("topo") || r.text.contains("js")).all(|r| r.link == 0));
    assert_eq!(d.blocks[0].text(), "ir aqui ou topo, js, m e sem");
}

#[test]
fn css_rules_by_tag_class_id_and_specificity_apply_with_inline_on_top() {
    let d = parse(b"<style>p{color:red} .b{color:#00f;font-weight:bold} #u{color:rgb(0,128,0)} p.b{background:#eee}</style>\
        <p>a</p><p class=b>b</p><p class=b id=u>c</p><p class=b style='color:blue;font-size:200%'>d</p>");
    let c = |i: usize| d.blocks[i].runs[0].clone();
    assert_eq!(c(0).color, 0xffff0000);
    assert_eq!(c(1).color, 0xff0000ff);
    assert!(c(1).bold);
    assert_eq!(d.blocks[1].bg, 0xffeeeeee);
    assert_eq!(c(2).color, 0xff008000, "#id vence .classe");
    assert_eq!(c(3).color, 0xff0000ff);
    assert_eq!(c(3).size, 200);
}

#[test]
fn css_is_inherited_hidden_content_disappears_and_unsupported_selectors_are_ignored() {
    let d = parse(b"<style>div span{color:red} @media (max-width:5px){p{color:red}} .x{display:none} a:hover{color:red}</style>\
        <div style='color:#123456'><span>filho</span> <b>neg</b></div><p class=x>sumiu</p><p style='visibility:hidden'>x</p><p hidden>y</p><p>fica</p>");
    assert_eq!(t(&d), ["filho neg", "fica"]);
    assert_eq!(d.blocks[0].runs[0].color, 0xffff0000, "'div span' (descendente) vale");
    assert_eq!(d.blocks[0].runs.last().unwrap().color, 0xff123456, "o resto herda");
    assert_eq!(d.blocks[1].runs[0].color, 0, "@media que não vale nesta largura é ignorado; a:hover também");
}

#[test]
fn combinators_attribute_selectors_and_media_queries_apply() {
    let d = parse(b"<style>\
        nav > a { color: red } .menu li a { font-weight: bold } ul.menu > li > a.on { color: #00ff00 }\
        [hidden], .js .no-js, input[type=search] { display: none } a[href^='https'] { text-decoration: none }\
        a[href$=\".pdf\"] { color: blue } [data-x~=b] { font-style: italic } [lang|=pt] { color: #111111 }\
        @media screen and (min-width: 768px) { .wide { color: #222222 } .narrow-only { display: none } }\
        @media (max-width: 600px) { .wide { color: red } } @media print { p { display: none } }\
        :root .r { color: #333333 } div + p { color: red } p:hover { color: red } p::before { color: red }\
        </style><body class=js>\
        <nav><a href=/a>1</a><span><a href=/b>2</a></span></nav>\
        <ul class=menu><li><a href=/c class=on>3</a></li><li><a href=/d>4</a></li></ul>\
        <p class=no-js>sem js</p><p><a href='https://x/y.pdf'>5</a></p>\
        <p data-x='a b c'>6</p><p lang=pt-BR>7</p><p class=wide>8</p><p class=narrow-only>9</p><p class=r>10</p><div>d</div><p>11</p>");
    let txt = t(&d);
    assert_eq!(txt, ["12", "3", "4", "5", "6", "7", "8", "10", "d", "11"]);
    let run = |b: usize, r: usize| d.blocks[b].runs[r].clone();
    assert_eq!(run(0, 0).color, 0xffff0000, "nav > a");
    assert_ne!(d.blocks[0].runs.last().unwrap().color, 0xffff0000, "a dentro de span não é filho direto de nav");
    assert_eq!((run(1, 0).color, run(1, 0).bold), (0xff00ff00, true));
    assert!(run(2, 0).bold && run(2, 0).color != 0xff00ff00);
    assert_eq!((run(3, 0).color, run(3, 0).underline), (0xff0000ff, false));
    assert!(run(4, 0).italic);
    assert_eq!(run(5, 0).color, 0xff111111);
    assert_eq!(run(6, 0).color, 0xff222222, "@media (min-width: 768px) vale na largura de 1024");
    assert_eq!(run(7, 0).color, 0xff333333);
    assert_ne!(run(9, 0).color, 0xffff0000, "irmão (+) e :hover são descartados");
}

#[test]
fn alignment_background_and_legacy_attributes_work() {
    let d = parse(b"<body bgcolor='#101010'><center><h2>t</h2></center><p align=right>r</p><div style='text-align:center;background-color:yellow'>c</div>\
        <font color=red>f</font></body>");
    assert_eq!(d.bg, 0xff101010);
    assert_eq!(d.blocks[0].align, Align::Center);
    assert_eq!(d.blocks[0].runs[0].size, 150);
    assert!(d.blocks[0].runs[0].bold);
    assert_eq!(d.blocks[1].align, Align::Right);
    assert_eq!((d.blocks[2].align, d.blocks[2].bg), (Align::Center, 0xffffff00));
    assert_eq!(d.blocks[3].runs[0].color, 0xffff0000);
}

#[test]
fn lists_are_numbered_nested_and_indented_and_pre_keeps_lines() {
    let d = parse(b"<ol start=3><li>a</li><li>b<ul><li>x</li></ul></li></ol><blockquote>cit</blockquote><pre>l1\n  l2\n\nl4</pre>");
    let b = &d.blocks;
    assert_eq!((b[0].marker.as_str(), b[0].indent), ("3.", 1));
    assert_eq!(b[1].marker, "4.");
    assert_eq!((b[2].marker.as_str(), b[2].indent, b[2].text().as_str()), ("•", 2, "x"));
    assert_eq!(b[3].kind, Kind::Quote);
    let pre: Vec<_> = b[4..].iter().map(|x| x.text()).collect();
    assert_eq!(pre, ["l1", "  l2", " ", "l4"]);
    assert!(b[4..].iter().all(|x| x.kind == Kind::Pre));
}

#[test]
fn images_become_alt_text_hr_and_table_rows_are_blocks() {
    let d = parse(b"<p>veja <img src=x.png alt='um gato'> e <img src=y.png></p><hr><table><tr><td>a</td><td>b</td></tr><tr><th>c</th><td>d</td></tr></table>");
    assert_eq!(d.blocks[0].text(), "veja [um gato] e [imagem]");
    assert_eq!(d.blocks[1].kind, Kind::Rule);
    assert_eq!(d.blocks[2].text(), "a  b");
    assert_eq!(d.blocks[3].text(), "c  d");
}

#[test]
fn bad_nesting_and_unquoted_or_odd_attributes_do_not_break_parsing() {
    let d = parse(b"<p>a<b>negrito<i>ambos</b>so italico?</i> fim<p>novo<div>div</p>x");
    assert!(d.blocks.len() >= 3);
    assert!(t(&d).iter().any(|s| s.contains("negrito")));
    let d = parse(b"<a href=x onclick=\"if(a>b){}\" title='a > b'>t</a><p title=\"1>2\">ok</p>");
    assert_eq!(t(&d), ["t", "ok"]);
    assert_eq!(parse_color("#abc"), Some(0xffaabbcc));
    assert_eq!(parse_color("rgb(10 20 30)"), Some(0xff0a141e));
    assert_eq!(parse_color("nada"), None);
    assert_eq!(parse_color("RED !important"), Some(0xffff0000));
}

#[test]
fn forms_collect_fields_hidden_values_and_submit_buttons() {
    let d = parse(b"<form action='/search' method=GET><input type=hidden name=hl value=pt-BR><input name=q size=30 placeholder='Buscar'>\
        <input type=submit name=btn value='Pesquisar'><button>Ir <b>ja</b></button><button type=button>js</button><input type=checkbox name=c><textarea>vaza?</textarea>\
        <select><option>opcao</option></select></form><p>depois</p>");
    assert_eq!(d.forms.len(), 1);
    assert_eq!((d.forms[0].action.as_str(), d.forms[0].get), ("/search", true));
    assert_eq!(d.forms[0].hidden, [("hl".into(), "pt-BR".into())]);
    assert_eq!(d.fields.len(), 4);
    assert_eq!((d.fields[3].kind, d.fields[3].value.as_str()), (FieldKind::Text, "vaza?"), "textarea vira campo de texto com o conteúdo");
    assert_eq!((d.fields[0].kind, d.fields[0].name.as_str(), d.fields[0].size, d.fields[0].placeholder.as_str()), (FieldKind::Text, "q", 30, "Buscar"));
    assert_eq!((d.fields[1].kind, d.fields[1].value.as_str(), d.fields[1].name.as_str()), (FieldKind::Submit, "Pesquisar", "btn"));
    assert_eq!(d.fields[2].value, "Ir ja", "texto do <button> vira o rotulo");
    assert!(d.fields.iter().all(|f| f.form == 1));
    let runs: Vec<_> = d.blocks[0].runs.iter().filter(|r| r.field != 0).map(|r| r.field).collect();
    assert_eq!(runs, [1, 2, 3, 4]);
    assert_eq!(d.blocks.last().unwrap().text(), "depois");
    assert!(!t(&d).iter().any(|s| s.contains("vaza") || s.contains("opcao") || s == "js"), "textarea/select/botao sem acao nao vazam como texto");
}

#[test]
fn fields_and_forms_of_a_scripted_page_carry_their_dom_node() {
    let d = parse(b"<form data-njs=7><input name=q data-njs=9><button type=button data-njs=11>Mais</button><input type=button value=Menos data-njs=12>\
        <input type=submit data-njs=13></form><button type=button>sem js</button>");
    assert_eq!(d.forms[0].node, 7);
    let f: Vec<_> = d.fields.iter().map(|f| (f.kind, f.value.as_str(), f.node)).collect();
    assert_eq!(f, [(FieldKind::Text, "", 9), (FieldKind::Button, "Mais", 11), (FieldKind::Button, "Menos", 12), (FieldKind::Submit, "Enviar", 13)]);
}

#[test]
fn post_forms_are_marked_and_fields_outside_forms_have_no_form() {
    let d = parse(b"<form method=post action=/x><input name=a></form><input name=solto><form><input name=b></form>");
    assert_eq!(d.forms.len(), 2);
    assert!(!d.forms[0].get && d.forms[1].get);
    assert_eq!(d.fields.iter().map(|f| f.form).collect::<Vec<_>>(), [1, 0, 2]);
    let many = "<input name=x>".repeat(MAX_FIELDS + 10);
    assert_eq!(parse(many.as_bytes()).fields.len(), MAX_FIELDS);
}

#[test]
fn images_with_a_source_become_references_and_others_stay_as_alt_text() {
    let d = parse(b"<p>a <img src='/f/x.png' alt='um gato' width=120 height='80px'> b <a href=/l><img src=y.jpg></a> <img src='data:image/png;base64,AAAA' alt=embutida> <img alt=semsrc></p>");
    assert_eq!(d.images.len(), 2);
    assert_eq!((d.images[0].src.as_str(), d.images[0].alt.as_str(), d.images[0].w, d.images[0].h), ("/f/x.png", "um gato", 120, 80));
    assert_eq!((d.images[1].src.as_str(), d.images[1].w), ("y.jpg", 0));
    let runs = &d.blocks[0].runs;
    let imgs: Vec<_> = runs.iter().filter(|r| r.image != 0).collect();
    assert_eq!(imgs.iter().map(|r| r.image).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(imgs[0].text, "[um gato]");
    assert_eq!(imgs[1].link, 1, "imagem dentro de link e clicavel");
    assert!(d.blocks[0].text().contains("[embutida]") && d.blocks[0].text().contains("[imagem]"));
    let many = "<img src=a.png>".repeat(MAX_IMAGES + 9);
    assert_eq!(parse(many.as_bytes()).images.len(), MAX_IMAGES);
}

#[test]
fn unterminated_css_block_ending_in_a_multibyte_char_does_not_abort() {
    // Achado por fuzzing: um `{` sem `}` no <style> seguido de texto com caractere de 2-4 bytes cortava o UTF-8 no meio
    // (panic = abort no userland: a GUI inteira morria ao abrir a pagina).
    for tail in ["é", "€", "😀", "\u{FFFD}", "aé"] {
        let html = std::format!("<html><head><style>p{{color:red}} .a{{font-size:2{tail}</style></head><body><p>ok</p></body></html>");
        let d = parse(html.as_bytes());
        assert!(d.blocks.iter().any(|b| b.text().contains("ok")), "{tail}");
    }
    let mut bytes = b"<style>.x{a:b".to_vec();
    bytes.extend_from_slice(&[0xB6, 0xB6, 0xB6]); // UTF-8 invalido vira U+FFFD (3 bytes)
    let _ = parse(&bytes);
}

#[test]
fn audio_and_video_become_player_links() {
    let d = parse(r#"<p>Ouça:</p><audio controls src="musica/faixa.ogg">Seu navegador não suporta áudio.</audio><p>fim</p>"#.as_bytes());
    assert_eq!(t(&d), ["Ouça:", "[Áudio: faixa.ogg — tocar]", "fim"], "o texto de reserva some; o áudio vira uma linha própria");
    let b = &d.blocks[1].runs[0];
    assert!(b.link > 0 && b.underline);
    assert_eq!(d.links[b.link as usize - 1], "musica/faixa.ogg");
    // <source>: o primeiro formato que tocamos ganha (Ogg Theora não toca; WebM/MKV sim desde a C3.104)
    let d = parse(br#"<audio controls><source src="a.ogv" type="video/ogg"><source src="a.webm" type="audio/webm"><source src="a.ogg" type="audio/ogg">reserva</audio>"#);
    assert_eq!(t(&d), ["[Áudio: a.webm — tocar]"]);
    assert_eq!(d.links, ["a.webm"]);
    // nenhum que tocamos: fica o primeiro (o arquivo ainda pode ser baixado)
    let d = parse(br#"<video><source src="x.ogv"></video>"#);
    assert_eq!(d.links, ["x.ogv"]);
    assert_eq!(t(&d), ["[Vídeo: x.ogv — baixar]"]);
    let d = parse(r#"<video src="/v/clipe.webm?x=1" poster="p.jpg">sem vídeo</video>"#.as_bytes());
    assert_eq!(t(&d), ["[Vídeo: clipe.webm — assistir]"]);
    let d = parse(br#"<video controls><source src="v.ogv" type="video/ogg"><source src="v.webm" type="video/webm; codecs=vp9"><source src="v.mp4" type="video/mp4"></video>"#);
    assert_eq!((t(&d), d.links.clone()), (alloc::vec!["[Vídeo: v.webm — assistir]".to_string()], alloc::vec!["v.webm".to_string()]), "WebM (VP9) toca no player");
    // sem endereço, dentro de algo escondido, ou com data: não vira nada
    assert!(parse(r#"<audio controls>só texto</audio>"#.as_bytes()).links.is_empty());
    assert!(parse(br#"<div style="display:none"><audio src="a.ogg"></audio></div>"#).links.is_empty());
    assert!(parse(br#"<audio src="data:audio/ogg;base64,AAAA"></audio>"#).links.is_empty());
    // sem fechamento: sai no fim do documento
    assert_eq!(parse(br#"<p>a</p><audio src="z.mp3">"#).links, ["z.mp3"]);
    assert!(media_playable("a.OGG", "") && media_playable("b.flac", "audio/flac") && media_playable("c.opus", "") && media_playable("e", "audio/ogg; codecs=opus") && media_playable("d", "audio/aac") && media_playable("f.m4a", "") && media_playable("g", "audio/mp4") && media_playable("h", "video/mp4") && media_playable("i.webm", "") && media_playable("j", "video/webm") && media_playable("k", "video/x-matroska") && media_playable("l.mkv", "") && !media_playable("m.ogv", "") && !media_playable("n", "video/ogg"));
}

/// Página do tamanho de um artigo longo (≈1,5 MB de HTML com milhares de links e regras de CSS): sai inteira, sem
/// "cortado", e o fim do texto aparece.
#[test]
fn a_long_article_is_parsed_whole_without_cut() {
    let mut page = String::from("<html><head><title>Artigo longo</title><style>");
    for i in 0..3000 { page.push_str(&alloc::format!(".c{i}{{color:#00{:04x}}} #i{i}{{font-weight:bold}}\n", i)); }
    page.push_str("</style></head><body>");
    for i in 0..6000 {
        page.push_str(&alloc::format!("<h2 id=i{i}>Seção {i}</h2><p class=\"c{} x\">Texto da seção {i} com <a href=\"/wiki/P{i}\">um link</a>, <b>negrito</b> e acentuação çãé. ", i % 3000));
        page.push_str(&"palavra ".repeat(20));
        page.push_str("</p><ul><li>item</li><li>outro <a href=/x>link</a></li></ul>");
    }
    page.push_str("<p>FIM DO ARTIGO</p></body></html>");
    assert!(page.len() > 1_400_000, "{}", page.len());
    let t0 = std::time::Instant::now();
    let d = parse(page.as_bytes());
    let ms = t0.elapsed().as_millis();
    std::println!("artigo de {} KB: {} blocos, {} links em {ms} ms", page.len() / 1024, d.blocks.len(), d.links.len());
    assert!(!d.cut);
    assert_eq!(d.links.len(), 12_000);
    assert_eq!(d.blocks.last().unwrap().text(), "FIM DO ARTIGO");
    assert!(ms < 3000, "lento demais: {ms} ms");
}

#[test]
fn css_box_model_parses_shorthands_sides_and_inline_overrides() {
    let d = parse(br#"<style>
        .card { margin: 10px 20px; padding: 4px 8px 6px; border: 2px solid #123456; width: 320px; height: 90px }
        #special { margin-left: 13px; padding-bottom: 9px; border-left-width: 5px }
    </style>
    <div class="card"><p id="special" style="margin-top:3px; padding-left:11px">caixa</p></div>"#);
    assert_eq!(d.blocks.len(), 1);
    assert_eq!(d.boxes.len(), 1);
    let b = d.boxes[0];
    // As regras da classe pertencem ao contêiner div; as regras do p especial vencem no bloco emitido.
    assert_eq!(b.margin, [3, 0, 0, 13]);
    assert_eq!(b.padding, [0, 0, 9, 11]);
    assert_eq!(b.border[3], 5);
}

#[test]
fn css_box_model_handles_shorthand_values_and_bounds() {
    let d = parse(b"<p style='margin:1px 2px 3px 4px;padding:5px;border:2px solid #123456;width:240px;height:80px'>x</p>");
    assert_eq!(d.boxes[0].margin, [1, 2, 3, 4]);
    assert_eq!(d.boxes[0].padding, [5; 4]);
    assert_eq!(d.boxes[0].border, [2; 4]);
    assert_eq!(d.boxes[0].border_color, 0xff123456);
    assert_eq!((d.boxes[0].width, d.boxes[0].height), (Some(240), Some(80)));
}


#[test]
fn css_display_overrides_html_default_and_relative_offsets_are_parsed() {
    let d = parse(br#"<style>.as-inline{display:inline}.as-block{display:block}.move{position:relative;left:7px;top:-3px}</style><p class="as-inline">um <span>dois</span></p><span class="as-block">bloco</span><div class="move">movido</div>"#);
    assert!(d.blocks.iter().any(|b| b.text().contains("um dois")), "display:inline mantém o conteúdo na mesma linha");
    assert_eq!(d.boxes.len(), d.blocks.len());
    let moved = d.blocks.iter().position(|b| b.text().contains("movido")).unwrap();
    assert_eq!(d.boxes[moved].position, Position::Relative);
    assert_eq!(d.boxes[moved].offset, [7, -3]);
    let block = d.blocks.iter().position(|b| b.text().contains("bloco")).unwrap();
    assert_eq!(d.boxes[block].display, Some(Display::Block));
}

#[test]
fn css_flex_container_parses_and_propagates_layout_metadata() {
    let d = parse(br#"<style>.row{display:flex;flex-direction:row;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:12px}</style><div class="row"><p>um</p><p>dois</p></div>"#);
    assert!(d.boxes.iter().any(|b| b.flex == Some(FlexStyle {
        direction: FlexDirection::Row,
        justify: FlexJustify::SpaceBetween,
        align: FlexAlign::Center,
        wrap: true,
        gap: 12,
    })));
}

#[test]
fn css_flex_column_and_alignment_values_are_parsed() {
    let d = parse(br#"<div style="display:flex;flex-direction:column;justify-content:center;align-items:flex-end;gap:8px"><p>item</p></div>"#);
    assert!(d.boxes.iter().any(|b| b.flex.is_some_and(|f| f.direction == FlexDirection::Column && f.justify == FlexJustify::Center && f.align == FlexAlign::End && f.gap == 8)));
}


#[test]
fn css_flex_children_receive_container_group_ids() {
    let d = parse(b"<div style='display:flex;gap:10px'><p>um</p><p>dois</p></div><div style='display:flex'><p>tres</p></div>");
    let groups: Vec<u16> = d.boxes.iter().map(|b| b.flex_group).filter(|g| *g != 0).collect();
    assert!(groups.len() >= 3);
    assert_eq!(groups[0], groups[1]);
    assert_ne!(groups[1], groups[2]);
}
