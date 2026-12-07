# FerOS C3.149 — VFS Async I/O & Boot Livelock Fix

## Correção do travamento em 85%

O log parava no autoteste IPC `pong`/`ping`, logo após o teste de criação de 31 threads. O caminho de `recv` bloqueante acordava o outro processo quando chegava uma mensagem. `Sched::woke` era usado pelo detector de livelock como sinal de progresso, embora também fosse marcado por despertares IPC. Como o ping-pong infinito alternava mensagens e despertava o parceiro a cada volta, `Group::switches` era zerado indefinidamente e o teto de 10.000 trocas nunca era alcançado.

A correção adiciona `Sched::progress_epoch`. A geração avança quando um sono temporizado vence ou uma WaitQueue externa acorda um consumidor; despertar por mensagem IPC não avança. `run_slot` compara essa geração e só então zera o contador. A preempção por quantum continua reiniciando o orçamento, preservando a distinção entre tempo de CPU e ping-pong voluntário.

## VFS assíncrono

- Nova `kernel/src/Fs/vfs/async_io.rs` com fila fixa de 16 requisições.
- Tickets individuais, identidade do cliente, operação, LBA e setor de dados kernel-owned.
- API não bloqueante: `submit`, `try_take`, `try_take_ticket`, `complete`, `poll` e `cancel`.
- Retirada por ticket não consome a requisição de outro cliente que esteja à frente na FIFO.
- Conclusões de leitura só publicam dados quando o status é sucesso.
- `RemoteDisk`/`drv_call` agora passam pelo ticket VFS antes de emitir a requisição ATA e recolhem a conclusão individual.
- Conclusão acorda a WaitQueue `VFS_IO_WAIT_QUEUE_ID`.

## Limite conhecido

O despacho ATA permanece serial e a execução VFS continua protegida pelo BKL. A fila comporta vários pedidos pendentes e mantém buffers/resultados isolados, mas esta etapa ainda não libera o BKL durante a espera nem permite múltiplos clientes VFS bloqueados em paralelo. O próximo trabalho é mover a execução para um worker/continuation com ownership explícito do estado VFS antes de soltar o lock global.

## Validação

- `make test-c3-contracts`: aprovado integralmente, incluindo os contratos C3.129, C3.123 e C3.130 atualizados para as implementações atuais.
- `scripts/test-c3149-vfs-async-io.py`: 13/13.
- `scripts/validate-c3-build-inputs.py`: 15/15.
- Integridade do ZIP: verificada após empacotamento.
- Não foi possível executar `cargo test`, `make iso` ou QEMU neste ambiente, pois Rust/Cargo não estão instalados. O boot real ainda precisa ser confirmado no Surface Go ou QEMU.
