Fer v0.24.1 — C3.64 Auditoria RMRR/scopes QCA6174

Base: pacote C3.63 enviado pelo usuário.
Nova ação: Configurações > Rede > Wi-Fi · auditar RMRR e scopes (C3.64).
Relatório: /downloads/wifi-qca6174-iommu-audit-c364.txt

Procedimento:
1. Inicialize este pacote no Surface Go.
2. Execute primeiro C3.63 (Preparar tabelas IOMMU).
3. Sem reiniciar, execute C3.64 (Auditar RMRR e scopes).
4. Envie o relatório C3.64.

C3.64 somente lê PCI/ACPI/registradores via API RO existente.
Não publica RTADDR, não escreve GCMD, não ativa IOMMU, bus-master, CE ou DMA.

Validação local:
- scripts/test-c3-contracts.py: 60 testes unittest aprovados + contratos estáticos C3.64 aprovados.
- scripts/setup-c3-host.sh: sintaxe bash aprovada.
- make -n c3-build: dry-run aprovado.
- Compilação Rust/ISO e teste físico: não executados neste ambiente.
