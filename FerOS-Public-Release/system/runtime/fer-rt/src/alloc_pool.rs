//! Alocador por classes de tamanho (potencias de 2) sobre uma arena linear.
//!
//! - `alloc` tira da lista livre da classe ou avanca o ponteiro de "bump";
//! - `dealloc` devolve o bloco a lista da classe;
//! - todo bloco da classe `2^k` fica alinhado em `min(2^k, 4096)`, entao qualquer alinhamento
//!   ate 4096 e atendido sem metadados por bloco. Fragmentacao interna < 2x.
//!
//! **C3.122 — blocos grandes (>= 64 KiB) como extensoes livres que se fundem**: antes, um bloco liberado so servia de
//! novo para a MESMA classe e nunca voltava a arena (ler um video de 30 MiB num `Vec` que dobra deixava ~31 MiB presos
//! nas classes de 1..16 MiB, para sempre). Agora os blocos grandes liberados entram numa lista de extensoes livres
//! ordenada por endereco:
//! - ao liberar, a extensao se FUNDE com as vizinhas livres (antes e depois);
//! - um pedido grande usa a MENOR extensao que serve (best-fit) e o resto continua livre;
//! - uma extensao que termina no topo da arena DEVOLVE o espaco ao "bump" (serve para qualquer tamanho).
//! Os blocos grandes continuam alinhados so em 4096 (sem desperdicio de alinhamento, importante nos heaps pequenos).
//! Os blocos pequenos continuam como antes (rapidos, sem fusao). Single-thread (o userland nao tem threads): sem travas.
pub const MIN_SHIFT: u32 = 4; // 16 bytes
pub const MAX_SHIFT: u32 = 28; // 256 MiB (quadros de video 8K passam de 64 MiB com folga para o arredondamento)
pub const NCLASS: usize = (MAX_SHIFT - MIN_SHIFT + 1) as usize;
pub const MAX_ALIGN: usize = 4096;
/// A partir desta classe (64 KiB) os blocos liberados viram extensoes livres que se fundem (ver o topo do arquivo).
pub const LARGE_SHIFT: u32 = 16;
/// Pedaco de onde saem os blocos pequenos novos (a menor classe grande).
const SMALL_CHUNK: usize = 1 << LARGE_SHIFT;

pub struct ClassAlloc {
    base: usize,
    limit: usize,
    /// Extensoes livres de blocos grandes, em ordem de endereco. Cada uma guarda no proprio inicio: [proxima, tamanho].
    ext: usize,
    /// C3.122: os blocos pequenos novos saem de um pedaco de 64 KiB (`snext..send`) pedido ao alocador de grandes, em vez
    /// de sair do topo da arena: assim eles ficam agrupados e nao viram ilhas entre as extensoes grandes livres.
    snext: usize,
    send: usize,
    next: usize,
    free: [usize; NCLASS],
    pub live: usize, // bytes (arredondados) em uso agora
    pub peak: usize, // maior valor de `next - base`
}

/// C3.122: tamanho real de um bloco GRANDE (pedido acima de 32 KiB): arredondado so para a pagina, nao para a potencia
/// de 2 (um plano Y de 1080p, 2,07 MB, ocupava um bloco de 4 MiB). `None` se nao e grande ou passa do teto.
fn large_block(size: usize, align: usize) -> Option<usize> {
    if align == 0 || !align.is_power_of_two() || align > MAX_ALIGN { return None; }
    let need = size.max(align);
    if need <= SMALL_CHUNK / 2 || need > 1 << MAX_SHIFT { return None; }
    need.checked_add(MAX_ALIGN - 1).map(|n| n & !(MAX_ALIGN - 1))
}

fn class_of(size: usize, align: usize) -> Option<(usize, usize)> {
    if align == 0 || !align.is_power_of_two() || align > MAX_ALIGN { return None; }
    let need = size.max(align).max(1 << MIN_SHIFT);
    let block = need.checked_next_power_of_two()?;
    let shift = block.trailing_zeros();
    if shift > MAX_SHIFT { return None; }
    Some(((shift - MIN_SHIFT) as usize, block))
}

