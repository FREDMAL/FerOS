# C3.112 — Correção do auto-recolhimento da gaveta

- Reduzido o prazo de recolhimento automático de 5 minutos para 2 minutos (120 segundos).
- Corrigida a contagem: `update()` limita `dt` a 100 ms; o teste anterior somava chamadas de 1 segundo como apenas 100 ms.
- O contador soma o delta de tempo efetivo enquanto a gaveta permanece aberta na Home.
- Removida a dependência de `win_app_active()`, que podia impedir o contador quando existiam janelas minimizadas.
- Ao abrir um aplicativo, a gaveta fecha e o contador é zerado.
- Ao recolher automaticamente, a pesquisa perde o foco e a animação existente recolhe gaveta e conteúdo juntos.

## Teste
- Teste unitário ajustado para simular 120 segundos em incrementos de 100 ms.
- ZIP validado. Compilação Rust e teste físico no Surface Go ainda precisam ser executados.
