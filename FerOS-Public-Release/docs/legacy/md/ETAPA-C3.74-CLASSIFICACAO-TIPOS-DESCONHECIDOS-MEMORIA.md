# C3.74 — classificação conservadora de tipos desconhecidos do mapa de memória

## Evidência do Surface Go
O relatório C3.73 contém 25 entradas e uma região `tipo=20`, base `0x8bcde000`, tamanho `0x200000` (2 MiB). O conjunto padrão de tipos de memória Multiboot2 é 1 a 5. O significado de 20 não é inferido nem convertido para RAM.

## Alterações
- Separa no relatório RAM tipo 1, reservada tipo 2, ACPI reclaim tipo 3, ACPI NVS tipo 4, memória defeituosa tipo 5 e tipos desconhecidos.
- Adiciona `unknown_bytes` e lista de índices/tipos/tamanhos desconhecidos na auditoria.
- O relatório `mapa-memoria-boot.txt` usa `AUDITORIA_C374` e lista cada tipo desconhecido com a política `NAO_MAPEAR_NEM_ALOCAR`.
- Corrige o resumo anterior que somava tipos 2 e 4 no mesmo campo `reservada_NVS`; agora as categorias são independentes.
- A tela Monitor separa reservada e NVS e mostra a quantidade desconhecida.
- Teste garante que `ram_regions()` devolve exclusivamente entradas tipo 1, excluindo explicitamente tipo 20.

## Política de segurança
- Tipos 1..=5 são reconhecidos conforme Multiboot2. Qualquer outro tipo permanece desconhecido e não utilizável.
- Não se tenta ler o conteúdo físico da região desconhecida.
- Não se altera o mapa recebido do bootloader, não se mapeia a região e não se entrega ao alocador.
- Nenhuma escrita PCI/MMIO/ACPI/VT-d; IOMMU, bus-master, CE, firmware e DMA continuam desativados.
- Esta etapa não identifica a origem firmware/UEFI do tipo 20; isso exige evidência adicional do bootloader ou mapa UEFI bruto.

## Validação
Executar `python3 scripts/test-c374-contracts.py` e a suíte existente `python3 scripts/test-c373-contracts.py`. Testes Rust e build/ISO devem ser executados no host com a toolchain do projeto; não declarar compilação ou boot físico aprovados sem essa execução.
