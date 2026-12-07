# C3.84 — classificação EFI Runtime Services e preservação da região

## Correção técnica
O descritor EFI reportado pela C3.83 tem `Type=5`. Na enumeração UEFI, o valor 5 é `EfiRuntimeServicesCode` (não `EfiBootServicesData`; este último é 4). A região deve ser preservada como memória associada a Runtime Services, não recuperada como RAM livre.

## Implementação
- O parser lê `EFI_MEMORY_DESCRIPTOR.Attributes` no offset 32, respeitando `DescriptorSize`.
- O snapshot do kernel preserva os atributos do primeiro descritor que intersecta o alvo.
- A syscall 48 mantém o mesmo número e capability (`CAP_BOOTMAP`), mas o wire format de saída passa de 56 para 64 bytes; kernel e Ring 3 foram atualizados juntos.
- O relatório `/downloads/efi-mmap-audit.txt` agora classifica os tipos EFI conhecidos, imprime `attributes`, informa o bit `EFI_MEMORY_RUNTIME` (bit 63) e verifica se o descritor cobre exatamente a região-alvo.
- Tipos EFI 5 e 6, ou qualquer descritor com `EFI_MEMORY_RUNTIME`, são explicitamente preservados.
- Tag Multiboot2 18 é descrita como marcador de que `ExitBootServices` não foi chamado; ausência do marcador não é tratada como autorização para liberar memória.

## Política de segurança
- Nenhuma região é reclassificada, mapeada, alocada ou liberada.
- Nenhum registrador PCI/VT-d é escrito.
- Bus-master, DMA, CE, reset e envio de firmware permanecem desativados.
- A entrada Multiboot2 tipo 20 continua bloqueada para alocação.
- Touchscreen, áudio, bateria e demais drivers funcionais não foram intencionalmente alterados.

## Testes
- Teste sintético do parser: descritor tipo 5, faixa de 2 MiB e bit `EFI_MEMORY_RUNTIME`.
- Contrato da syscall/ABI de 64 bytes.
- Contrato da classificação de tipo 5 como `EfiRuntimeServicesCode` e da política de preservação.
- Build Rust/ISO e teste físico dependem de ambiente com Rust/Cargo e não são declarados como concluídos.
