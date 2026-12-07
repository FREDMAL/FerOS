# FerOS C13.9 — Quiescent Local APIC Initialization

## Objetivo

Fazer a primeira configuração controlada do Local APIC xAPIC do BSP, mantendo o controlador em estado quiescente. Esta etapa sucede a detecção e a leitura MMIO validadas na C13.8.

## Implementação

- Remove o bit Software Enable do Spurious Interrupt Vector Register (SVR) e configura o vetor espúrio `0xFF`.
- Configura Task Priority Register (TPR) para `0xFF`, bloqueando classes de interrupções fixas.
- Mascara as entradas LVT Timer, Thermal, Performance, LINT0, LINT1 e Error existentes segundo `Max LVT`.
- Faz leitura de retorno (readback) de SVR, TPR e de cada LVT alterado.
- Recusa x2APIC, APIC desabilitado, base física diferente de `0xFEE00000` e versões com layout LVT desconhecido (`Max LVT > 5`).
- Remove o aviso de `unsafe` desnecessário na chamada CPUID.

## Segurança e limites

- Confirma em runtime que a CPU é o BSP e que `RFLAGS.IF=0`; recusa a configuração se qualquer condição não for atendida.
- O SVR permanece com Software Enable = 0: o APIC não entrega interrupções fixas/espúrias ao processador nesta etapa.
- TPR permanece em `0xFF` e todas as LVT conhecidas presentes são mascaradas.
- Não executa `sti`, não programa timer, não escreve EOI, não envia IPI/INIT/SIPI e não inicia APs.
- Se o readback falhar, retorna erro e não tenta habilitar o controlador. O estado fica parcialmente ou totalmente quiescente.
- O tratamento de vetor espúrio dedicado ainda não existe; por isso a habilitação do SVR fica para uma etapa posterior, depois de um handler específico estar pronto.

## Verificação

Verificar no Fedora/QEMU as mensagens de configuração quiescente e a continuidade dos testes ACPI/MADT, PMM, Buddy e IRQ-safe lock. A compilação e o boot devem ser confirmados no ambiente Fedora do usuário.
