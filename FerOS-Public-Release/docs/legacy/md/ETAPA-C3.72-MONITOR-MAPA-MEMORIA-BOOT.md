# C3.72 — mapa de memória do boot no Monitor

## Objetivo
Expor no aplicativo Monitor o mapa Multiboot2 que o kernel já captura na C3.71. O usuário não precisa acessar console serial nem procurar o prefixo `[MMAP-C371]`.

## Implementação
- `kernel/src/bootmap.rs` mantém snapshot fixo de até 64 entradas, copiado uma vez no boot.
- Syscalls 44/45 (`boot_mmap_count` e `boot_mmap_entry`) expõem somente contagem e registros `{base,len,type}`.
- As duas syscalls exigem `CAP_BOOTMAP`; a syscall de entrada valida o buffer Ring 3 inteiro antes de copiar 24 bytes.
- O Fer lê o snapshot ao iniciar, mostra resumo e as primeiras regiões no app Monitor.
- O relatório completo é gravado em `/downloads/mapa-memoria-boot.txt`.
- O mapa é o mapa normalizado Multiboot2 entregue pelo GRUB; não é apresentado como mapa UEFI bruto.

## Segurança e limites
- Apenas leitura de uma cópia feita durante o boot.
- Não mapeia regiões físicas, não lê conteúdo das regiões, não altera ACPI/PCI/MMIO.
- Não publica Root/Context tables, não escreve RTADDR/GCMD, não ativa IOMMU, bus-master, CE, firmware ou DMA.
- `CAP_BOOTMAP` ausente ou mapa indisponível resulta em mensagem explícita no relatório.

## Validação
- `python3 scripts/test-c372-contracts.py`
- `python3 scripts/test-c3-contracts.py`
- Build Rust/ISO e teste no Surface Go ainda precisam ser executados no host com toolchain instalado. O ambiente desta execução não possui `cargo`/`rustc`; portanto, não declarar build ou boot físico como aprovados.

## Teste no Surface Go
1. Instalar/bootar a imagem C3.72 compilada no host.
2. Abrir o app **Monitor** (ícone verde).
3. Verificar a seção **Mapa de memória do boot (Multiboot2)**.
4. Abrir Arquivos → Downloads → `mapa-memoria-boot.txt` e enviar o conteúdo/foto.
5. Confirmar que PCI/IOMMU/DMA continuam sem alterações.