impl ClassAlloc {
    /// `base..limit` e a arena (memoria ja mapeada e zerada, propriedade exclusiva do alocador).
    pub const fn new(base: usize, limit: usize) -> Self {
        Self { base, limit, ext: 0, snext: 0, send: 0, next: base, free: [0; NCLASS], live: 0, peak: 0 }
    }

    // ───── listas livres dos blocos pequenos (o "proximo" fica gravado no inicio do proprio bloco livre) ─────
    unsafe fn push(&mut self, c: usize, p: usize) {
        unsafe { (p as *mut usize).write(self.free[c]) };
        self.free[c] = p;
    }

    /// Reparte `[a, b)` em blocos pequenos livres, cada um alinhado como a classe exige (`min(tamanho, 4096)`).
    unsafe fn carve_small(&mut self, mut a: usize, b: usize) {
        while a < b {
            let mut sz = SMALL_CHUNK >> 1;
            while sz > (1 << MIN_SHIFT) && (a % sz.min(MAX_ALIGN) != 0 || a + sz > b) { sz >>= 1; }
            if sz < (1 << MIN_SHIFT) || a + sz > b || a % sz.min(MAX_ALIGN) != 0 { return; }
            unsafe { self.push((sz.trailing_zeros() - MIN_SHIFT) as usize, a) };
            a += sz;
        }
    }

    // ───── extensoes livres dos blocos grandes: [proxima, tamanho] no inicio de cada uma ─────
    unsafe fn ext_get(a: usize) -> (usize, usize) { unsafe { ((a as *const usize).read(), (a as *const usize).add(1).read()) } }
    unsafe fn ext_set(a: usize, next: usize, len: usize) { unsafe { (a as *mut usize).write(next); (a as *mut usize).add(1).write(len) } }
    /// Faz `prev` (ou a cabeca, se `prev == 0`) apontar para `to`.
    unsafe fn ext_link(&mut self, prev: usize, to: usize) {
        if prev == 0 { self.ext = to; } else { let (_, l) = unsafe { Self::ext_get(prev) }; unsafe { Self::ext_set(prev, to, l) }; }
    }

    unsafe fn alloc_large(&mut self, block: usize) -> Option<*mut u8> {
        // best-fit: a menor extensao livre que serve (empate: a de endereco mais baixo)
        let (mut best, mut best_prev, mut best_len) = (0usize, 0usize, usize::MAX);
        let (mut prev, mut cur) = (0usize, self.ext);
        let mut last = (0usize, 0usize, 0usize); // (anterior, extensao, tamanho) da ultima
        while cur != 0 {
            let (nx, len) = unsafe { Self::ext_get(cur) };
            if len >= block && len < best_len { best = cur; best_prev = prev; best_len = len; }
            last = (prev, cur, len);
            prev = cur;
            cur = nx;
        }
        if best != 0 {
            let (nx, len) = unsafe { Self::ext_get(best) };
            if len == block { unsafe { self.ext_link(best_prev, nx) }; }
            else { let rest = best + block; unsafe { Self::ext_set(rest, nx, len - block); self.ext_link(best_prev, rest) }; }
            self.live += block;
            return Some(best as *mut u8);
        }
        // a ultima extensao encosta no topo: completa o que falta com o "bump" (nada fica pulado)
        let (lprev, lext, llen) = last;
        if lext != 0 && lext + llen == self.next {
            let end = lext.checked_add(block)?;
            if end <= self.limit {
                unsafe { self.ext_link(lprev, 0) };
                self.next = end;
                self.peak = self.peak.max(end - self.base);
                self.live += block;
                return Some(lext as *mut u8);
            }
        }
        let start = self.next.checked_add(MAX_ALIGN - 1)? & !(MAX_ALIGN - 1);
        let end = start.checked_add(block)?;
        if end > self.limit { return None; }
        self.next = end;
        self.peak = self.peak.max(end - self.base);
        self.live += block;
        Some(start as *mut u8)
    }

