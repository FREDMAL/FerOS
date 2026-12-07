# Fer C3.59 — Correlação do caminho PCI com DMAR (QCA6174)

## Evidência de entrada
A execução C3.57 no Surface Go encontrou o endpoint `0000:01:00.0` e três pontes PCI em `00:1c.0`, `00:1c.3` e `00:1c.6`. A ponte `00:1c.0` declara `primary=0`, `secondary=1`, `subordinate=1`, sendo candidata a cobrir o barramento do QCA6174.

A tabela DMAR previamente observada contém DRHD com `include_all=true`, mas essa condição não prova que VT-d esteja ativo, que a unidade esteja operacional ou que o dispositivo esteja isolado.

## Implementação C3.59
Adiciona em Configurações > Rede a ação **Wi-Fi · cruzar caminho PCI com DMAR (C3.59)**. Ela lê a configuração PCI e a tabela ACPI DMAR e compara scopes DRHD/RMRR com o caminho de dois saltos (ponte + endpoint), reportando DRHD include_all e eventuais correspondências exatas.

Saída: `/downloads/wifi-qca6174-dmar-path-c359.txt`.

## Segurança
Somente leitura: não há PCI config write, MMIO, reset, ativação de IOMMU, bus-master, Copy Engine, firmware ou DMA. Um scope correspondente ou `include_all` continua sendo evidência de configuração declarada, não prova de tradução DMA ativa. O gate de DMA permanece fechado.

## Validação nesta sessão
- Testes de contrato: 60/60 verificações de contrato aprovadas.
- `make -n c3-build`: executado como dry-run.
- ZIP: teste de integridade executado.
- Compilação Rust/ISO e teste físico: não executados nesta sessão (toolchain Rust/QEMU não disponível).
