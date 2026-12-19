//! Enxugador de HTML em fluxo: o `net-svc` passa o corpo de uma página por aqui enquanto baixa, pedaço a pedaço, e só
//! grava no disco o que o navegador usa.
//!
//! Sites modernos mandam centenas de KB (às vezes MB) de JavaScript, SVG e comentários dentro do HTML. O parser
//! (`html::parse`) já pula tudo isso, então tirar antes não muda a página mostrada — só deixa o arquivo pequeno e a
//! leitura rápida. É isso que permite baixar a página INTEIRA, sem o antigo corte de 96 KiB.
//!
//! O que sai:
//! * o código de `<script>` que não é JavaScript (JSON, modelos; C31: módulos ficam, o motor já os roda) e o que passar de
//!   `MAX_JS` no total (o script inteiro sai, nunca pela metade) — o resto fica para o motor de JavaScript;
//! * elementos inteiros `<noscript>`, `<template>`, `<svg>`, `<iframe>`, `<object>`, `<canvas>` (o parser os
//!   pula até o `</nome` correspondente; aqui também, com a mesma regra);
//! * comentários `<!-- … -->`;
//! * CSS de `<style>` depois de `MAX_CSS` bytes no total (o parser só guarda as primeiras regras de qualquer forma).
//!
//! Funciona com o corpo cortado em qualquer ponto (uma tag pode começar num pedaço e terminar no seguinte).
use alloc::vec::Vec;

