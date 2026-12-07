# ADR-0002: Core Contracts

Status: Aceito para C2 (contrato inicial, sujeito a revisão antes de congelar ABI).

## Decisão
Definir contratos binários com larguras fixas e separar ABI, capabilities,
IPC, pacote e UI em crates SDK distintos.

## Consequências
- Layouts independem do tamanho de ponteiro da CPU.
- O kernel valida capabilities e mensagens; o SDK apenas descreve os contratos.
- O protocolo IPC inicial limita payload inline a 4096 bytes.
- O formato de pacote ainda não está congelado: magic e versão são marcadores
  iniciais, não uma especificação completa de assinatura/manifesto.
