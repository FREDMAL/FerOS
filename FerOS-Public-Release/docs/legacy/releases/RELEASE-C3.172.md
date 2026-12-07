# FerOS C3.172 — enumeração PCI de vídeo

Base: C3.171.

## Alterações
- Scanner PCI ampliado de 8 para 256 números de barramento (0–255).
- Inventário das funções PCI da classe Display Controller (0x03), com BDF, vendor/device e classe/subclasse.
- Identificação específica da Intel HD Graphics 615 (8086:591E), com leitura somente de class, COMMAND e BAR0–BAR2.
- Diagnóstico explícito do modo ativo entregue pelo firmware e da ausência de EDID lido; framebuffer ativo não é tratado como resolução nativa do painel.

## Segurança e limites
- Nenhuma escrita PCI, BAR sizing, DMA, MMIO da GPU, AUX/eDP, GMBUS, backlight ou modeset.
- Esta etapa pode localizar o controlador Intel mesmo se estiver em barramento PCI acima de 7. Ainda não lê o EDID físico nem altera a resolução.
- A leitura EDID real do Surface Go e o driver de link eDP continuam pendentes.

## Validação desta sessão
- Testes estáticos C3.172: 8/8.
- Testes estáticos C3.171: 9/9.
- Testes estáticos C3.170: 8/8.
- Testes estáticos C3.167: 10/10.
- Testes estáticos C3.168: 11/11.
- Rust/cargo não estão disponíveis neste ambiente; não houve compilação, geração de ISO, QEMU ou teste no Surface Go.
