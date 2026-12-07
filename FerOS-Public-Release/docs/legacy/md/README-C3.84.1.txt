Fer v0.24.2 — Etapa C3.84.1
Correcao de compilacao da auditoria EFI Runtime Services.
Adicionado first_intersection_attributes: u64 ao snapshot EfiAudit.
ABI da syscall 48 permanece em 64 bytes.
Regiao 0x8bcde000..0x8bede000 continua protegida.
Sem alteracao de PCI/VT-d, DMA, bus-master, CE, reset ou firmware.
Testes estaticos: 8/8 C3.84 e 60/60 contratos principais.
Build ISO e teste fisico ainda precisam ser confirmados no host.
