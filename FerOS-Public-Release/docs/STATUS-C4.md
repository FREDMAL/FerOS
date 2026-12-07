# FerOS C4 — Memory Management Architecture

- [x] PMM com bitmap, alocação, liberação e reserva de frames.
- [x] Endereços físicos/virtuais com operações verificadas.
- [x] Contrato VMM e validação de alinhamento/permissões.
- [x] Limites de backend de paginação para x86_64, AArch64 e ARM32.
- [x] Heap bump sobre região mapeada pelo chamador.
- [x] Validação de descritores MMIO.
- [x] Validação de restrições DMA.
- [x] Testes unitários dos invariantes principais.
- [ ] Leitura do mapa de memória de firmware.
- [ ] Page tables reais e manutenção de TLB.
- [ ] Heap integrado e sincronizado.
- [ ] Mapeamento MMIO nos backends.
- [ ] DMA/IOMMU e coerência de cache.
- [ ] Testes QEMU e em placas físicas.

C4 não é ainda um kernel inicializável nem implementa MMU real.
