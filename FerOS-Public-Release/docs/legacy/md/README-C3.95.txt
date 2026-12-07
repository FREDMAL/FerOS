Fer 0.24.2 — Etapa C3.95
Reserva de EFI Runtime no pool físico (QCA6174 / Surface Go 1)

Base: C3.94.1 corrigida.
Mudança: o pool automático exclui todos os descritores EFI Runtime Services
(EfiRuntimeServicesCode/Data e EFI_MEMORY_RUNTIME). Mapa EFI ausente, duplicado
ou malformado bloqueia o pool automático e mantém o fallback .bss.

Validação estática: scripts/test-c395-efi-runtime-reservation.py (10/10),
C3.89 (16/16), C3.90 (14/14), C3.91 (15/15), C3.92 (17/17),
C3.93 (12/12), C3.94 (11/11).

Limitação: compilação Rust e boot físico não foram executados neste ambiente
(Cargo indisponível). Nenhum Root/Context VT-d foi publicado; nenhum registrador
PCI/VT-d foi escrito; bus-master, DMA, CE, firmware e reset permanecem desligados.
