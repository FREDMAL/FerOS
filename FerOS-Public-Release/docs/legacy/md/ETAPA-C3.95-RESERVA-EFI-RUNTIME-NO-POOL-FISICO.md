# Etapa C3.95 — Reserva EFI Runtime no pool físico

## Base

Continuação da base corrigida C3.94.1. A evidência do Surface Go 1 (C3.84) identificou o intervalo `0x8BCDE000..0x8BEDE000` (2 MiB) como `EfiRuntimeServicesCode`, com `EFI_MEMORY_RUNTIME` ativo.

## Alterações

- Adiciona `mbinfo::efi_runtime_regions`, que extrai descritores EFI do tipo `EfiRuntimeServicesCode` (5), `EfiRuntimeServicesData` (6) e qualquer descritor com o atributo `EFI_MEMORY_RUNTIME`.
- Exige exatamente uma tag EFI mmap, versão de descritor 1, stride entre 40 e 4096 bytes, payload integral e intervalos sem overflow.
- Se a tag estiver ausente, duplicada, truncada, malformada ou exceder a capacidade, a seleção automática do pool é recusada e permanece o pool estático `.bss`.
- Integra os intervalos EFI Runtime à lista de reservas entregue a `plan_pool`; aumenta a capacidade da lista para 128 intervalos.
- Registra no serial cada intervalo `EFI_RUNTIME_RESERVED` e os limites do pool aprovado.
- Adiciona testes unitários para extração de Runtime Code/Data, atributo Runtime, falha fechada e exclusão de uma região Runtime que esteja dentro de RAM tipo 1.

## Segurança / limites

- Não altera os descritores EFI nem reclassifica o mapa Multiboot2 original.
- Não mapeia, aloca ou escreve na região Runtime.
- Não cria nem publica tabelas Root/Context VT-d.
- Não escreve RTADDR, GCMD, CCMD ou PCI COMMAND.
- Não ativa bus-master, DMA, Command Engine, firmware ou reset do QCA6174.
- Esta etapa não comprova isolamento DMA; apenas impede que descritores EFI Runtime entrem no pool físico automático.

## Validação

Executar `python3 scripts/test-c395-efi-runtime-reservation.py` e os testes existentes C3.91–C3.94. Testes estáticos não substituem compilação Rust, boot nem validação física no Surface Go 1.