/// CSS total mantido de todas as `<style>` da página.
pub const MAX_CSS: usize = 512 * 1024;
/// Mesmo teto de comprimento de tag do parser.
const MAX_TAG: usize = 4000;
/// JavaScript embutido mantido (todas as `<script>` somadas).
pub const MAX_JS: usize = 1024 * 1024;
const DROP: [&[u8]; 6] = [b"noscript", b"template", b"svg", b"iframe", b"object", b"canvas"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum St {
    Text,
    /// Logo depois de `<`: ainda decidindo (comentário? nome de tag?). Os bytes ficam em `buf`.
    Open,
    /// Dentro de uma tag que fica: copia até o `>` fora de aspas.
    /// `raw`: 0 = nada, 1 = abre `<style>`, 2 = abre `<script>` (a tag é guardada em `tag` para ler o `type`).
    Tag { quote: u8, len: usize, raw: u8 },
    /// `<!…>` / `<?…>`: copia até o `>`.
    Decl,
    /// Comentário: descarta até `-->`. `dashes` = hífens seguidos vistos.
    Comment { dashes: u8 },
    /// Elemento descartado: procura `</nome` (`k` = quanto já casou de `pat`).
    Drop { k: usize },
    /// Fim de um elemento descartado: descarta até o `>`.
    SkipGt,
    /// Conteúdo de `<style>`: copia (até o orçamento) e procura `</style`.
    Css { k: usize },
    /// Código de `<script>`: retido em `js` até `</script` (sai inteiro se couber e `keep`).
    Js { k: usize, keep: bool },
}

pub struct Slim { st: St, buf: Vec<u8>, pat: Vec<u8>, css_left: usize, dropped: usize, js_left: usize, tag: Vec<u8>, js: Vec<u8> }

impl Default for Slim { fn default() -> Self { Self::new() } }

impl Slim {
    pub fn new() -> Slim { Slim { st: St::Text, buf: Vec::new(), pat: Vec::new(), css_left: MAX_CSS, dropped: 0, js_left: MAX_JS, tag: Vec::new(), js: Vec::new() } }
    /// Bytes descartados até agora (para o registro do `net-svc`).
    pub fn dropped(&self) -> usize { self.dropped }

    /// Processa mais um pedaço do corpo; o que deve ser gravado vai para o fim de `out`.
    pub fn feed(&mut self, inp: &[u8], out: &mut Vec<u8>) {
        for &c in inp { self.byte(c, out); }
    }

    /// Fim do corpo: devolve o que ficou pendente (um `<…` incompleto é texto para o parser).
    pub fn finish(&mut self, out: &mut Vec<u8>) {
        match self.st {
            St::Open => out.extend_from_slice(&self.buf),
            St::Css { .. } => { let held = core::mem::take(&mut self.buf); for h in held { self.css_out(h, out); } }
            // script sem `</script>`: o parser descarta o resto; aqui também
            St::Js { .. } => { self.dropped += self.js.len(); self.js.clear(); }
            _ => {}
        }
        self.buf.clear();
        self.st = St::Text;
    }

    fn byte(&mut self, c: u8, out: &mut Vec<u8>) {
        match self.st {
            St::Text => {
                if c == b'<' { self.buf.clear(); self.buf.push(c); self.st = St::Open; } else { out.push(c); }
            }
            St::Open => self.open(c, out),
            St::Tag { quote, len, raw } => {
                out.push(c);
                if raw == 2 { self.tag.push(c); }
                let len = len + 1;
                if quote != 0 {
                    self.st = St::Tag { quote: if c == quote { 0 } else { quote }, len, raw };
                } else if c == b'>' || len >= MAX_TAG {
                    self.end_tag(raw);
                } else {
                    self.st = St::Tag { quote: if c == b'"' || c == b'\'' { c } else { 0 }, len, raw };
                }
            }
            St::Js { k, keep } => {
                let nk = step(b"</script", k, c);
                self.js.push(c);
                let keep = keep && self.js.len() <= self.js_left + 8;
                if !keep && !self.js.is_empty() && nk == 0 { self.dropped += self.js.len(); self.js.clear(); }
                if nk == 8 {
                    let code_len = self.js.len() - 8;
                    if keep { out.extend_from_slice(&self.js[..code_len]); self.js_left -= code_len; } else { self.dropped += code_len; }
                    out.extend_from_slice(&self.js[code_len..]);
                    self.js.clear();
                    self.st = St::Tag { quote: 0, len: 8, raw: 0 };
                } else {
                    self.st = St::Js { k: nk, keep };
                }
            }
            St::Decl => { out.push(c); if c == b'>' { self.st = St::Text; } }
            St::Comment { dashes } => {
                self.dropped += 1;
                if c == b'>' && dashes >= 2 { self.st = St::Text; }
                else { self.st = St::Comment { dashes: if c == b'-' { dashes.saturating_add(1) } else { 0 } }; }
            }
            St::Drop { k } => {
                self.dropped += 1;
                let k = step(&self.pat, k, c);
                // o parser termina o elemento no primeiro '>' depois de "</nome"
                self.st = if k == self.pat.len() { St::SkipGt } else { St::Drop { k } };
            }
            St::SkipGt => { self.dropped += 1; if c == b'>' { self.st = St::Text; } }
            St::Css { k } => {
                let nk = step(b"</style", k, c);
                if nk == 7 {
                    self.buf.clear();
                    out.extend_from_slice(b"</style");
                    self.st = St::Tag { quote: 0, len: 7, raw: 0 };
                    return;
                }
                if nk == k + 1 { self.buf.push(c); self.st = St::Css { k: nk }; return; }
                // o que estava retido não era "</style": é CSS
                let held = core::mem::take(&mut self.buf);
                for &h in &held { self.css_out(h, out); }
                if nk == 1 { self.buf.push(c); } else { self.css_out(c, out); }
                self.st = St::Css { k: nk };
            }
        }
    }

    fn open(&mut self, c: u8, out: &mut Vec<u8>) {
        self.buf.push(c);
        let n = self.buf.len();
        // comentário: precisa de "<!--" inteiro para decidir
        if b"<!--".starts_with(&self.buf) {
            if n == 4 { self.dropped += 4; self.buf.clear(); self.st = St::Comment { dashes: 0 }; }
            return;
        }
        match self.buf[1] {
            b'!' | b'?' => {
                out.extend_from_slice(&self.buf);
                self.buf.clear();
                self.st = if c == b'>' && n > 2 { St::Text } else { St::Decl };
            }
            b'/' => { out.extend_from_slice(&self.buf); self.buf.clear(); self.st = St::Tag { quote: 0, len: 1, raw: 0 }; }
            a if a.is_ascii_alphabetic() => {
                if c.is_ascii_alphanumeric() && n < 12 { return; } // ainda no nome
                let end = if c.is_ascii_alphanumeric() { n } else { n - 1 };
                let name: Vec<u8> = self.buf[1..end].iter().map(u8::to_ascii_lowercase).collect();
                if !c.is_ascii_alphanumeric() && DROP.contains(&name.as_slice()) {
                    self.dropped += n;
                    self.pat.clear();
                    self.pat.extend_from_slice(b"</");
                    self.pat.extend_from_slice(&name);
                    self.buf.clear();
                    self.st = St::Drop { k: 0 };
                    return;
                }
                let raw = if c.is_ascii_alphanumeric() { 0 } else if name == b"style" { 1 } else if name == b"script" { 2 } else { 0 };
                out.extend_from_slice(&self.buf);
                if raw == 2 { self.tag.clear(); self.tag.extend_from_slice(&self.buf); }
                self.buf.clear();
                let len = n - 1;
                // o byte que terminou o nome pode já ser o '>' ou abrir aspas
                if c == b'>' { self.end_tag(raw); }
                else { self.st = St::Tag { quote: if c == b'"' || c == b'\'' { c } else { 0 }, len, raw }; }
            }
            _ => {
                // "<" seguido de outra coisa: é texto; o byte atual é processado de novo (pode ser outro '<')
                out.push(b'<');
                self.buf.clear();
                self.st = St::Text;
                self.byte(c, out);
            }
        }
    }

    fn end_tag(&mut self, raw: u8) {
        self.st = match raw {
            1 => St::Css { k: 0 },
            2 => { self.js.clear(); St::Js { k: 0, keep: classic_js(&self.tag) && self.js_left > 0 } }
            _ => St::Text,
        };
    }

    fn css_out(&mut self, c: u8, out: &mut Vec<u8>) {
        if self.css_left > 0 { out.push(c); self.css_left -= 1; } else { self.dropped += 1; }
    }
}

/// A tag `<script …>` é de JavaScript (sem `type`, um tipo JavaScript ou, desde a C31, `type="module"`)?
fn classic_js(tag: &[u8]) -> bool {
    let t: Vec<u8> = tag.iter().map(u8::to_ascii_lowercase).collect();
    let Some(p) = t.windows(5).position(|w| w == b"type=") else { return true };
    // "type=" tem de ser um atributo (precedido de espaço), não parte de outro nome ("data-type=")
    if p == 0 || !t[p - 1].is_ascii_whitespace() { return t.windows(6).position(|w| w == b" type=").map_or(true, |q| classic_js(&tag[q..])); }
    let v = &t[p + 5..];
    let v: Vec<u8> = match v.first() {
        Some(&q) if q == b'"' || q == b'\'' => v[1..].iter().take_while(|c| **c != q).copied().collect(),
        _ => v.iter().take_while(|c| !c.is_ascii_whitespace() && **c != b'>').copied().collect(),
    };
    let v = core::str::from_utf8(&v).unwrap_or("").trim();
    matches!(v, "" | "module" | "text/javascript" | "application/javascript" | "application/x-javascript" | "text/ecmascript" | "application/ecmascript" | "text/jscript")
}

/// Avança a procura de `pat` (que começa com '<', único no padrão) com o byte `c` (comparação sem caixa).
fn step(pat: &[u8], k: usize, c: u8) -> usize {
    let c = c.to_ascii_lowercase();
    if c == pat[k] { k + 1 } else if c == b'<' { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html;
    use alloc::string::String;

    fn slim_all(src: &[u8], chunk: usize) -> Vec<u8> {
        let mut s = Slim::new();
        let mut out = Vec::new();
        for p in src.chunks(chunk.max(1)) { s.feed(p, &mut out); }
        s.finish(&mut out);
        out
    }

    const PAGE: &str = r##"<!DOCTYPE html><html><head><title>Teste &amp; título</title>
<style>p.x{color:red} .esc{display:none}</style>
<script>var a = "<p>não aparece</p>"; if (a < b && c > d) { document.write('</scrip' + 't>'); }</script>
<script type="module" src="x.js"></script>
<!-- comentário com <p>texto</p> e -- hífens -->
<SCRIPT>alert(1)</SCRIPT >
</head><body bgcolor="#eeeeee">
<h1 class="x">Olá, mundo</h1><p class=x>Parágrafo <b>forte</b> <a href="/a?x=1&amp;y=2">link</a></p>
<svg viewBox="0 0 10 10"><path d="M0 0L10 10"/><text>svg</text></svg>
<p title="a > b">aspas com &gt; dentro</p><div class="esc">escondido</div>
<noscript><p>Ative o JavaScript</p></noscript>
<iframe src="x"></iframe><template><p>t</p></template>
<ul><li>um</li><li>dois</li></ul><pre>  linha 1
  linha 2</pre>
<p>a<b<c &lt; 3 <> fim</p><form action="/s"><input name=q><input type=submit value=Ir></form>
<!----><!--->ainda comentário--><p>depois</p>
<img src="i.png" alt="foto"><video src="v.mp4"></video>
</body></html>"##;

    #[test]
    fn slimmed_page_parses_exactly_like_the_original_for_any_chunking() {
        let full = html::parse(PAGE.as_bytes());
        let one = slim_all(PAGE.as_bytes(), usize::MAX);
        assert!(one.len() < PAGE.len());
        let s = String::from_utf8(one.clone()).unwrap();
        for gone in ["comentário com", "<path", "Ative o JavaScript", "<iframe", "<template"] { assert!(!s.contains(gone), "{gone}: {s}"); }
        // JavaScript clássico fica para o motor de scripts
        for kept in ["<SCRIPT>alert(1)</SCRIPT >", "var a = \"<p>não aparece</p>\"", "document.write('</scrip' + 't>')", "<script type=\"module\" src=\"x.js\"></script>"] { assert!(s.contains(kept), "{kept}: {s}"); }
        assert_eq!(html::parse(&one), full);
        for ch in [1, 2, 3, 5, 7, 16, 64, 333] { assert_eq!(slim_all(PAGE.as_bytes(), ch), one, "pedaços de {ch}"); }
        assert_eq!(full.title, "Teste & título");
        assert!(full.blocks.iter().any(|b| b.text().contains("depois")));
    }

    #[test]
    fn huge_scripts_and_css_shrink_and_an_unclosed_script_drops_the_rest_like_the_parser() {
        let mut page = String::from("<html><head><style>");
        for i in 0..40_000 { page.push_str(&alloc::format!(".c{i}{{color:#123456}}\n")); }
        page.push_str("</style><script>");
        for _ in 0..300_000 { page.push_str("x=1;"); }
        page.push_str("</script></head><body><p class=c1>fica</p></body></html>");
        let out = slim_all(page.as_bytes(), 4096);
        assert!(out.len() < MAX_CSS + 200, "{}", out.len());
        let d = html::parse(&out);
        assert_eq!(d.blocks.iter().map(|b| b.text()).collect::<Vec<_>>(), ["fica"]);
        assert_eq!(d.blocks[0].runs[0].color, 0xff12_3456, "regra do começo do CSS continua valendo");
        let cut = b"<p>a</p><script>var x = 1; <p>nunca</p>";
        assert_eq!(html::parse(&slim_all(cut, 3)), html::parse(cut));
        // "<" solto no fim do corpo continua texto
        assert_eq!(slim_all(b"1 <", 1), b"1 <");
        assert_eq!(slim_all(b"<scriptx>a</scriptx>", 2), b"<scriptx>a</scriptx>", "nome maior não é script");
        // script grande demais sai inteiro (nunca pela metade); os pequenos depois dele ainda cabem
        assert!(!out.windows(4).any(|w| w == b"x=1;"));
        let mut two = String::from("<script>");
        for _ in 0..300_000 { two.push_str("y=2;"); }
        two.push_str("</script><script>ok()</script><script type='application/ld+json'>{\"a\":1}</script><script data-type=x>z()</script>");
        for ch in [1, 7, 4096] {
            let o = slim_all(two.as_bytes(), ch);
            assert_eq!(o, b"<script></script><script>ok()</script><script type='application/ld+json'></script><script data-type=x>z()</script>", "pedaços de {ch}");
        }
    }

    #[test]
    fn existing_parser_test_pages_are_unchanged_by_slimming() {
        let pages: [&[u8]; 6] = [
            b"<p>a<script>b</script>c</p><style>p{color:blue}</style><!-- x -->",
            b"<div style='color:#f00'>x<i>y</i></div><table><tr><td>1<td>2</table>",
            b"<p>x <!-- a <script> b --> y</p>",
            b"<style>/* <script> */ p{font-weight:bold}</style><p>z</p>",
            b"<a href='/x'>a</a><noscript>n</noscript><object data=x>o</object>t",
            b"<p>&lt;script&gt; literal</p><canvas>c</canvas><select><option>s</select>",
        ];
        for p in pages { assert_eq!(html::parse(&slim_all(p, 1)), html::parse(p), "{}", String::from_utf8_lossy(p)); }
    }
    /// C31: módulos ES embutidos agora rodam no motor: o código deles fica na página.
    #[test]
    fn c31_modulo_embutido_fica() {
        let p = b"<p>a</p><script type=module>import { f } from './f.js'; f();</script><script type='application/ld+json'>{}</script>";
        assert_eq!(slim_all(p, 7), b"<p>a</p><script type=module>import { f } from './f.js'; f();</script><script type='application/ld+json'></script>");
    }
}
