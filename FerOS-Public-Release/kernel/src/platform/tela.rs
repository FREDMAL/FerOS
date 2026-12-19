//! C27.4: o kernel fala pela **tela**, para os aparelhos sem porta serial (o Surface Go).
//!
//! Antes, qualquer parada do kernel (pânico, exceção, autoteste reprovado) só era contada no serial. No Surface a pessoa
//! via o quadro da animação parado em "0%" para sempre, sem nenhuma pista. Agora:
//! - cada etapa do boot escreve uma linha pequena e apagada no canto de baixo (`stage`): se o boot parar, a tela diz onde.
//!   A interface cobre a linha no primeiro quadro dela;
//! - uma parada de verdade (`fatal`) mostra o motivo e as últimas linhas do registro do kernel.
//!
//! A parte pura (fonte, anel do registro, quebra de linha) é testada no host; a de hardware fica em `hw`.

pub const ADVANCE: usize = 6;
pub const LINE: usize = 10;

/// Fonte 5x7 (a de `fer-window`, mais os sinais que o registro do kernel usa). Minúsculas viram maiúsculas.
pub const fn glyph(c: u8) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        b'A' => [14, 17, 17, 31, 17, 17, 17], b'B' => [30, 17, 17, 30, 17, 17, 30], b'C' => [14, 17, 16, 16, 16, 17, 14],
        b'D' => [30, 17, 17, 17, 17, 17, 30], b'E' => [31, 16, 16, 30, 16, 16, 31], b'F' => [31, 16, 16, 30, 16, 16, 16],
        b'G' => [14, 17, 16, 23, 17, 17, 15], b'H' => [17, 17, 17, 31, 17, 17, 17], b'I' => [14, 4, 4, 4, 4, 4, 14],
        b'J' => [7, 2, 2, 2, 18, 18, 12], b'K' => [17, 18, 20, 24, 20, 18, 17], b'L' => [16, 16, 16, 16, 16, 16, 31],
        b'M' => [17, 27, 21, 21, 17, 17, 17], b'N' => [17, 25, 21, 19, 17, 17, 17], b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16], b'Q' => [14, 17, 17, 17, 21, 18, 13], b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30], b'T' => [31, 4, 4, 4, 4, 4, 4], b'U' => [17, 17, 17, 17, 17, 17, 14],
        b'V' => [17, 17, 17, 17, 17, 10, 4], b'W' => [17, 17, 17, 21, 21, 21, 10], b'X' => [17, 17, 10, 4, 10, 17, 17],
        b'Y' => [17, 17, 10, 4, 4, 4, 4], b'Z' => [31, 1, 2, 4, 8, 16, 31],
        b'0' => [14, 17, 19, 21, 25, 17, 14], b'1' => [4, 12, 4, 4, 4, 4, 14], b'2' => [14, 17, 1, 2, 4, 8, 31],
        b'3' => [30, 1, 1, 14, 1, 1, 30], b'4' => [2, 6, 10, 18, 31, 2, 2], b'5' => [31, 16, 16, 30, 1, 1, 30],
        b'6' => [14, 16, 16, 30, 17, 17, 14], b'7' => [31, 1, 2, 4, 8, 8, 8], b'8' => [14, 17, 17, 14, 17, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 1, 14], b':' => [0, 4, 4, 0, 4, 4, 0], b'.' => [0, 0, 0, 0, 0, 12, 12],
        b',' => [0, 0, 0, 0, 12, 4, 8], b'!' => [4, 4, 4, 4, 4, 0, 4], b'-' => [0, 0, 0, 31, 0, 0, 0],
        b'+' => [0, 4, 4, 31, 4, 4, 0], b'/' => [1, 2, 2, 4, 8, 8, 16], b'(' => [2, 4, 8, 8, 8, 4, 2],
        b')' => [8, 4, 2, 2, 2, 4, 8], b'=' => [0, 0, 31, 0, 31, 0, 0], b'%' => [24, 25, 2, 4, 8, 19, 3],
        b'|' => [4, 4, 4, 4, 4, 4, 4], b' ' => [0; 7],
        b'[' => [14, 8, 8, 8, 8, 8, 14], b']' => [14, 2, 2, 2, 2, 2, 14], b'_' => [0, 0, 0, 0, 0, 0, 31],
        b'#' => [10, 10, 31, 10, 31, 10, 10], b'\'' | b'`' => [4, 4, 8, 0, 0, 0, 0], b'"' => [10, 10, 0, 0, 0, 0, 0],
        b'<' => [2, 4, 8, 16, 8, 4, 2], b'>' => [8, 4, 2, 1, 2, 4, 8], b'*' => [0, 21, 14, 31, 14, 21, 0],
        b';' => [0, 4, 4, 0, 4, 4, 8], b'@' => [14, 17, 23, 21, 23, 16, 14], b'&' => [12, 18, 20, 8, 21, 18, 13],
        b'{' => [6, 4, 4, 8, 4, 4, 6], b'}' => [12, 4, 4, 2, 4, 4, 12], b'~' => [0, 0, 8, 21, 2, 0, 0],
        b'\\' => [16, 8, 8, 4, 2, 2, 1],
        _ => [14, 17, 1, 2, 4, 0, 4],
    }
}

