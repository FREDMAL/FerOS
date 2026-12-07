# FerOS C9 — Interrupt & Timer Architecture

## Entregue nesta etapa

- Tipos comuns de vetor, contexto de interrupção e tabela estática de handlers.
- Contrato de dispositivo de timer com configuração, leitura monotônica,
  deadline e acknowledge.
- Contador lógico de ticks.
- Contrato comum de inicialização, habilitação, desabilitação e EOI.
- Modelo de metadados de IDT gate x86_64 com validação de DPL/IST.
- Frame de interrupção x86_64 e constantes iniciais de vetores.
- Slots e frame de exceção AArch64.
- Tipos de exceção e frame ARMv7-A.
- Adaptador para o Scheduler C7 sinalizar solicitação de reescalonamento.

## Ainda não implementado

- IDT real, instrução LIDT e stubs assembly x86_64.
- VBAR_EL1 real, tabela de vetores e stubs assembly AArch64.
- Vetor físico ARM32, modos bancados e stubs assembly.
- Drivers PIT, LAPIC timer, HPET, ARM Generic Timer ou timers SoC.
- Controladores APIC, GICv2/v3 ou controladores SoC.
- Mask/unmask/EOI ligados a hardware.
- Salvamento/restauração completo de registradores e estado SIMD/FPU.
- Retorno de exceção e troca de contexto a partir de interrupções.
- Preempção real, SMP e sincronização de handlers.
- Testes em QEMU ou hardware.

## Regra de integração

O handler do timer apenas sinaliza `PreemptionRequest::Reschedule`.
A troca de contexto não deve ocorrer ingenuamente dentro do handler: o backend
precisa definir frame, pilha, máscara de interrupções, EOI e retorno de exceção.

## Próxima integração

Implementar primeiro uma plataforma-alvo completa (por exemplo x86_64 em QEMU):
boot, IDT, PIC/APIC, timer, ISR, EOI e troca de contexto. Depois portar os
contratos para AArch64 e ARM32 com seus controladores e timers específicos.
