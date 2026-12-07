# C3.51 — Sincronização de propriedade DMA CE7 QCA6174

## Objetivo
Preparar e exercitar a API explícita de transferência de propriedade entre CPU e dispositivo para os descritores e buffers CE7.

## Alterações
- `sync_for_device`: compiler Release fence, CLFLUSH por linha, MFENCE interno e SFENCE final.
- `sync_for_cpu`: MFENCE, CLFLUSH por linha e compiler Acquire fence.
- Novo cartão em Configurações → Rede executa as duas direções sobre SRC descriptor, DST descriptor, TX buffer e RX buffer.
- Diagnóstico em `/downloads/wifi-qca6174-dma-sync-c351.txt`.

## Segurança e limitações
Não há escrita BAR/MMIO, reset, habilitação de bus-master, publicação de filas ou DMA real. CLFLUSH/barreiras validam somente o caminho CPU; não demonstram coerência do root-complex PCIe. A próxima etapa ainda depende de confirmar a semântica do controlador DMA e então fazer um teste mínimo de transferência BMI, com timeout e recuperação.

## Validação
Validar ZIP, patch e contratos estáticos. Compilação Rust/ISO/QEMU só será declarada se efetivamente executada neste ambiente.
