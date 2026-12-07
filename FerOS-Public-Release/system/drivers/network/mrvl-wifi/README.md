# wifi_driver — Marvell 88W8897 (Surface Go)

Só identificação do chip e o contrato `WifiOps`; **o rádio não funciona** (falta MMIO no Ring 3, firmware proprietário e pilha 802.11).
Todas as operações devolvem `Err(NoFirmware)`. Ver `docs/legacy/SURFACE-GO.md`.
