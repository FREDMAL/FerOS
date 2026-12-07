# Fer — Etapa C3.6: primitiva de restauracao de contexto salvo

## Objetivo
Preparar a entrada em Ring 3 a partir de um `TrapFrame` persistido na C3.4/C3.5, incluindo a preparacao dos recursos de entrada associados a tarefa.

## Alteracoes
- `kernel/src/trap.S`: adicionado `resume_saved_user_frame(frame, cr3) -> !`. O stub desabilita interrupcoes, carrega CR3, aponta RSP para o quadro persistido, restaura os 15 registradores gerais, descarta vetor/codigo de erro e executa `iretq`.
- `kernel/src/arch.rs`: adicionada `prepare_saved_user_context(slot)`, que valida o snapshot e prepara `CURRENT_TASK_SLOT`, `SYSCALL_KERNEL_RSP`, `TSS.RSP0` e o topo da pilha de continuacao sem apagar o quadro.
- Adicionada `resume_saved_user_context(slot, cr3) -> !`, API unsafe que transfere o controle para o quadro salvo.
- O chamador precisa restaurar FPU/SSE da tarefa antes da transferencia e garantir que o CR3 informado seja o espaco de enderecos correto.

## Seguranca e limites
- A funcao nao foi conectada ao loop `run_group`: trocar diretamente a partir do escalonador atual perderia a continuacao Rust suspensa em `enter_ctx` e poderia deixar referencias/estado locais sem restauracao.
- Nao existe ainda contexto de kernel completo por tarefa para voltar ao scheduler depois da proxima interrupcao.
- O estado FPU/SSE deve ser restaurado pelo chamador; esta etapa nao presume nem simula essa operacao.
- Portanto, a preempcao permanece desabilitada. A API e uma primitiva de baixo nivel, nao uma declaracao de que o escalonador ja faz troca preemptiva.

## Validacao
- `as --64 kernel/src/trap.S`: executado para verificar sintaxe/assembly.
- ZIP: integridade verificada.
- Patch: dry-run aplicado sobre a base C3.5.
- Compilacao Rust, testes unitarios e boot QEMU: nao executados neste ambiente (`cargo`, `rustc` e `qemu-system-x86_64` indisponiveis).

## Arquivos modificados
- `kernel/src/arch.rs`
- `kernel/src/trap.S`
- `CHANGELOG.md`