    unsafe fn dealloc_large(&mut self, p: usize, block: usize) {
        // posicao em ordem de endereco: `prev` < p <= `cur`
        let (mut prev, mut prevprev, mut cur) = (0usize, 0usize, self.ext);
        while cur != 0 && cur < p { prevprev = prev; prev = cur; cur = unsafe { Self::ext_get(cur) }.0; }
        let (mut start, mut len) = (p, block);
        // funde com a seguinte
        if cur != 0 && p + block == cur { let (nx, l) = unsafe { Self::ext_get(cur) }; len += l; cur = nx; }
        // funde com a anterior (ela sai da lista e volta ja fundida)
        if prev != 0 {
            let (_, pl) = unsafe { Self::ext_get(prev) };
            if prev + pl == p { start = prev; len += pl; prev = prevprev; }
        }
        if start + len == self.next {
            // encosta no topo: volta para o "bump" e some da lista
            unsafe { self.ext_link(prev, cur) };
            self.next = start;
            return;
        }
        unsafe { Self::ext_set(start, cur, len); self.ext_link(prev, start) };
    }

    /// Extensoes livres (endereco, tamanho), em ordem. Para testes e diagnostico.
    pub fn free_extents(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut cur = self.ext;
        core::iter::from_fn(move || { if cur == 0 { return None; } let (nx, l) = unsafe { Self::ext_get(cur) }; let r = (cur, l); cur = nx; Some(r) })
    }

    /// `old_size` e `new_size` (mesmo `align`) caem no mesmo bloco? Entao `realloc` nao precisa copiar nada.
    pub fn same_block(old_size: usize, new_size: usize, align: usize) -> bool {
        match (large_block(old_size, align), large_block(new_size, align)) {
            (Some(a), Some(b)) => a == b,
            (None, None) => matches!((class_of(old_size, align), class_of(new_size, align)), (Some(a), Some(b)) if a.0 == b.0),
            _ => false,
        }
    }
    /// Bytes que voltariam a servir a qualquer tamanho: o que falta do "bump" (os blocos livres grandes so servem a
    /// tamanhos <= o deles). Para o diagnostico de memoria.
    pub fn untouched(&self) -> usize { self.limit.saturating_sub(self.next) }

    /// Devolve um bloco com `size` bytes e alinhamento `align`, ou `None`.
    /// # Safety
    /// A arena deve estar mapeada e ser lida/escrita so por este alocador (as listas livres
    /// ficam dentro dos proprios blocos livres).
    pub unsafe fn alloc(&mut self, size: usize, align: usize) -> Option<*mut u8> {
        if let Some(block) = large_block(size, align) { return unsafe { self.alloc_large(block) }; }
        let (c, block) = class_of(size, align)?;
        let head = self.free[c];
        if head != 0 {
            self.free[c] = unsafe { (head as *const usize).read() };
            self.live += block;
            return Some(head as *mut u8);
        }
        let a = block.min(MAX_ALIGN);
        let mut start = self.snext.checked_add(a - 1)? & !(a - 1);
        if self.snext == 0 || start.checked_add(block)? > self.send {
            // pedaco novo de 64 KiB (o resto do anterior vira blocos livres pequenos: nada se perde)
            unsafe { self.carve_small(self.snext, self.send) };
            match unsafe { self.alloc_large(SMALL_CHUNK) } {
                Some(chunk) => {
                    let chunk = chunk as usize;
                    self.live -= SMALL_CHUNK; // o pedaco em si nao e "em uso": so os blocos que saem dele
                    self.snext = chunk;
                    self.send = chunk + SMALL_CHUNK;
                    start = chunk; // alinhado em 4096, serve a qualquer classe pequena
                }
                None => {
                    // arena pequena demais para um pedaco (o disk-svc tem 1 pagina) ou quase cheia: direto do topo,
                    // como antes da C3.122
                    self.snext = 0; self.send = 0;
                    let st = self.next.checked_add(a - 1)? & !(a - 1);
                    let end = st.checked_add(block)?;
                    if end > self.limit { return None; }
                    self.next = end;
                    self.peak = self.peak.max(end - self.base);
                    self.live += block;
                    return Some(st as *mut u8);
                }
            }
        }
        self.snext = start + block;
        self.live += block;
        Some(start as *mut u8)
    }