/// Uma letra do texto em UTF-8 -> a da fonte: acentos do português viram a letra base. Devolve quantos bytes andou.
pub fn fold(b: &[u8]) -> (u8, usize) {
    if b.is_empty() { return (b' ', 1); }
    if b[0] < 0x80 { return (b[0], 1); }
    let len = match b[0] { 0xC0..=0xDF => 2, 0xE0..=0xEF => 3, 0xF0..=0xF7 => 4, _ => return (b'?', 1) };
    if len == 2 && b[0] == 0xC3 && b.len() >= 2 {
        // U+00C0..U+00FF; minúsculas 0xA0.. caem na mesma tabela das maiúsculas
        let c = match (b[1] & 0x3F) & 0x1F { 0..=5 => b'A', 7 => b'C', 8..=11 => b'E', 12..=15 => b'I', 17 => b'N', 18..=22 => b'O', 25..=28 => b'U', _ => b'?' };
        return (c, 2);
    }
    (if len == 3 { b'-' } else { b'?' }, len.min(b.len()))
}

/// As últimas linhas do registro do kernel (o mesmo texto do serial), para a tela de parada.
pub struct LogRing<const N: usize> { buf: [u8; N], head: usize, len: usize }
impl<const N: usize> LogRing<N> {
    pub const fn new() -> Self { Self { buf: [0; N], head: 0, len: 0 } }
    pub fn push(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if b == b'\r' { continue; }
            self.buf[self.head] = b;
            self.head = (self.head + 1) % N;
            self.len = (self.len + 1).min(N);
        }
    }
    pub fn len(&self) -> usize { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }
    /// O byte `i` a partir do mais velho que ainda está guardado.
    pub fn get(&self, i: usize) -> u8 { self.buf[(self.head + N - self.len + i) % N] }
    /// Onde começar (índice de `get`) para que o resto caiba em `rows` linhas de `cols` letras.
    pub fn tail_start(&self, cols: usize, rows: usize) -> usize {
        if cols == 0 || rows == 0 { return self.len; }
        let mut end = self.len;
        while end > 0 && self.get(end - 1) == b'\n' { end -= 1; }
        let (mut start, mut left) = (end, rows);
        while start > 0 {
            // a linha lógica que termina em `start`
            let mut a = start;
            while a > 0 && self.get(a - 1) != b'\n' { a -= 1; }
            let need = (start - a).div_ceil(cols).max(1);
            if need > left {
                // não cabe inteira: só o fim dela, se ainda não há nada na tela
                return if start == end { start - left * cols } else { start + 1 };
            }
            left -= need;
            if a == 0 { return 0; }
            start = a - 1;
            if left == 0 { return a; }
        }
        0
    }
}

/// Escala da letra para a largura da tela (1800 -> 2; 1024 -> 1).
pub const fn scale_for(width: u32) -> usize { let s = width as usize / 900; if s < 1 { 1 } else if s > 4 { 4 } else { s } }

#[cfg(target_os = "none")]
pub use hw::*;

#[cfg(target_os = "none")]
mod hw {
    use super::*;
    use crate::boot::mbinfo::FbInfo;
    use crate::runtime::Global;

