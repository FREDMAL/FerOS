# FerOS C6 — Kernel Process & Address Space

## Entregue nesta etapa

- Identificadores tipados de processo, thread e espaço de endereçamento.
- Modelo inicial de estados e transições de ciclo de vida do processo.
- Tabela de processos estática e limitada por `const N`.
- Descritores de thread e validação de intervalos de stack.
- Descritor e contrato de backend para espaços de endereçamento.
- Contratos de troca de contexto e entrada/retorno de modo usuário.
- Separação explícita entre metadados portáveis e frames de registradores por arquitetura.

## Ainda não implementado

- Criação de processos executáveis a partir de ELF ou outro formato.
- Alocação e mapeamento real de stacks.
- Tabelas de páginas reais e isolamento MMU entre processos.
- Troca real de contexto e salvamento/restauração de registradores.
- Entrada/retorno de modo usuário (ring 3, EL0 ou PL0).
- Syscalls, scheduler integrado e preempção.
- Clonagem de processos e COW integrado ao gerenciamento de páginas.
- Reaproveitamento seguro de PID/TID e limpeza completa de recursos.

Os contratos são a base para os backends x86_64, AArch64 e ARM32. Eles não
significam que os mecanismos de hardware já estejam funcionando.
