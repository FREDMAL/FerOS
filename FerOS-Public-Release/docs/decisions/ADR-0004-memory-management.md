# ADR-0004: Memory Management Architecture

Status: baseline estrutural C4.

- PMM usa bitmap externo para funcionar antes da existência de heap.
- VMM separa validação comum da escrita de page tables específica de CPU.
- MMIO e DMA definem validação comum, deixando operações de hardware para backends.
- Heap começa como bump allocator; alocador com liberação fica para etapa posterior.
- Endereços comuns usam u64; limites de 32 bits são verificados explicitamente.
