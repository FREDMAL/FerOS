# C3.57 — topologia PCI do QCA6174

## Motivação
A captura C3.56 identificou o QCA6174 em `0000:01:00.0`, DMAR válida, dois DRHD (um `include_all=false` em `0xfed90000` e outro `include_all=true` em `0xfed91000`) e scopes que não correspondem diretamente ao endpoint. A correspondência direta não é suficiente: os scopes podem descrever pontes PCI no caminho.

## Implementação
A C3.57 adiciona uma ação em **Configurações → Rede** que enumera funções PCI (somente leitura), identifica bridges PCI-to-PCI (classe 06/04), lê Primary/Secondary/Subordinate Bus Number e lista as pontes que abrangem o barramento do QCA6174.

Relatório no Fer: `/downloads/wifi-qca6174-pci-topology-c357.txt`.

## Segurança
Não altera PCI command, BAR, MMIO, reset, IOMMU, bus-master, CE, descritores nem DMA. O DRHD `include_all=true` é registrado como candidato amplo, não como prova de isolamento efetivo nem autorização para habilitar DMA. Pela semântica DMAR, a unidade include-all cobre dispositivos que não foram atribuídos a uma unidade DRHD mais específica; é necessário cruzar o caminho e todos os scopes antes de qualquer inicialização IOMMU.

## Como testar
1. Atualize para C3.57 e inicialize o Fer.
2. Abra **Configurações → Rede** e toque em **Wi-Fi · topologia de pontes PCI (C3.57)**.
3. Abra `/downloads/wifi-qca6174-pci-topology-c357.txt` e envie uma foto do relatório completo.

## Limitações de validação desta sessão
A compilação Rust/ISO e o teste no Surface Go não foram executados nesta sessão. A varredura PCI é limitada ao mecanismo de configuração já exposto por `sys::pci_cfg`; não presume que todos os segmentos PCI não-zero estejam acessíveis.
