# C3.85 — Auditoria VT-d e agentes PCI DMA

- Parte da base C3.84.2, preservando a auditoria EFI Runtime Services.
- Novo relatório `/downloads/wifi-qca6174-vtd-dma-audit-c385.txt`.
- Leitura whitelist dos registradores VT-d já autorizados pelo kernel: VER, CAP, ECAP, GCMD, GSTS, RTADDR, CCMD e FSTS.
- Decodifica capacidade básica, estado TE/TES, endereço da Root Table, busy de invalidação e flags de falha.
- Cruza inventário PCI global com o estado COMMAND/bus-master quando a whitelist permite leitura.
- Adiciona ação em Ajustes > Rede.

## Segurança
Somente leitura. Não aloca nem publica tabelas, não escreve PCI/MMIO/VT-d, não altera GCMD, não ativa bus-master, CE, DMA, reset ou firmware. A saída do relatório não autoriza a etapa de ativação.

## Validação
Testes estáticos de contrato e integridade do ZIP. Compilação precisa ser confirmada no ambiente Rust do usuário.
