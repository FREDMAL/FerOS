Fer v0.24.2 — C3.76 Monitor MMAP-C375

Esta etapa mantém a auditoria estrutural C3.75 e torna seus metadados visíveis no relatório do Monitor:
/downloads/mapa-memoria-boot.txt

O relatório passa a incluir tags, entry_size, version, entradas completas, bytes residuais, tipos desconhecidos e bytes desconhecidos.

Validação executada neste ambiente:
- scripts/test-c373-contracts.py: OK
- scripts/test-c374-contracts.py: OK
- scripts/test-c375-contracts.py: OK
- scripts/test-c376-contracts.py: OK

Limitação: Cargo/Rust não estão instalados neste ambiente. Compilação Rust, ISO e boot no Surface Go ainda precisam ser feitos no host do projeto.

Segurança: somente leitura. A região tipo 20 continua não mapeável e não alocável. Nenhuma ativação de IOMMU, VT-d, bus-master, CE ou DMA.
