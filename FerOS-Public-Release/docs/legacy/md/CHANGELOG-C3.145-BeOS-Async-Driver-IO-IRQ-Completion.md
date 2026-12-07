# C3.145 — BeOS Asynchronous Driver I/O & IRQ Completion

## Infraestrutura entregue

- Criado `Io/irq_completion.rs`, com mailboxes atomicos fixos por vetor de IRQ.
- O handler publica `source`, `request_id` e `status` sem locks, alocacao ou acesso ao scheduler.
- O protocolo usa estados `FREE -> WRITING -> READY -> READING -> FREE` com ordenacao Acquire/Release.
- Uma conclusao pendente nao e sobrescrita por outra do mesmo vetor; o produtor recebe `false` e o dispositivo deve manter/coalescer sua condicao pendente.
- O handler MSI existente publica no mailbox; `group_step` consome o evento em contexto diferido e preserva o despertar do `irq_wait`.
- A fachada `architecture::io` exporta a nova infraestrutura.

## Limites importantes desta etapa

- Isto implementa a fundacao IRQ-safe e a separacao entre publicacao em interrupcao e processamento diferido; nao converte automaticamente o ATA em driver assíncrono.
- O driver de disco continua sendo `userland/disk-svc`, com ATA PIO por polling, executado pelo kernel via `drv_enter`.
- A interrupcao MSI atualmente configurada e uma via de evento de dispositivo (ex.: dispositivo PCI de teste), nao a IRQ14/IRQ15 do controlador ATA.
- Ainda nao existe fila de submissao multipedido, DMA ATA, PIC/APIC routing para IRQ14/15, nem correlacao real de conclusao ATA com `request_id`. Essas integracoes ficam para a proxima etapa; nao devem ser consideradas concluidas aqui.

## Validacao

- `scripts/test-c3145-beos-async-irq-completion.py` verifica os contratos estaticos da nova infraestrutura e da integracao MSI.
- Testes Rust unitarios incluidos no modulo cobrem publicacao/consumo, protecao contra sobrescrita e independencia por vetor.
- Contratos estaticos nao substituem `cargo test`, compilacao bare-metal, `make iso` ou teste QEMU no ambiente Rust do projeto.
