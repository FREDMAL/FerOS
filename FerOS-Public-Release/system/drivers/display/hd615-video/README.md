# video_driver — Intel HD Graphics 615 (Surface Go)

Lógica de registradores da GPU (PCI 8086:591E): identifica o chip, decodifica a BAR0, **adota o modo deixado pelo firmware**
no plano 1 do pipe A e faz **flip** de superfície. Testado no host com uma GPU falsa; **nunca rodou na GPU real**.
Não faz modeset nem plano com tiling. Ver `docs/legacy/SURFACE-GO.md`.
