# Fer — Etapa C3.8: ciclo de vida explícito da continuação

## Base
- Entrada: `Fer-v0.24.1-Etapa-C3.7-Contexto-FPU-SSE.zip`
- Escopo: endurecer os metadados de continuação por processo sem ativar preempção.

## Implementado
- Criado `ContinuationPhase` (`Empty` e `Captured`) em `kernel/src/process.rs`.
- `KernelContinuation` agora mantém `phase` e `generation`, preservando o campo `valid` por compatibilidade.
- `is_captured()` verifica coerência do estado e revalida RSP canônico/alinhado, frame Ring 3, SS Ring 3 e bit obrigatório de RFLAGS.
- Captura inválida limpa o snapshot anterior; evita reutilização acidental de dados antigos após evento rejeitado.
- `Process::capture_user_irq_context` redefine o FX area quando a captura é recusada, evitando que estado FPU/SSE antigo permaneça pareado com uma continuação inválida.
- Testes adicionados para captura recusada invalidar snapshot anterior e geração avançar em capturas/limpeza.

## Limites de segurança
`Captured` significa somente que os metadados e o frame passaram nas verificações estruturais implementadas. Não comprova que a pilha de continuação Rust possa ser retomada: ainda faltam prova de propriedade/vida útil da pilha, tratamento de locks e referências emprestadas, coordenação com scheduler/IRQ e integração consistente do FPU/SSE. Por isso:
- dispatcher IRQ não passa a alternar processos;
- loop `run_group` permanece cooperativo;
- `resume_saved_user_context` não é chamado pelo scheduler;
- preempção permanece desabilitada.

## Validação executada
- Inspeção da base C3.7 e alteração localizada em `kernel/src/process.rs` e `CHANGELOG.md`.
- Integridade do ZIP de entrada verificada antes da edição.
- Não foi possível executar `cargo test`, `cargo check`, `rustfmt` ou boot/QEMU neste ambiente (ferramentas Rust/QEMU ausentes na sessão).
- A validação compilável completa permanece pendente no ambiente de desenvolvimento do projeto.
