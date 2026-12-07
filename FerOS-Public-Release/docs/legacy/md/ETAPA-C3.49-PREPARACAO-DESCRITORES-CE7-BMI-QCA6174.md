# C3.49 — Preparação de descritores CE7/BMI QCA6174

- Adiciona validação dos offsets CE7 SRC/DST e buffers TX/RX no plano C3.47.
- Codifica descritores de 8 bytes (endereço u32, tamanho u16, flags u16), little-endian.
- Novo cartão em Configurações → Rede: Wi-Fi · preparar descritores CE7/BMI (C3.49).
- Aloca arena física contígua, escreve um descritor de sondagem e payload `BMI!` apenas na RAM do host, aplica `sfence` e barreira do compilador e confere readback CPU.
- Não mapeia BAR, não escreve MMIO, não habilita bus-master, não publica filas e não inicia DMA.
- `sfence` ordena stores da CPU; não substitui validação de coerência/cache no caminho DMA real. A coerência do dispositivo ainda precisa ser verificada antes de publicar anéis.
- Diagnóstico: `/downloads/wifi-qca6174-dma-prep-c349.txt`.

## Limitações de validação
Compilação Rust, ISO e teste no Surface Go dependem do ambiente de build do usuário; não foram executados aqui.
