# C3.146 — ATA IRQ14/IRQ15 & Asynchronous PIO State Machine

- Instala vetores IDT 0x2E e 0x2F.
- Habilita IRQ14 no PIC legado e a cascata IRQ2; IRQ15 permanece mascarada.
- Handler IRQ14 faz apenas transicao atomica de estado, publica mailbox e pede despertar diferido.
- Adiciona `AtaPioState` com fases comando/interrupcao/conclusao, protecao contra requisicoes sobrepostas e fallback polling.
- A transferência PIO e a validacao BSY/DRQ/ERR permanecem no driver Ring 3. A espera ainda e polling; a suspensão real do driver ate a IRQ fica para etapa posterior.
