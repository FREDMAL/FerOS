# C3.53 — Auditoria ACPI DMAR/IOMMU do QCA6174

## Resultado esperado
A C3.52 mostrou que ROM, CE0/CE1, isolamento DMA e coerência ainda estão bloqueados. A C3.53 consulta as tabelas ACPI já expostas pelo kernel e procura a tabela `DMAR` (Intel VT-d), sem modificar hardware.

## Implementação
- Novo cartão em Configurações → Rede: **Wi-Fi · auditar IOMMU/DMAR (C3.53)**.
- Enumera tabelas ACPI via `SYS_ACPI_LIST` e lê somente a DMAR via `SYS_ACPI_READ`.
- Valida tamanho e checksum; informa `HOST_ADDRESS_WIDTH`, flags, estruturas DRHD (unidades de remapeamento) e RMRR (regiões reservadas).
- Salva `/downloads/wifi-qca6174-dmar-c353.txt`.

## Segurança e limites
- Não escreve PCI config, BAR/MMIO, registradores VT-d, tabelas de páginas, filas CE ou buffers DMA.
- Não habilita bus-master, não reseta o rádio e não envia BMI/firmware.
- A presença da tabela DMAR não prova que VT-d esteja habilitado nem que o QCA6174 esteja coberto por uma unidade DRHD. Ainda será necessário validar escopos PCI, RMRR, tradução, invalidation e política de falhas antes de ativar DMA.

## Próximo passo após o relatório
Se DMAR existir, implementar parser dos device scopes e conferir se o BDF do QCA6174 está sob uma DRHD; depois desenhar inicialização VT-d isolada. Se DMAR estiver ausente, investigar outra proteção de DMA suportada pelo firmware/plataforma. Não liberar a primeira transação BMI até haver isolamento comprovado.

## Validação desta entrega
O teste estático verifica integração do cartão, leitura ACPI e ausência de operações de escrita/ativação no novo caminho. Compilação Rust/ISO e teste físico devem ser executados no host Fedora do projeto.
