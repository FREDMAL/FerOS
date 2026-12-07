# C3.113 — Gaveta recolhe após 20 segundos

- Reduzido o prazo de auto-recolhimento de 120 para 20 segundos reais.
- Mantida a contagem pelo delta de tempo efetivo (`dt`).
- Ao abrir um aplicativo, a gaveta fecha e o contador é zerado.
- Ao atingir 20 segundos na Home com a gaveta aberta, ela recolhe suavemente e remove o foco da busca.
- Teste unitário atualizado para simular 20 segundos em incrementos de 100 ms.
- ZIP validado; compilação Rust e teste físico ainda precisam ser executados.
