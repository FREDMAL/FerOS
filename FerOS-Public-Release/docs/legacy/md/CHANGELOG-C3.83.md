# C3.83

- Exportada a auditoria EFI Multiboot2 tag 17 para `/downloads/efi-mmap-audit.txt`.
- Adicionada syscall somente-leitura 48, protegida por `CAP_BOOTMAP`.
- Snapshot captura descritores EFI no boot sem reter ponteiros para memoria Multiboot2.
- Mantida a politica de nao mapear/nem alocar a regiao desconhecida de 2 MiB.
- Nenhuma ativacao de PCI bus-master, DMA, CE ou firmware.
