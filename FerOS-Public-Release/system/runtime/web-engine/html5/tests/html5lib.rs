//! Régua do analisador: a suíte `tree-construction` do html5lib (vendida em `tests/dados`, licença MIT).
//! Roda com scripts ligados (como o Fer) e os casos `#script-off` com eles desligados. Mostra a taxa de acerto por arquivo e
//! falha se cair abaixo do piso registrado em `PISO`.
use std::fs;

/// Piso de acerto (por cento): sobe a cada etapa, nunca desce.
const PISO: f64 = 100.0;

struct Caso { data: String, fragment: Option<String>, doc: String, script_off: bool }

fn casos(texto: &str) -> Vec<Caso> {
    let mut out = Vec::new();
    for bloco in texto.split("\n\n#data\n").enumerate().map(|(i, b)| if i == 0 { b.trim_start_matches("#data\n").to_string() } else { b.to_string() }) {
        let mut data = String::new();
        let mut doc = String::new();
        let mut frag = None;
        let mut sec = "data";
        let mut off = false;
        for linha in bloco.split('\n') {
            if linha.starts_with('#') && matches!(linha, "#errors" | "#new-errors" | "#document" | "#document-fragment" | "#script-off" | "#script-on") {
                sec = linha;
                if linha == "#script-off" { off = true; }
                continue;
            }
            match sec {
                "data" => { data.push_str(linha); data.push('\n'); }
                "#document" => { doc.push_str(linha); doc.push('\n'); }
                "#document-fragment" => frag = Some(linha.to_string()),
                _ => {}
            }
        }
        data.pop();
        while doc.ends_with("\n\n") { doc.pop(); }
        if !doc.ends_with('\n') { doc.push('\n'); }
        out.push(Caso { data, fragment: frag, doc, script_off: off });
    }
    out
}

#[test]
fn suite_html5lib() {
    let mut arquivos: Vec<_> = fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/dados")).unwrap()
        .filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "dat")).collect();
    arquivos.sort();
    let (mut ok, mut total, mut pulados) = (0usize, 0usize, 0usize);
    let mostrar = std::env::var("HTML5_FALHAS").ok();
    for a in &arquivos {
        let texto = fs::read_to_string(a).unwrap();
        let (mut aok, mut at) = (0, 0);
        for c in casos(&texto) {
            if c.script_off { pulados += 1; }
            let o = html5::Options { scripting: !c.script_off };
            let arvore = std::panic::catch_unwind(|| match &c.fragment {
                Some(ctx) => html5::parse_fragment(&c.data, ctx, o),
                None => html5::parse_document(&c.data, o),
            });
            let saida = match arvore { Ok(t) => t.dump(0), Err(_) => String::from("<PÂNICO>\n") };
            at += 1;
            if saida == c.doc { aok += 1; } else if let Some(f) = &mostrar {
                if a.to_string_lossy().contains(f.as_str()) {
                    eprintln!("── {}\n{}\n── esperado\n{}── obtido\n{}", a.display(), c.data, c.doc, saida);
                }
            }
        }
        eprintln!("{:<40} {:>4}/{:<4}", a.file_name().unwrap().to_string_lossy(), aok, at);
        ok += aok; total += at;
    }
    let taxa = ok as f64 * 100.0 / total as f64;
    eprintln!("html5lib tree-construction: {}/{} ({:.2}%), {} deles com scripts desligados", ok, total, taxa, pulados);
    assert!(taxa >= PISO, "acerto {:.2}% abaixo do piso {}%", taxa, PISO);
}
