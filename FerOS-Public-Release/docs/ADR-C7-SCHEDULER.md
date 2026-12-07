# ADR C7 — Scheduler Round Robin

## Decisão

O primeiro scheduler será Round Robin, single-core, com fila circular estática.
O quantum é expresso em ticks de uma fonte de tempo configurada pelo kernel.

## Fronteiras

- `ReadyQueue`: mantém apenas IDs de threads prontas.
- `Scheduler`: escolhe a próxima thread e controla a thread corrente.
- `SchedulerClock`: converte ticks em expiração lógica do quantum.
- `ContextSwitchBackend`: executa a troca específica da arquitetura.
- `Process Manager`: continua responsável pelos estados e recursos das threads.

## Segurança e correção

A fila evita IDs duplicados e não aloca memória. O backend é chamado somente
depois da seleção. Se a troca falhar, a thread escolhida é devolvida à fila e
o scheduler limpa a referência `current`; o kernel deve tratar esse erro.

A implementação ainda não oferece preempção real até existir um backend que
salve e restaure o frame completo de registradores e uma ISR de timer funcional.
