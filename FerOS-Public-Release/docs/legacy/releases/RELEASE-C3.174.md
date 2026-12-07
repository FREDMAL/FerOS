# FerOS C3.174 — motor do kernel no modelo BeOS

Base: C3.173.

## Alterações
- **Escalonador BeOS** (`Ke/sched.rs`): escala de prioridades 0–120 do BeOS; tempo real (≥ 100) com precedência estrita; tempo compartilhado (1–99) proporcional ao peso por tempo virtual medido em µs (sem inanição); classe de fundo (0); herança de prioridade; WaitQueue com prazo; crédito limitado para quem acorda. Filas por CPU, afinidade e roubo de trabalho mantidos.
- **Preempção por prioridade entre processadores**: thread de tempo real que acorda toma o processador que roda a menor prioridade, inclusive o da interface; a interface nunca toma o de uma thread de tempo real.
- **Kernel Kit** (`Ke/kkit/`): semáforos (FIFO estrito, prazos, herança de prioridade transitiva), portas (bloqueio nos dois sentidos, entrega reservada, close/delete/find), áreas (create/clone/delete no mesmo endereço, clone só leitura) e fontes de tempo (relógio de mídia com drift). Sem heap.
- **Syscalls 62–81** e `system_time` em µs / `snooze_until`; `set_thread_priority`.
- **`nxrt::kernel_kit`**: `Sem`, `Benaphore`, `Port`, `Area`, `TimeSource` com RAII.
- `ShmTable`: até 8 donos por pedaço, `map_owner`/`drop_owner` para áreas clonadas.
- Limpeza: thread que morre devolve unidades de semáforo recebidas; team que morre apaga seus objetos e acorda quem esperava.

## Validação desta sessão
- `cargo test -p fer-kernel`: 338 aprovados (22 novos), 1 falha já existente.
- Checagem de tipos do kernel bare-metal inteiro (`--cfg target_os="none"`): sem erros.
- `cargo check -p fer-gui`: sem erros.
- `scripts/test-c3174-beos-kernel-kit.py`: 26/26; contratos anteriores passando (C3.131 e C3.140 atualizados para a política nova).
- Sem ISO, QEMU ou Surface Go neste ambiente. Detalhes em `docs/ARCHITECTURE-BEOS-C3.174.md`.