    /// # Safety
    /// `ptr` deve ter sido devolvido por `alloc` com o mesmo `size`/`align` e nao ter sido liberado.
    pub unsafe fn dealloc(&mut self, ptr: *mut u8, size: usize, align: usize) {
        let p = ptr as usize;
        if let Some(block) = large_block(size, align) {
            debug_assert!(p >= self.base && p + block <= self.limit, "ponteiro fora da arena");
            self.live = self.live.saturating_sub(block);
            unsafe { self.dealloc_large(p, block) };
            return;
        }
        let Some((c, block)) = class_of(size, align) else { return };
        debug_assert!(p >= self.base && p + block <= self.limit, "ponteiro fora da arena");
        self.live = self.live.saturating_sub(block);
        unsafe { self.push(c, p) };
    }

    pub fn capacity(&self) -> usize { self.limit - self.base }
    /// A arena so e conhecida depois que o processo nasce (o kernel diz quantas paginas deu): ainda sem limite?
    pub fn unset(&self) -> bool { self.limit == 0 }
    pub fn set_limit(&mut self, limit: usize) { self.limit = limit; }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    /// Arena de teste: memoria real alinhada em 4096.
    struct Arena { _mem: Vec<u8>, base: usize, limit: usize }
    fn arena(len: usize) -> Arena {
        let mem = std::vec![0u8; len + 8192];
        let base = (mem.as_ptr() as usize + 4095) & !4095;
        Arena { limit: base + len, base, _mem: mem }
    }

