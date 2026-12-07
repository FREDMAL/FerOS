# C3.118.1 — Correção no_std para arredondamento f32

- Corrigido `parse_px`: removida a chamada `f32::round()` indisponível no alvo no_std.
- Corrigido `parse_signed_px`: arredondamento manual compatível com no_std, mantendo suporte a valores negativos.
- Mantidos os limites de saída: 0..=4096 para `u16` e -4096..=4096 para `i16`.
