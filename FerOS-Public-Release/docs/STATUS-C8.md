# FerOS C8 — Architecture Context Switching

## Entregue nesta etapa

- Frame de contexto inicial x86_64 com registradores callee-saved, RIP/RSP,
  RFLAGS e campos para bases FS/GS.
- Frame AArch64 com X19–X29, LR, SP, PC, PSTATE e TPIDR_EL0.
- Frame ARM32 com R4–R11, SP, LR, PC e CPSR.
- Construtores iniciais de contexto de kernel com validação básica de endereço
  e alinhamento de stack.
- Contrato comum `ContextSwitch` para salvar/restaurar frames específicos.
- Backend placeholder que retorna erro explícito em vez de simular sucesso.
- Mantido o contrato antigo consumido pelo scheduler C7.

## Não implementado

- Rotinas assembly de troca de contexto realmente ligadas ao kernel.
- Salvamento/restauração de todos os registradores de uso volátil conforme
  interrupção/ABI; os frames são apenas um primeiro contrato de kernel.
- Salvamento de FPU/SIMD (x87/SSE/AVX, FP/SIMD AArch64, VFP/NEON ARM32).
- Troca de CR3/TTBR/TTBCR, ASID/PCID e sincronização TLB.
- Mascaramento/restauração de interrupções e tratamento de exceções.
- Mudança de privilégio ring 3 / EL0 / User mode.
- Pilhas de exceção por CPU, IST, banked stacks ARM e integração com ISR.
- Teste em QEMU/hardware ou prova de alternância real de threads.

## Cuidados de ABI

- x86_64: o frame cobre um conjunto inicial de registradores preservados; o
  backend deverá definir o ABI exato, alinhamento antes de chamadas e estado
  de flags.
- AArch64: X19–X29 e LR são representados; o backend deverá decidir a política
  de FP/SIMD e validar SP alinhado a 16 bytes.
- ARM32: o frame representa R4–R11 e estado básico; o backend deverá preservar
  VFP/NEON quando habilitado e tratar corretamente os modos privilegiados.

## Critério de conclusão funcional

C8 só será considerado funcional quando houver rotina de troca por arquitetura,
frame completo conforme a política de interrupção/ABI, integração com scheduler
e timer, e teste em emulador que alterne duas threads sem corromper registradores.
