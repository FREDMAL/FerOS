# Fer — Etapa C3.7: contexto por processo e FPU/SSE

## Objetivo
Consolidar a propriedade por processo dos metadados de interrupcao e do estado x87/SSE, com validacao do frame de usuario e limpeza no encerramento.

## Alteracoes
- `kernel/src/process.rs`:
  - `KernelContinuation::capture_user_irq` agora exige CS e SS DPL3, bit reservado 1 de RFLAGS, RSP de usuario canonical e RSP de kernel canonical/alinhado.
  - `Process::capture_user_irq_context` captura frame e copia o `FxArea` do mesmo processo em uma unica operacao de API, sob exclusividade do dono do processo.
  - `Process::clear_irq_context` limpa a continuacao e reinicializa o estado x87/SSE.
  - Adicionados asserts de ABI: `FxArea` tem 512 bytes e alinhamento de 16 bytes.
- `kernel/src/kernel.rs`:
  - `reap` invalida metadados de IRQ/FPU antes de destruir o espaco de enderecos.
  - Documentado o par existente `FXRSTOR` antes de entrar em Ring 3 e `FXSAVE` ao retornar ao kernel.

## Limites
- O dispatcher de IRQ nao acessa `PROCS` mutavelmente: isso evita aliasing e referencias Rust invalidas enquanto a tarefa esta suspensa.
- A API de captura conjunta requer acesso exclusivo a `Process`; ainda nao esta conectada diretamente ao dispatcher IRQ.
- O estado FPU/SSE continua salvo/restaurado no caminho cooperativo existente. A restauracao preemptiva a partir de `TrapFrame` ainda nao foi ativada.
- A continuacao Rust suspensa dentro de `enter_ctx` ainda nao pode ser transferida para outra tarefa com seguranca.
- Portanto, preempcao permanece desabilitada.

## Validacao
- Inspecao estrutural dos arquivos e pacote ZIP.
- Compilacao Rust/testes/QEMU nao executados neste ambiente (`cargo`, `rustc` e `qemu-system-x86_64` indisponiveis).

## Arquivos modificados
- `kernel/src/process.rs`
- `kernel/src/kernel.rs`
- `CHANGELOG.md`
