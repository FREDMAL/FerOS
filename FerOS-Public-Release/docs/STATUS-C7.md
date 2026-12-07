# FerOS C7 — Scheduler & Context Switching

## Entregue nesta etapa

- Fila circular de threads prontas, limitada em tempo de compilação.
- Proteção contra inserção duplicada na fila.
- Scheduler Round Robin básico para uma CPU.
- Quantum configurável por número de ticks.
- Relógio lógico alimentado por chamadas do driver de timer.
- Seleção da próxima thread e chamada ao contrato `ContextSwitchBackend`.
- Despacho inicial quando a CPU está ociosa.
- Helpers para consultar e validar a thread corrente.

## Fluxo esperado

1. O driver de timer reconhece o tick e chama `Scheduler::on_timer_tick`.
2. Quando o quantum termina, o caminho de interrupção sinaliza a necessidade
   de reescalonamento.
3. O kernel sai da região crítica/handler apropriado e chama `reschedule`.
4. O backend da arquitetura salva/restaura o frame de registradores.
5. O gerenciador de processos sincroniza os estados `Ready` e `Running`.

## Limitações importantes

- Não há ainda troca real de registradores: o backend herdado é apenas contrato.
- Não há IDT/ISR de timer, APIC, GIC ou driver de timer implementado nesta etapa.
- O scheduler é single-core; não há SMP, locks, afinidade efetiva ou migração.
- O scheduler não atualiza automaticamente `ThreadState` nem a tabela de processos.
- Bloqueio, sleep, wakeup, prioridades e preempção segura ainda não estão integrados.
- A fila é estática e limitada por `N`; não há alocação dinâmica.
- O código não deve ser chamado diretamente dentro de um handler de interrupção
  sem definir antes as regras de região crítica e troca de pilha da arquitetura.

## Próxima integração

Implementar o backend de troca de contexto para uma arquitetura-alvo, ligar o
timer interrupt ao quantum, integrar estados de thread e testar duas threads
alternando em emulador/hardware.
