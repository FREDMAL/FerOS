# FerOS C3.201 — Session Lifecycle

## Objetivo

Corrigir a vida útil das superfícies compartilhadas quando um vídeo é fechado e outro é aberto, preservando a melhora de estabilidade da C3.200.

## Alterações

- A abertura agora faz `probe` do novo fluxo antes de fechar a sessão atual. Arquivos inválidos ou formatos não reconhecidos não derrubam imediatamente a reprodução anterior.
- Cada pool de saída registra o epoch do Presenter ao qual pertence.
- Ao fechar/trocar vídeo, pools que ainda têm superfícies entregues ao cliente são aposentados, não devolvidos imediatamente ao Arena.
- `K_RELEASE` pode liberar superfícies de sessões aposentadas.
- A porta de reciclagem do Presenter preserva o epoch original da superfície, permitindo devolver corretamente quadros antigos descartados depois da troca.
- Superfícies aposentadas só são devolvidas ao Arena quando não há mais buffers em posse do cliente.
- Gerações de superfícies passam a ser atribuídas globalmente, reduzindo colisões de `K_RELEASE` entre pools de sessões distintas.
- Mantidos o seek assíncrono, a máquina de estados VDBox e a proteção de fences da C3.200.

## Testes

- `scripts/test-c3201-session-lifecycle.py`: 8 contratos estáticos.
- Os testes estáticos não substituem compilação Rust, boot nem teste físico no Surface Go.

## Limitações de validação

Esta versão não foi compilada neste ambiente porque `cargo` e `rustc` não estão disponíveis. O teste físico de troca repetida de vídeos continua necessário.
