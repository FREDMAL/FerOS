# C3.90 — Auditoria de cobertura de leitura PCI e preservação DMA

## Motivação
O relatório C3.89 do Surface Go identificou 25 funções PCI, 12 leituras de COMMAND permitidas e 13 recusadas pela whitelist. A QCA6174 foi encontrada em `0000:01:00.0`, com bus-master desligado. O inventário global permanece incompleto.

## Implementação
- Adiciona relatório `/downloads/wifi-qca6174-pci-read-coverage-c390.txt`.
- Separa leituras permitidas, recusas `EACCES` e outros erros.
- Lista os BDFs cuja leitura foi recusada, sem tentar ampliar a whitelist.
- Lista dispositivos observados com bus-master ativo, separando bridges e demais funções.
- Confirma o estado observado da QCA6174.
- Mantém o gate bloqueado enquanto houver funções com COMMAND desconhecido ou pré-condições VT-d não satisfeitas.

## Segurança
Somente leitura. Não lê BAR/MMIO, não escreve PCI/VT-d, não aloca nem publica Root/Context, não altera bus-master, não inicia CE, não envia firmware e não executa DMA. Dispositivos ativos e bridges com forwarding devem ser preservados.

## Validação
Os testes estáticos e de integridade do pacote devem ser executados no ambiente de desenvolvimento. Compilação Rust e teste físico no Surface Go não são declarados como concluídos nesta etapa.
