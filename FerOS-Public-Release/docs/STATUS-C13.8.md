# FerOS C13.8 — Local APIC MMIO Mapping

## Objetivo

Mapear somente a página MMIO de 4 KiB do Local APIC xAPIC no endereço físico arquitetural `0xFEE00000`, com atributos uncached, e comprovar leitura dos registradores de ID e versão.

## Implementação

- O bootstrap x86_64 reserva duas tabelas adicionais: um Page Directory e uma Page Table dedicados ao APIC.
- `PDPT[3]` aponta para o diretório dedicado; `PDE[503]` aponta para a tabela de páginas.
- Somente `PTE[0]` é presente: `0xFEE00000 | 0x1B` (Present, Read/Write, PWT e PCD).
- Com o PAT padrão após reset, PCD=1/PWT=1/PAT=0 seleciona o tipo UC.
- O restante do intervalo 3–4 GiB não é mapeado por esse caminho.
- O kernel só desreferencia o endereço se IA32_APIC_BASE, MADT, estado habilitado e modo xAPIC coincidirem com a base fixa mapeada.
- Leituras `volatile` limitadas aos registradores APIC ID (`0x20`) e Version (`0x30`).

## Limitações deliberadas

- A base MMIO do bootstrap está fixa em `0xFEE00000`, o endereço arquitetural padrão. Bases alternativas são recusadas; ainda não há alocador de mapeamentos MMIO dinâmicos.
- O mapeamento é identidade e usa estruturas estáticas de bootstrap, fora do PMM/Buddy. Nenhum frame é alocado ou liberado pelo PMM para o APIC.
- O caminho x2APIC não usa MMIO e é recusado nesta etapa.
- Nenhum registrador APIC é escrito. Sem EOI, timer, LVT, IPI, INIT/SIPI ou ativação de APs.
- O backend genérico `X86PageTables` continua sem implementação geral de map/unmap; esta etapa é um mapeamento específico e restrito no bootstrap.

## Verificação feita no pacote

- `boot.S` montado com GNU `as --64` sem erros.
- Índices confirmados: PDPT=3, PDE=503, PTE=0 para `0xFEE00000`.
- Scripts verificados com `sh -n`.
- Rust/Cargo não estão disponíveis no ambiente de empacotamento; compilação e boot devem ser confirmados no Fedora/QEMU.
