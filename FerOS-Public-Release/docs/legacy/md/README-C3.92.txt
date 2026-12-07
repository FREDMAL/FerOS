Fer 0.24.2 — C3.92
Mapa somente leitura dos endpoints PCI com Bus Master ativo, caminhos de pontes e associação declarativa DRHD/RMRR para QCA6174.

Novo relatório no Surface Go:
/downloads/wifi-qca6174-dma-active-drdh-map-c392.txt

A etapa não publica Root/Context Tables, não ativa VT-d, não altera COMMAND e não inicia DMA/CE/firmware. Os dispositivos com Bus Master já ativo são preservados.

Teste estático: python scripts/test-c392-dma-active-drdh-map.py
A compilação e o teste físico ainda precisam ser executados no ambiente do projeto.
