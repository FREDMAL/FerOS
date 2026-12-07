# C3.75 — auditoria de proveniência estrutural do mapa Multiboot2

## Evidência de entrada (Surface Go / C3.74)
O mapa observado contém 25 entradas. A entrada #10 é `tipo=20`, base `0x8bcde000`, tamanho `0x200000` (2 MiB). A C3.74 corretamente a classifica como desconhecida e não utilizável.

## Objetivo
Auditar os metadados da tag Multiboot2 mmap que o kernel recebeu, para distinguir o que é conhecido sobre o formato entregue pelo bootloader do que ainda não sabemos sobre a origem UEFI/firmware do tipo 20.

## Alterações
- Adiciona `mbinfo::mmap_audit`, somente leitura, que informa quantidade de tags mmap, `entry_size`, `version`, entradas completas, bytes residuais, quantidade e soma de bytes de tipos fora de 1..=5.
- Emite linhas `[MMAP-C375]` no log de boot.
- Sinaliza múltiplas tags mmap e payload residual, sem tentar escolher ou mesclar mapas.
- Não altera `mmap_entries`, o alocador, o mapa recebido, nem o comportamento do Monitor.

## Interpretação
A auditoria confirma apenas a estrutura da tag Multiboot2 entregue ao kernel. Ela NÃO identifica o significado do tipo 20, não prova que ele veio diretamente do mapa UEFI e não autoriza acesso físico à região. Para descobrir a origem, ainda será necessário obter o mapa UEFI bruto no estágio do bootloader (ou instrumentar o GRUB/loader para registrar a conversão).

## Segurança
- Tipos fora de 1..=5 continuam desconhecidos, não mapeáveis e não alocáveis.
- Nenhuma leitura do conteúdo da região desconhecida.
- Nenhuma escrita PCI/MMIO/ACPI/VT-d; IOMMU, bus-master, CE e DMA permanecem desativados.
- Não mexer no touchscreen, áudio, bateria, carregamento ou indicadores funcionais do Surface Go.

## Validação
Executar `python3 scripts/test-c375-contracts.py`, a suíte C3.74 e a suíte C3.73. Compilação Rust, ISO e boot físico precisam ser validados no host com a toolchain do projeto; não declarar esses testes aprovados sem execução.
