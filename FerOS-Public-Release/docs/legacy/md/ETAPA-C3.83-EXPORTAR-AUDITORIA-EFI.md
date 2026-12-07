# C3.83 — exportacao da auditoria EFI para o Fer

## Objetivo
Disponibilizar ao usuario o resultado da auditoria EFI mmap (Multiboot2 tag 17), antes visivel apenas no console serial, em `/downloads/efi-mmap-audit.txt`.

## Implementacao
- `bootmap::init` captura uma vez o resultado de `mbinfo::efi_mmap_audit` para a faixa observada no Surface Go (`0x8bcde000`, 2 MiB).
- Novo snapshot somente-leitura em atomicos, sem conservar ponteiro para o buffer Multiboot2.
- Nova syscall 48 (`SYS_BOOT_EFI_MMAP_AUDIT`), protegida por `CAP_BOOTMAP`, com validacao de escrita do buffer Ring 3 e wire format inicial de 56 bytes (ampliado para 64 bytes na C3.84).
- Wrapper `nxrt::sys::boot_efi_mmap_audit` decodifica o snapshot.
- O Fer grava `/downloads/efi-mmap-audit.txt` com contagens, tamanho/versao dos descritores, interseccao e estado de integridade.

## Politica de seguranca
- Auditoria estritamente somente-leitura.
- Nenhuma reclassificacao da entrada Multiboot2 tipo 20.
- Nenhum mapeamento ou alocacao dos 2 MiB desconhecidos.
- Nenhuma escrita PCI/VT-d, bus-master, DMA, CE, reset ou envio de firmware.
- O arquivo e diagnostico, nao autorizacao para usar a regiao.

## Testes
- `scripts/test-c383-efi-export.py` cobre contrato de ABI, protecao CAP_BOOTMAP, snapshot e exportacao do arquivo.
- Os testes Python estaticos anteriores devem continuar passando.
- Build Rust/ISO e teste fisico dependem de ambiente Rust/Cargo e execucao no Surface Go; nao sao declarados como aprovados nesta etapa.
