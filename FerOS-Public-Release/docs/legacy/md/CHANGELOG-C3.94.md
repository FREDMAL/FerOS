# C3.94 — Decodificação de capacidades VT-d (QCA6174)

- Adicionada decodificação offline dos campos CAP, ECAP e CCMD para DRHD#1 e DRHD#2 usando exatamente o snapshot validado pela C3.93.
- Reporta SAGAW, MGAW, ND/domínios, páginas supergrandes, FRO/NFR, capacidades estendidas, QI/IR e campos ICC/CIRQ/CAIG.
- Explicita que SAGAW=48-bit não remove o limite MGAW=39-bit e que INCLUDE_ALL é associação declarativa, não prova de isolamento.
- Mantém o gate bloqueado: sem Root/Context publicado, GCMD.TE, Bus Master, CE, firmware ou DMA.
- Mantém o leitor C3.93 e o syscall de leitura restrita; C3.94 não faz novas leituras MMIO.
- Testes estáticos: 22 scripts `test-c3*.py` aprovados, incluindo C3.93 (12/12) e C3.94 (11/11).
- Não foi possível executar build Rust/ISO neste ambiente porque `cargo`, `rustc` e `rustfmt` não estão instalados.
