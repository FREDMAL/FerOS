Fer v0.24.1 — C3.65 Diagnóstico detalhado RMRR/QCA6174

Instalação: substituir a árvore do projeto pela árvore deste pacote e compilar pelo pipeline habitual.

No Surface Go:
1. Inicializar o Fer normalmente.
2. Configurações → Rede.
3. Executar “Wi-Fi · diagnóstico detalhado RMRR (C3.65)”.
4. Enviar /downloads/wifi-qca6174-iommu-rmrr-detail-c365.txt.

C3.65 somente lê a tabela ACPI DMAR. Não publica Root Table, não escreve GCMD, não ativa IOMMU, bus-master, CE, firmware ou DMA.
