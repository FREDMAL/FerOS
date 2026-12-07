# C3.73 — auditoria estrutural do mapa Multiboot2

## Objetivo
Auditar as entradas do mapa de memória capturado na C3.71 e exposto ao Monitor na C3.72, sem modificar o mapa nem acessar conteúdo de memória física.

## Verificações adicionadas
- Intervalos tratados como faixas semiabertas `[base, base + len)`.
- Tamanho zero.
- Overflow em `base + len` usando `checked_add`.
- Tipos Multiboot2 conhecidos (1 a 5) e contagem de tipos desconhecidos.
- Ordem crescente dos endereços-base.
- Sobreposição entre pares de regiões; regiões adjacentes não são consideradas sobrepostas.
- Totais de bytes RAM tipo 1 e reservada/NVS (tipos 2 e 4), com saturação aritmética.

## Saída
O arquivo `/downloads/mapa-memoria-boot.txt` inclui `AUDITORIA_C373` com status e contadores, seguido de uma linha para cada par de regiões sobrepostas.

## Segurança
- Auditoria somente leitura, puramente estrutural de cópias `{base,len,type}` entregues pelo Multiboot2.
- Não é auditoria do mapa UEFI bruto nem prova de que toda a memória física foi descrita.
- Não lê nem mapeia regiões físicas.
- Não altera ACPI/PCI/MMIO, não publica Root/Context tables, não escreve RTADDR/GCMD, não ativa IOMMU, não habilita bus-master, não inicia DMA nem CE e não carrega firmware.
- Nenhuma alteração em touchscreen, áudio, bateria, carregamento ou drivers existentes.

## Testes
- `python3 scripts/test-c373-contracts.py`
- `python3 scripts/test-c372-contracts.py`
- `python3 scripts/test-c3-contracts.py`
- Testes Rust da função `BootMapAudit` no workspace host, além de build ISO e boot físico no Surface Go, ainda precisam ser executados no host com a toolchain do projeto.

## Validação no Surface Go
1. Compilar e iniciar a imagem com C3.73.
2. Abrir Monitor → Mapa de memória do boot.
3. Abrir Arquivos → Downloads → `mapa-memoria-boot.txt`.
4. Enviar o relatório completo para confirmar o resultado real das 25 regiões.
