# C3.70 — Auditoria de política de leitura PCI QCA6174

## Motivação
O relatório C3.69 mostrou 13 leituras de configuração com erro. A syscall `SYS_PCI_CFG` aplica uma política: permite dispositivos da whitelist e pontes PCI, mas devolve `-13 (EACCES)` para endpoints fora dela. Portanto, esse contador mistura recusas intencionais com falhas reais.

## Alteração
C3.70 classifica separadamente `EACCES`, `ENODEV` e outros erros; relê apenas o QCA6174 e as pontes PCI já permitidas. Não amplia a whitelist e não permite escrita.

## Saída
`/downloads/wifi-qca6174-pci-policy-audit-c370.txt`

## Segurança
Somente leitura. Não escreve PCI/MMIO/VT-d, não publica Root/Context Tables, não altera RTADDR/GCMD, não liga bus-master, não aloca nem inicia DMA. Não usar a contagem de EACCES como justificativa para abrir acesso geral.

## Próximo passo
Se a maioria dos 13 erros for EACCES, isso confirma a política de acesso restrito. Para inventário global completo, criar uma interface separada, estritamente somente leitura, com dados mínimos (BDF, classe, Command e IDs), sem expor BAR/MMIO nem escrita. Só depois continuar a auditoria E820/UEFI, RMRR, agentes DMA, invalidação e fault handling.
