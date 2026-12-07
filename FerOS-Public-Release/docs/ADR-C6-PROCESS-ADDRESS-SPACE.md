# ADR C6 — Processos e espaços de endereçamento

## Decisão

O núcleo mantém metadados portáveis de processo/thread e delega operações
dependentes de MMU, privilégio e registradores a contratos de backend por
arquitetura.

## Regras

1. IDs são inteiros fixos de 64 bits; não são ponteiros.
2. O estado do processo muda somente por transições permitidas.
3. O mapa de memória virtual continua sob responsabilidade do subsistema `mem`.
4. Frames de registradores não fazem parte do ABI compartilhado.
5. Nenhum processo será considerado isolado até existir backend MMU real,
   troca de contexto e entrada em modo usuário testados em hardware/emulador.

## Próxima integração

Integrar tabela de processos com scheduler, allocator de frames, VMA,
page tables por arquitetura, tratamento de page fault e syscall boundary.
