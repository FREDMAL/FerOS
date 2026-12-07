# C3.72

- Adicionado snapshot somente-leitura do mapa Multiboot2 no kernel.
- Adicionadas syscalls 44/45 protegidas por CAP_PCI para consultar contagem e entradas do mapa.
- O app Monitor mostra o resumo do mapa de boot e algumas regiões representativas.
- O Fer exporta o relatório completo para `/downloads/mapa-memoria-boot.txt`.
- DMA, bus-master, CE, firmware e ativação VT-d permanecem desligados.
- Testes de contrato estáticos aprovados; build Rust/ISO e boot físico pendentes porque o ambiente não tem cargo/rustc.