    #[test]
    fn alignment_and_class_sizes() {
        let a = arena(1 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        for (size, align) in [(1, 1), (7, 8), (16, 16), (17, 8), (100, 64), (4096, 4096), (5000, 4096), (3, 1024), (65536, 8)] {
            let p = unsafe { al.alloc(size, align) }.unwrap() as usize;
            assert_eq!(p % align, 0, "size {size} align {align}");
            assert!(p >= a.base && p + size <= a.limit);
        }
        assert!(unsafe { al.alloc(8, 8192) }.is_none(), "alinhamento acima de 4096 nao e suportado");
        assert!(unsafe { al.alloc(8, 3) }.is_none(), "alinhamento nao potencia de 2");
        assert!(unsafe { al.alloc(usize::MAX, 8) }.is_none());
        assert!(unsafe { al.alloc(1 << 27, 8) }.is_none(), "acima de 64 MiB");
    }

    #[test]
    fn blocks_up_to_64_mib_are_served_when_the_arena_has_room() {
        let a = arena(80 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let p = unsafe { al.alloc(20 << 20, 1) }.expect("20 MiB (musica grande) cabe numa arena de 80 MiB");
        assert_eq!(p as usize % 4096, 0);
        unsafe { al.dealloc(p, 20 << 20, 1) };
        // C3.122: o bloco de 32 MiB liberado no topo volta para a arena, entao agora 64 MiB cabem
        let q = unsafe { al.alloc(50 << 20, 1) }.expect("o espaco liberado voltou a arena");
        unsafe { al.dealloc(q, 50 << 20, 1) };
        let r = unsafe { al.alloc(30 << 20, 1) }.unwrap();
        assert!(unsafe { al.alloc(60 << 20, 1) }.is_none(), "sem espaco: devolve None (o chamador decide), nunca sobrepoe");
        unsafe { al.dealloc(r, 30 << 20, 1) };
    }

    #[test]
    fn freed_blocks_are_reused_by_the_same_class() {
        let a = arena(1 << 16);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let p = unsafe { al.alloc(40, 8) }.unwrap();
        let peak = al.peak;
        unsafe { al.dealloc(p, 40, 8) };
        let q = unsafe { al.alloc(33, 1) }.unwrap(); // mesma classe (64)
        assert_eq!(p, q);
        assert_eq!(al.peak, peak, "reuso nao avanca a arena");
        assert_eq!(al.live, 64);
    }

    #[test]
    fn exhaustion_returns_none_and_recovers_after_free() {
        let a = arena(8192);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let p1 = unsafe { al.alloc(4096, 8) }.unwrap();
        let p2 = unsafe { al.alloc(4096, 8) }.unwrap();
        assert!(unsafe { al.alloc(16, 8) }.is_none());
        unsafe { al.dealloc(p1, 4096, 8) };
        assert_eq!(unsafe { al.alloc(4000, 8) }, Some(p1));
        unsafe { al.dealloc(p2, 4096, 8) };
    }

    #[test]
    fn random_workload_never_overlaps_and_never_leaks_accounting() {
        let a = arena(4 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let mut live: BTreeMap<usize, (usize, usize, u8)> = BTreeMap::new(); // addr -> (size, align, marca)
        let mut x = 0x9E37_79B9u32;
        let mut rnd = move || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x };
        for step in 0..20_000u32 {
            if live.len() > 200 || (rnd() % 3 == 0 && !live.is_empty()) {
                let k = *live.keys().nth(rnd() as usize % live.len()).unwrap();
                let (size, align, mark) = live.remove(&k).unwrap();
                // o conteudo escrito continua intacto => ninguem escreveu em cima
                let s = unsafe { core::slice::from_raw_parts(k as *const u8, size) };
                assert!(s.iter().all(|&b| b == mark), "bloco corrompido no passo {step}");
                unsafe { al.dealloc(k as *mut u8, size, align) };
            } else {
                let size = 1 + (rnd() as usize % 3000);
                let align = 1usize << (rnd() % 7);
                if let Some(p) = unsafe { al.alloc(size, align) } {
                    let addr = p as usize;
                    assert_eq!(addr % align, 0);
                    let mark = (step % 251) as u8 + 1;
                    unsafe { core::ptr::write_bytes(p, mark, size) };
                    // sem sobreposicao com vizinhos
                    if let Some((&n, &(ns, _, _))) = live.range(..addr).next_back() { assert!(n + ns <= addr, "sobrepoe o anterior"); }
                    if let Some((&n, _)) = live.range(addr..).next() { assert!(addr + size <= n, "sobrepoe o seguinte"); }
                    live.insert(addr, (size, align, mark));
                }
            }
        }
        for (k, (size, align, _)) in live { unsafe { al.dealloc(k as *mut u8, size, align) }; }
        assert_eq!(al.live, 0, "contabilidade zera quando tudo e liberado");
    }

    /// Arena como a do runtime: a base NAO e alinhada em 4096 (cabecalho de 64 bytes antes).
    fn arena_hdr(len: usize) -> Arena { let a = arena(len); Arena { base: a.base + 64, limit: a.limit, _mem: a._mem } }

    #[test]
    fn c3122_growing_vec_pattern_no_longer_strands_memory() {
        // Vec que dobra de 64 KiB ate 16 MiB (ler um video para a RAM): cada passo aloca o maior e libera o anterior
        let a = arena_hdr(40 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let mut cur: Option<(*mut u8, usize)> = None;
        let mut size = 64 << 10;
        while size <= 16 << 20 {
            let p = unsafe { al.alloc(size, 1) }.expect("cabe");
            if let Some((q, s)) = cur.take() { unsafe { al.dealloc(q, s, 1) }; }
            cur = Some((p, size));
            size *= 2;
        }
        let (q, s) = cur.unwrap();
        unsafe { al.dealloc(q, s, 1) };
        assert_eq!(al.live, 0);
        // antes: 64K+..+8M (~16 MiB) ficavam presos nas classes menores e um bloco de 32 MiB nao cabia em 40 MiB
        let big = unsafe { al.alloc(30 << 20, 1) };
        assert!(big.is_some(), "a memoria liberada voltou a servir a um bloco de 32 MiB");
        unsafe { al.dealloc(big.unwrap(), 30 << 20, 1) };
        assert!(al.untouched() >= (40 << 20) - 4096, "tudo devolvido ao topo da arena: sobram {} bytes intocados", al.untouched());
    }

    #[test]
    fn c3122_a_free_large_block_is_split_for_smaller_requests_and_merged_back() {
        let a = arena_hdr(16 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let keep = unsafe { al.alloc(100, 8) }.unwrap();
        let big = unsafe { al.alloc(4 << 20, 8) }.unwrap();
        let fence = unsafe { al.alloc(64 << 10, 8) }.unwrap(); // impede de devolver ao topo
        unsafe { al.dealloc(big, 4 << 20, 8) };
        let peak = al.peak;
        // quadros de 1 MiB e 512 KiB saem do bloco de 4 MiB liberado, sem avançar a arena
        let p1 = unsafe { al.alloc(1 << 20, 8) }.unwrap();
        let p2 = unsafe { al.alloc(512 << 10, 8) }.unwrap();
        assert_eq!(al.peak, peak, "usou o bloco livre em vez de crescer");
        assert_eq!((p1 as usize, p2 as usize), (big as usize, big as usize + (1 << 20)));
        unsafe { al.dealloc(p1, 1 << 20, 8) };
        unsafe { al.dealloc(p2, 512 << 10, 8) };
        assert_eq!(al.free_extents().collect::<Vec<_>>(), [(big as usize, 4 << 20)], "fundido numa extensao so");
        assert_eq!(unsafe { al.alloc(3 << 20, 8) }, Some(big));
        let _ = (keep, fence);
    }

    #[test]
    fn c3122_large_blocks_keep_4096_alignment_without_size_alignment_waste() {
        // heap pequeno (16 MiB, como o do net-svc): um bloco de 8 MiB cabe depois de coisas pequenas
        let a = arena_hdr(16 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        for _ in 0..50 { let _ = unsafe { al.alloc(3000, 8) }; }
        let p = unsafe { al.alloc(7 << 20, 4096) }.expect("8 MiB cabem sem exigir alinhamento de 8 MiB") as usize;
        assert_eq!(p % 4096, 0);
    }

    #[test]
    fn c3122_random_mixed_workload_with_large_blocks_never_overlaps_and_returns_everything() {
        let a = arena_hdr(64 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let mut live: BTreeMap<usize, (usize, usize, u8)> = BTreeMap::new();
        let mut x = 0x2545_F491u32;
        let mut rnd = move || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x };
        for step in 0..30_000u32 {
            if live.len() > 120 || (rnd() % 3 == 0 && !live.is_empty()) {
                let k = *live.keys().nth(rnd() as usize % live.len()).unwrap();
                let (size, align, mark) = live.remove(&k).unwrap();
                let s = unsafe { core::slice::from_raw_parts(k as *const u8, size) };
                assert!(s.iter().all(|&b| b == mark), "bloco corrompido no passo {step}");
                unsafe { al.dealloc(k as *mut u8, size, align) };
            } else {
                // metade pequenos, metade grandes (64 KiB .. 3 MiB, como quadros e imagens)
                let size = if rnd() % 2 == 0 { 1 + rnd() as usize % 5000 } else { (64 << 10) + rnd() as usize % (3 << 20) };
                let align = 1usize << (rnd() % 13);
                if let Some(p) = unsafe { al.alloc(size, align) } {
                    let addr = p as usize;
                    assert_eq!(addr % align, 0);
                    assert!(addr >= a.base && addr + size <= a.limit);
                    let mark = (step % 251) as u8 + 1;
                    unsafe { core::ptr::write_bytes(p, mark, size) };
                    if let Some((&n, &(ns, _, _))) = live.range(..addr).next_back() { assert!(n + ns <= addr, "sobrepoe o anterior no passo {step}"); }
                    if let Some((&n, _)) = live.range(addr..).next() { assert!(addr + size <= n, "sobrepoe o seguinte no passo {step}"); }
                    live.insert(addr, (size, align, mark));
                }
            }
        }
        // libera os grandes primeiro, depois os pequenos
        let (big, small): (Vec<_>, Vec<_>) = live.into_iter().partition(|(_, (s, _, _))| *s >= 64 << 10);
        for (k, (size, align, _)) in big.into_iter().chain(small) { unsafe { al.dealloc(k as *mut u8, size, align) }; }
        assert_eq!(al.live, 0);
        // os blocos pequenos livres ficam onde estao, mas todo o espaco grande se refaz: cabe um bloco de 16 MiB
        assert!(unsafe { al.alloc(16 << 20, 8) }.is_some(), "a carga mista nao fragmentou a arena para blocos grandes");
    }

    #[test]
    fn c3122_same_block_lets_realloc_skip_the_copy() {
        assert!(ClassAlloc::same_block(100, 120, 8), "mesma classe de 128");
        assert!(ClassAlloc::same_block((3 << 20) + 100, (3 << 20) + 4000, 1), "grande: mesma pagina final");
        assert!(!ClassAlloc::same_block(3 << 20, 4 << 20, 1), "grande: tamanho exato por pagina, nao classe");
        assert!(!ClassAlloc::same_block(8, 8, 3), "alinhamento invalido nunca e 'o mesmo bloco'");
    }

    #[test]
    fn c3122_large_blocks_cost_their_pages_not_the_next_power_of_two() {
        let a = arena_hdr(64 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let y = unsafe { al.alloc(1920 * 1080, 1) }.unwrap(); // plano Y de 1080p
        assert_eq!(al.live, (1920 * 1080 + 4095) & !4095, "2,07 MB ocupam 2,07 MB (antes: 4 MiB)");
        unsafe { al.dealloc(y, 1920 * 1080, 1) };
        assert_eq!(al.live, 0);
        // 11 quadros 1080p (Y + U + V) cabem onde antes so cabiam ~6
        let mut v = Vec::new();
        for _ in 0..11 { for sz in [1920 * 1080, 960 * 540, 960 * 540] { v.push((unsafe { al.alloc(sz, 1) }.expect("cabe"), sz)); } }
        assert!(al.peak < 36 << 20, "pico {} MiB", al.peak >> 20);
        for (p, sz) in v { unsafe { al.dealloc(p, sz, 1) }; }
    }

    #[test]
    fn c3122_one_page_heap_still_works_like_before() {
        // o disk-svc roda com 1 pagina de heap (4096 - 64 de cabecalho): nada de pedacos de 64 KiB
        let a = arena_hdr(4096 - 64);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let ps: Vec<_> = (0..20).map(|_| unsafe { al.alloc(100, 8) }.expect("cabe")).collect();
        for p in ps { unsafe { al.dealloc(p, 100, 8) }; }
        assert_eq!(al.live, 0);
        assert!(unsafe { al.alloc(100, 8) }.is_some());
    }

    #[test]
    fn steady_state_does_not_grow_the_arena() {
        let a = arena(1 << 20);
        let mut al = ClassAlloc::new(a.base, a.limit);
        let mut warm = None;
        for round in 0..1000 {
            let ps: Vec<_> = (0..20).map(|i| (unsafe { al.alloc(50 + i * 37, 8) }.unwrap(), 50 + i * 37)).collect();
            for (p, s) in ps { unsafe { al.dealloc(p, s, 8) }; }
            if round == 1 { warm = Some(al.peak); }
        }
        assert_eq!(Some(al.peak), warm, "um quadro por segundo nao pode vazar memoria");
    }
}
