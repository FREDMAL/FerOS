# FerOS C3.169 — Detecção do Display Nativo

Base: C3.168.

Ajusta a seleção inicial de vídeo para tentar primeiro `gfxmode=auto` do GRUB/UEFI GOP e remove a preferência fixa 1024x768 do cabeçalho Multiboot2. Mantém fallback explícito para firmwares sem modo nativo exposto. Ver `docs/C3.169-DETECCAO-DISPLAY-NATIVO.md`.

Teste estático novo: `scripts/test-c3169-native-display-detection.py` (7/7).

Não foi possível compilar Rust, gerar ISO ou testar o boot físico neste ambiente. Confirmar no Surface Go pelo log serial: `[FB] 1800x1200x32` e `[fer] resolucao: tela 1800x1200`.
