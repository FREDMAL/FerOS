# C3.87 — Classificação de scopes DMAR e ANDD

- Parte da C3.86 e preserva suas auditorias anteriores.
- Scope 1: PCI endpoint; scope 2: PCI sub-hierarchy/bridge.
- Scope 3: IOAPIC, com enumeração de source-ID e caminho (inclui dispositivos integrados ao root complex).
- Scope 4: HPET, com source-ID derivado de Start Bus + Path.
- Scope 5: dispositivo ACPI namespace capaz de emitir DMA/MSI; correlaciona Enumeration ID com subestruturas ANDD (tipo 4 da tabela DMAR) e registra source-ID.
- Separa scopes PCI pendentes, caminhos especiais pendentes e agentes ACPI DMA sem ANDD.
- DRHD include_all é reportado somente como candidato declarativo; não prova tradução ativa.
- Não amplia whitelist, não escreve PCI/MMIO, não publica Root/Context, não ativa VT-d, bus-master, CE, firmware ou DMA.
- Relatório: `/downloads/wifi-qca6174-dmar-scope-classification-c387.txt`.

Base técnica: Intel VT-d Architecture Specification Rev. 5.0, seções 8.3.1.1–8.3.1.3 e 8.7. Compilação ISO deve ser confirmada no ambiente de build do usuário.
