//! Entrada hostil: nada de pânico, laço infinito nem árvore quebrada (pai e filhos sempre de acordo).
use html5::{parse_document, parse_fragment, Options, Tree};

const PECAS: &[&str] = &["<", ">", "</", "/>", "<!--", "-->", "<!DOCTYPE html>", "<![CDATA[", "]]>", "&amp", "&#x", "&", ";", "=", "\"", "'", " ", "\n", "\0",
    "table", "tr", "td", "th", "tbody", "caption", "col", "select", "option", "optgroup", "p", "div", "a", "b", "i", "nobr", "font", "svg", "math", "mi",
    "foreignObject", "annotation-xml", "template", "frameset", "frame", "body", "html", "head", "script", "style", "textarea", "title", "plaintext", "li", "ul",
    "dd", "dt", "form", "button", "marquee", "object", "ruby", "rt", "image", "input", "hr", "br", "noscript", "x", "é", "\u{1F600}"];

fn coerente(t: &Tree) {
    for (i, n) in t.nodes.iter().enumerate() {
        for &c in &n.children { assert_eq!(t.nodes[c].parent, Some(i), "filho {} não aponta para o pai {}", c, i); }
        if let Some(p) = n.parent { assert!(t.nodes[p].children.contains(&i), "nó {} fora da lista do pai {}", i, p); }
    }
}

#[test]
fn entrada_aleatoria_nao_quebra() {
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    for caso in 0..4000 {
        let mut doc = String::new();
        let n = 5 + (caso % 120);
        for _ in 0..n {
            s ^= s << 13; s ^= s >> 7; s ^= s << 17;
            doc.push_str(PECAS[(s % PECAS.len() as u64) as usize]);
        }
        let o = Options { scripting: caso % 3 != 0 };
        coerente(&parse_document(&doc, o));
        coerente(&parse_fragment(&doc, ["div", "table", "select", "tr", "template", "svg svg", "math math", "textarea"][caso % 8], o));
    }
}

#[test]
fn pagina_grande_em_tempo_linear() {
    let mut doc = String::from("<!DOCTYPE html><html><head><title>t</title></head><body>");
    for i in 0..40_000 { doc.push_str(&format!("<div class=c{}><p>linha <b>{}</b> <a href=/x{}>ligação</a><table><tr><td>{}</td></tr></table></div>", i % 7, i, i, i)); }
    let t0 = std::time::Instant::now();
    let t = parse_document(&doc, Options::default());
    let ms = t0.elapsed().as_millis();
    eprintln!("{} bytes → {} nós em {} ms", doc.len(), t.nodes.len(), ms);
    assert!(t.nodes.len() > 300_000);
    assert!(ms < 3000, "lento demais: {} ms", ms);
}

#[test]
fn formatacao_mal_aninhada_em_massa_nao_explode() {
    // o caso clássico de explosão quadrática: milhares de <b> sem fechar e um </p> no meio
    let mut doc = String::new();
    for _ in 0..5000 { doc.push_str("<b><i><p>x</b>y</i>"); }
    let t0 = std::time::Instant::now();
    let t = parse_document(&doc, Options::default());
    coerente(&t);
    assert!(t0.elapsed().as_millis() < 5000, "{} ms", t0.elapsed().as_millis());
}
