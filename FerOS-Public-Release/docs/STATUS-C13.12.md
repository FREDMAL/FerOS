# FerOS C13.12 — Controlled IDT Software Interrupt Dispatch

## Objetivo
Validar o caminho completo IDT -> stub Assembly -> dispatcher Rust -> IRETQ
usando o vetor reservado de teste `0x40`, sem depender de timer ou de uma
interrupção entregue pelo hardware.

## Implementação
- IDT[0x40] recebe um stub dedicado `isr_test_64`.
- O stub normaliza o frame e reutiliza a rotina Assembly comum.
- O dispatcher incrementa um contador atômico sem logging e sem locks.
- O teste executa `INT 0x40` com RFLAGS.IF=0.
- A rotina verifica que o contador aumentou exatamente uma vez e que IF
  permaneceu desabilitado após IRETQ.
- O handler não envia EOI: uma instrução INT de software não é uma entrega
  pelo Local APIC.

## Limites
- Não testa IPI/self-IPI nem entrega física do Local APIC.
- Não executa STI e não habilita interrupções externas.
- Não desmascara LVT, não configura timer, IOAPIC ou PIC.
- APs permanecem offline.
- Vetores não reservados continuam apontando para o handler fail-safe.

## Próxima etapa
C13.13 pode preparar um self-IPI xAPIC controlado, depois de uma política
explícita de IF/TPR, EOI e isolamento das fontes externas.

## Trilha gráfica
A primeira tela gráfica será uma etapa separada iniciada pelo framebuffer e
boot animation, após a estabilização do caminho básico de interrupções.
Não é simulada nesta etapa serial.
