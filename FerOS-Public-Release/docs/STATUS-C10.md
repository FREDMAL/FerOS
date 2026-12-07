# FerOS C10 — First Bootable Kernel & x86_64 Platform

## Entregue nesta etapa

- Pacote de boot x86_64 separado em `boot/x86_64`.
- Cabeçalho Multiboot2 e stub de entrada em assembly.
- Transição inicial de protected mode 32-bit para long mode 64-bit.
- GDT mínima para código/dados em long mode.
- Page tables iniciais com identity map de 1 GiB em páginas de 2 MiB.
- Stack inicial de boot.
- Entrada Rust `feros_kernel_entry`.
- Inicialização de serial COM1 e mensagens de diagnóstico.
- Configuração GRUB e script de build ISO.

## Estado de validação

A estrutura e os arquivos foram verificados estaticamente. A compilação do
binário, validação pelo `grub-file`, criação da ISO e execução no QEMU precisam
ser realizadas em ambiente com Rust target, GRUB, xorriso e QEMU instalados.
Não declarar o boot funcional até observar a mensagem `FerOS C10 iniciou com sucesso`
no serial do QEMU.

## Limitações técnicas

- O boot usa Multiboot2/GRUB, não UEFI nativo.
- O mapeamento inicial cobre apenas 0..1 GiB e usa páginas grandes de 2 MiB.
- Não há parsing do Multiboot2 info structure, detecção de memória ou framebuffer.
- A IDT ainda não é carregada; interrupções permanecem desabilitadas.
- Não há timer, APIC, tratamento de exceções, PMM/VMM integrado ou scheduler real.
- O kernel encerra em `cli; hlt`; ainda não executa tarefas.
- O projeto C10 é um primeiro bring-up x86_64. AArch64 e ARM32 permanecem
  preservados, mas não ganham boot funcional nesta etapa.

## Próximo passo

Validar o ISO em QEMU e corrigir eventuais problemas de toolchain/linker/boot.
Depois implementar IDT e exceções x86_64, parser Multiboot2 e mapa de memória
real, antes de ativar timer e multitarefa.
