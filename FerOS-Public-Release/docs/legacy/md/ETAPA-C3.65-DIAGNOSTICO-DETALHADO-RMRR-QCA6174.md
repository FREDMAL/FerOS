# C3.65 — Diagnóstico detalhado RMRR / QCA6174

## Objetivo
Explicar por que cada RMRR é classificada como inválida na auditoria C3.64, exibindo os valores ACPI originais e os motivos de validação sem modificar a plataforma.

## Relatório
`/downloads/wifi-qca6174-iommu-rmrr-detail-c365.txt`

Para cada estrutura RMRR o relatório apresenta:
- offset e tamanho da estrutura;
- flags e segmento PCI;
- BASE e LIMIT brutos de 64 bits;
- extensão calculada, quando não há overflow;
- alinhamento de BASE e LIMIT em 4 KiB;
- ordem BASE <= LIMIT;
- compatibilidade com HOST_ADDRESS_WIDTH;
- cada device-scope bruto: tipo, comprimento, enum_id, start_bus e pares device/function.

## Segurança
Somente leitura ACPI. Não escreve PCI/MMIO, não publica RTADDR, não escreve GCMD, não ativa bus-master, filas CE, firmware ou DMA.

## Interpretação
C3.65 é uma etapa diagnóstica. Ela não corrige automaticamente RMRR, não arredonda endereços e não libera o gate. Os scopes precisam ser correlacionados com a topologia PCI e as regiões reservadas antes de qualquer publicação de tabelas.
