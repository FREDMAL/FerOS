//! C22.9: escolha da dica do MWAIT (pura, testável no host). O uso fica em `runtime::cidle`.
/// Dica de MWAIT para o C-state pedido e o índice da tabela do CPUID.05H:EDX que precisa listá-lo
/// (dica `0xN?` = estado MWAIT N+1; a tabela tem 4 bits por estado, a partir do C0).
/// No Skylake e no Kaby Lake, o MWAIT C3 (0x20) é o C6 do núcleo, o MWAIT C4 (0x33) é o C7s, e assim por diante.
const TABLE: [(u32, u32, u32); 5] = [(3, 0x10, 2), (6, 0x20, 3), (7, 0x33, 4), (8, 0x40, 5), (10, 0x60, 7)];

/// Escolhe a dica: o estado mais fundo listado que não passe de `depth`. Pura (testável).
pub fn pick_hint(depth: u32, leaf5_edx: u32, arat: bool) -> Option<u32> {
    // `fer.cstate=2`: MWAIT em C1 (dica 0): o mesmo repouso do `hlt`, mas o "acorde" de outro processador acorda pela
    // escrita vigiada, sem precisar da interrupção (e serve para exercitar o caminho do MWAIT onde não há C6)
    if depth == 2 { return Some(0); }
    if depth <= 1 || !arat { return None; }
    TABLE.iter().rev().filter(|(d, _, _)| *d <= depth).find(|(_, hint, idx)| {
        let n = (leaf5_edx >> (idx * 4)) & 0xF;
        // C7s (0x33) pede o 4º subestado do MWAIT C4
        n > (hint & 0xF)
    }).map(|(_, h, _)| *h)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn c229_hint_follows_the_cpuid_table_and_needs_arat() {
        // Kaby Lake-Y (4415Y): EDX 0x11142120 -> C1 2 sub, C2 1, C3 2 (MWAIT C3 = C6 do núcleo), C4 4, C5 1, C6 1, C7 1
        let kbl = 0x1114_2120;
        assert_eq!(pick_hint(6, kbl, true), Some(0x20), "padrão: C6 do núcleo");
        assert_eq!(pick_hint(7, kbl, true), Some(0x33), "C7s pede o 4º subestado do MWAIT C4");
        assert_eq!(pick_hint(10, kbl, true), Some(0x60));
        assert_eq!(pick_hint(3, kbl, true), Some(0x10));
        assert_eq!(pick_hint(6, kbl, false), None, "sem ARAT o timer para em C3+: fica no hlt");
        assert_eq!(pick_hint(1, kbl, true), None, "fer.cstate=1 = hlt");
        assert_eq!(pick_hint(2, 0, false), Some(0), "fer.cstate=2 = MWAIT C1, sem tabela nem ARAT");
        // processador que só lista C1 e C2: o pedido C6 cai para o C3 (dica 0x10)
        assert_eq!(pick_hint(6, 0x0000_0120, true), Some(0x10));
        // nada além de C1: hlt
        assert_eq!(pick_hint(6, 0x0000_0020, true), None);
        // C7s não listado (só 3 subestados do MWAIT C4): fica no C6
        assert_eq!(pick_hint(7, 0x0003_2120, true), Some(0x20));
    }
}