    static LOG: Global<LogRing<8192>> = Global::new(LogRing::new());
    /// O framebuffer já mapeado no kernel (`attach`); `None` antes disso ou sem tela.
    static SCREEN: Global<Option<FbInfo>> = Global::new(None);

    /// Guarda o texto do registro. Chamado pelo serial, com a trava dele na mão.
    pub fn log(bytes: &[u8]) { unsafe { LOG.get() }.push(bytes); }

    /// O framebuffer está mapeado no kernel: dá para escrever nele.
    pub unsafe fn attach(fb: FbInfo) { unsafe { *SCREEN.get() = Some(fb); } }

    unsafe fn rect(fb: &FbInfo, x0: usize, y0: usize, w: usize, h: usize, v: u32) { unsafe {
        for y in y0..(y0 + h).min(fb.height as usize) {
            let row = (fb.addr as *mut u8).add(y * fb.pitch as usize) as *mut u32;
            for x in x0..(x0 + w).min(fb.width as usize) { core::ptr::write_volatile(row.add(x), v); }
        }
    }}
    unsafe fn letter(fb: &FbInfo, x: usize, y: usize, s: usize, c: u8, v: u32) { unsafe {
        let g = glyph(c);
        for (r, bits) in g.iter().enumerate() {
            for k in 0..5 { if bits >> (4 - k) & 1 != 0 { rect(fb, x + k * s, y + r * s, s, s, v); } }
        }
    }}
    /// Escreve `text` com quebra de linha; devolve a linha (em pixels) logo abaixo.
    unsafe fn text(fb: &FbInfo, x0: usize, mut y: usize, s: usize, text: &[u8], v: u32) -> usize { unsafe {
        let mut x = x0;
        let mut i = 0;
        while i < text.len() {
            let (c, n) = fold(&text[i..]);
            i += n;
            if c == b'\n' || x + ADVANCE * s > fb.width as usize - x0.min(fb.width as usize / 2) { x = x0; y += LINE * s; if c == b'\n' { continue; } }
            letter(fb, x, y, s, c, v);
            x += ADVANCE * s;
        }
        y + LINE * s
    }}
    fn color(fb: &FbInfo, r: u8, g: u8, b: u8) -> u32 { (r as u32) << fb.red_pos | (g as u32) << fb.green_pos | (b as u32) << fb.blue_pos }
    fn flush() { unsafe { core::arch::asm!("sfence", options(nostack, preserves_flags)); } }

    /// Etapa do boot: uma linha pequena e apagada no canto de baixo ("3/7 NUCLEOS E RELOGIO"). Se o boot parar, é ela que
    /// diz onde. A interface pinta a tela inteira no primeiro quadro e a cobre.
    pub fn stage(n: u32, name: &str) { stage_detail(n, name, 0); }
    /// O mesmo com um número no fim (o autoteste em andamento); 0 = sem número.
    pub fn stage_detail(n: u32, name: &str, detail: u32) {
        let Some(fb) = (unsafe { *SCREEN.get() }) else { return };
        let s = scale_for(fb.width);
        let (x, y) = (12 * s, (fb.height as usize).saturating_sub(16 * s));
        let bg = crate::platform::bootfx::Poster::background();
        let mut line = [0u8; 64];
        let mut k = 0;
        let mut put = |b: &[u8]| for &c in b { if k < line.len() { line[k] = c; k += 1; } };
        put(&[b'0' + (n % 10) as u8, b'/', b'0' + STAGES as u8, b' ']);
        put(name.as_bytes());
        if detail > 0 {
            put(b" ");
            for d in [100, 10, 1] { if detail >= d { put(&[b'0' + (detail / d % 10) as u8]); } }
        }
        unsafe {
            rect(&fb, x, y, line.len() * ADVANCE * s, 8 * s, color(&fb, bg, bg, bg));
            text(&fb, x, y, s, &line[..k], color(&fb, 0x60, 0x60, 0x60));
        }
        flush();
    }
    /// Quantas etapas o boot tem (a última é a interface).
    pub const STAGES: u32 = 7;

