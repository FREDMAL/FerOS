# C3.71 — inventário PCI global e auditoria do mapa de memória de boot

- Adiciona em Configurações → Rede uma ação para listar todas as funções PCI via `SYS_PCI_ENUM`, registrando BDF, vendor/device, classe e resultado de leitura do registrador COMMAND.
- Distingue `EACCES` (política/whitelist), `ENODEV` e outros erros. A enumeração revela apenas identidade/classe; não expõe BARs nem endereços MMIO.
- Durante o boot, o kernel registra as entradas do mapa Multiboot2 fornecido pelo GRUB, conta tipos, rejeita entradas malformadas e detecta sobreposições. Prefixo serial: `[MMAP-C371]`.
- O mapa Multiboot2 é uma representação normalizada entregue pelo bootloader; não é apresentado como mapa UEFI bruto.
- Mantém PCI/VT-d somente leitura; não escreve registradores, não publica tabelas, não habilita bus-master, CE, firmware ou DMA.

## Validação
- Testes de contrato C3.71 adicionados; executar `python3 scripts/test-c3-contracts.py`.
- Build Rust/ISO e boot físico precisam ser verificados no host com toolchain; não presumir sucesso de compilação a partir dos testes estáticos.
