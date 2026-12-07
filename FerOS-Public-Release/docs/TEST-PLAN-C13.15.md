# Teste — FerOS C13.15

No Fedora:
1. `./make-iso.sh`
2. `./make-run.sh`
3. Observe o terminal serial.

Saída esperada quando o framebuffer é válido e o intervalo está livre:
- `[OK] Framebuffer mapping preflight passed`
- `[OK] Framebuffer page tables installed (4 KiB pages)`
- `Mapped pages: ...`
- `[OK] First and last framebuffer pages verified through active page tables`
- `[INFO] Framebuffer pixels were NOT written in C13.15`

Possíveis rejeições seguras:
- `HugePageConflict`: a faixa já está coberta por uma página enorme; não a dividimos
  automaticamente nesta etapa.
- `PoolExhausted`: o pool estático de tabelas acabou.
- `AlreadyMapped`: há uma PTE conflitante no endereço virtual.
- `InvalidAddress`: endereço fora do intervalo canônico baixo suportado.

Se o mapeamento falhar, o kernel deve continuar sem acessar pixels. Não se espera
ainda uma imagem desenhada; o objetivo desta etapa é somente instalar e verificar PTEs.