    /// O kernel parou de vez: mostra `title`, o que fazer e as últimas linhas do registro. Não usa travas nem aloca: pode
    /// ser chamada de dentro de um pânico.
    pub fn fatal(title: &str) {
        let Some(fb) = (unsafe { *SCREEN.get() }) else { return };
        let s = scale_for(fb.width);
        let m = 16 * s;
        unsafe {
            rect(&fb, 0, 0, fb.width as usize, fb.height as usize, color(&fb, 8, 8, 12));
            let mut y = text(&fb, m, m, s * 2, title.as_bytes(), color(&fb, 255, 96, 80));
            y = text(&fb, m, y, s, b"O FEROS PAROU. FOTOGRAFE ESTA TELA: AS LINHAS ABAIXO DIZEM O MOTIVO.\nPARA SAIR, SEGURE O BOTAO LIGA/DESLIGA ATE O APARELHO APAGAR.", color(&fb, 220, 220, 220)) + LINE * s;
            let cols = (fb.width as usize - 2 * m) / (ADVANCE * s);
            let rows = (fb.height as usize).saturating_sub(y + m) / (LINE * s);
            let log = LOG.get();
            let v = color(&fb, 150, 160, 170);
            let (mut x, mut col) = (m, 0);
            for i in log.tail_start(cols, rows)..log.len() {
                let c = log.get(i);
                if c == b'\n' || col == cols { x = m; col = 0; y += LINE * s; if c == b'\n' { continue; } }
                if y + 7 * s > fb.height as usize { break; }
                if c & 0xC0 == 0x80 { continue; } // continuação de uma letra acentuada: o primeiro byte já saiu
                let g = if c < 0x80 { c } else { let nx = [c, if i + 1 < log.len() { log.get(i + 1) } else { 0 }]; fold(&nx).0 };
                letter(&fb, x, y, s, g, v);
                x += ADVANCE * s;
                col += 1;
            }
        }
        flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;

    fn ring<const N: usize>(text: &str) -> LogRing<N> { let mut r = LogRing::new(); r.push(text.as_bytes()); r }
    fn from<const N: usize>(r: &LogRing<N>, a: usize) -> String { (a..r.len()).map(|i| r.get(i) as char).collect() }

    #[test]
    fn c27_4_o_anel_guarda_o_fim_e_esquece_o_comeco() {
        let r: LogRing<8> = ring("abcdefghij");
        assert_eq!(from(&r, 0), "cdefghij");
        assert_eq!(ring::<8>("a\r\nb").len(), 3, "sem o \\r do serial");
    }

    #[test]
    fn c27_4_a_tela_mostra_as_ultimas_linhas_que_cabem() {
        let r: LogRing<256> = ring("um\ndois\ntres\nquatro\n");
        assert_eq!(from(&r, r.tail_start(80, 2)), "tres\nquatro\n");
        assert_eq!(from(&r, r.tail_start(80, 99)), "um\ndois\ntres\nquatro\n");
        // "quatro" em 4 colunas ocupa 2 linhas; com 3 linhas cabe também "tres"
        assert_eq!(from(&r, r.tail_start(4, 3)), "tres\nquatro\n");
        // linha maior que a tela inteira: aparece o fim dela
        let big: LogRing<256> = ring("0123456789ABCDEF");
        assert_eq!(from(&big, big.tail_start(4, 2)), "89ABCDEF");
        assert_eq!(LogRing::<16>::new().tail_start(10, 10), 0);
    }

    #[test]
    fn c27_4_acentos_viram_a_letra_base() {
        let mut out = String::new();
        let b = "ação é útil ÀÇÕ — ok".as_bytes();
        let mut i = 0;
        while i < b.len() { let (c, n) = fold(&b[i..]); out.push(c as char); i += n; }
        assert_eq!(out.to_ascii_uppercase(), "ACAO E UTIL ACO - OK");
    }

    #[test]
    fn c27_4_a_fonte_tem_as_letras_do_registro() {
        let unknown = glyph(0x01);
        for c in b"ABCXYZabcxyz0189[]()<>#'\"_-=+*/%:;.,!|@&{}~\\" { assert_ne!(glyph(*c), unknown, "{}", *c as char); }
        assert_eq!((scale_for(1800), scale_for(1920), scale_for(1024), scale_for(640)), (2, 2, 1, 1));
    }
}
