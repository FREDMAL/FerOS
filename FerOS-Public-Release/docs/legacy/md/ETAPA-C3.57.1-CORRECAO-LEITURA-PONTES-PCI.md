# C3.57.1 — correção da topologia PCI do QCA6174

## Problema encontrado
A C3.57 tentava enumerar pontes com `SYS_PCI_CFG`, mas o kernel aplicava a lista de dispositivos permitidos também às leituras de configuração. Como as pontes não são endpoints dessa lista, suas leituras retornavam erro e a varredura não conseguia encontrá-las. O resultado C3.58 (65522 funções tentadas, zero pontes) é compatível com esse bloqueio.

## Correção
`SYS_PCI_CFG` agora permite ler configuração PCI de: (1) dispositivos já autorizados; ou (2) funções cuja classe PCI seja bridge PCI-to-PCI (base 06, subclass 04). A permissão é somente para leitura e não é reutilizada por `pci_target`, `SYS_PCI_FIND`, escrita de configuração, BAR/MMIO ou bus-master.

## Segurança
Não há escrita em PCI config, BAR/MMIO, reset, IOMMU, bus-master, publicação de filas CE, firmware ou DMA. A leitura de pontes é necessária para cruzar os scopes DMAR com o caminho PCI, mas não prova que o IOMMU esteja ativo nem autoriza inicializar o rádio.

## Como testar no Surface Go
1. Inicialize a C3.57.1.
2. Abra **Configurações → Rede → Wi-Fi · topologia de pontes PCI (C3.57)**.
3. Abra `/downloads/wifi-qca6174-pci-topology-c357.txt` e envie o relatório completo.

Resultado esperado: identificar uma ou mais pontes com `secondary`/`subordinate` cobrindo o barramento `01`, ou registrar explicitamente que nenhuma ponte foi acessível mesmo após a correção.

## Validação desta sessão
Os testes estáticos e a integridade do ZIP serão executados nesta sessão. Compilação Rust, geração de ISO e teste físico no Surface Go dependem do ambiente do usuário e não serão declarados como executados aqui.
