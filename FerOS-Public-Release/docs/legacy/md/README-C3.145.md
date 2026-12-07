# FerOS C3.145

Fundacao de conclusao IRQ-safe para I/O orientado a eventos. O handler apenas publica eventos atomicos em mailboxes por vetor; o escalonador consome os eventos em contexto diferido. A integracao preserva o caminho MSI/`irq_wait` ja existente.

**Nota:** o ATA continua PIO/polling em Ring 3. IRQ14/15, DMA e submissao ATA assíncrona real ainda nao fazem parte desta etapa.

Validacao estatica: `python3 scripts/test-c3145-beos-async-irq-completion.py`.
