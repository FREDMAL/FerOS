# C3.86 — Auditoria global de isolamento PCI/DMAR

- Parte da C3.85; mantém a auditoria VT-d e os recursos existentes do Surface Go.
- Inventaria funções via SYS_PCI_ENUM, preservando a whitelist para leituras COMMAND.
- Distingue endpoints com bus-master ativo de pontes PCI com bit de encaminhamento ativo.
- Lê somente os números de barramento das pontes pela rota read-only já autorizada.
- Correlaciona scopes DRHD/RMRR com as identidades PCI enumeradas e registra hops não resolvidos.
- Não amplia a whitelist, não escreve PCI/MMIO, não publica Root/Context, não ativa VT-d, bus-master ou DMA.
- Relatório: `/downloads/wifi-qca6174-pci-isolation-c386.txt`.

Validação executada: testes estáticos C3.86 e testes de regressão existentes. Compilação Rust/ISO depende do ambiente do usuário e deve ser confirmada com `make iso`.
