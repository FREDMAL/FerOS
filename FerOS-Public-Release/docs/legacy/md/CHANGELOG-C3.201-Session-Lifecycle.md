# C3.201 — Session Lifecycle

- Preserva o vídeo atual até o novo fluxo passar pelo probe.
- Aposenta pools de saída ainda referenciados pela GUI em vez de liberar a memória prematuramente.
- Roteia `K_RELEASE` e reciclagens atrasadas para o epoch correto.
- Usa gerações globais para distinguir devoluções de sessões diferentes.
- Mantém as correções de seek e VDBox da C3.200.
