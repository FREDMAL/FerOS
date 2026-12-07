# Contratos substituídos

Contratos de etapas cuja decisão foi revertida por uma etapa posterior. Ficam
guardados como histórico e **não** entram em `make contracts` nem em
`make contracts-all`.

| Contrato | Substituído por | Motivo |
|---|---|---|
| `test-c3169-native-display-detection.py` | `tools/contracts/test-c3170-intel-edid-safe-boot.py` | A C3.169 pedia ao GRUB o modo preferido do firmware (`gfxmode=auto`) e tirava o 1024x768 do cabeçalho Multiboot2. No Surface Go isso não entregou um framebuffer válido (tela escura); a C3.170 restaurou a estratégia da C3.168 (modos explícitos 1800x1200, 1920x1280 e fallback 1024x768, pedido Multiboot2 1024x768x32) e passou a ler o EDID pelo driver Intel. |
