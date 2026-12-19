/*
 * FerOS x86_64 — entrada Multiboot2 (32 bits) -> long mode (64 bits).
 *
 * Unifica o boot C13 (mapeamento da pagina xAPIC usado pelo preflight) com o
 * boot do kernel completo herdado da C3.201 (NXE + WP, pilha com pagina de
 * guarda, pilha pintada para medir o pico de uso). As tabelas aqui sao
 * PROVISORIAS: identity map de 0..1 GiB em paginas de 2 MiB, so supervisor,
 * mais a pagina 4 KiB UC da xAPIC em 0xFEE00000. Depois do preflight C13 o
 * Rust (mem::kernel_space / mem::paging) constroi as tabelas definitivas
 * com W^X por pagina e troca o CR3.
 */
.section .multiboot,"a",@progbits
.align 8
multiboot2_header:
    .long 0xE85250D6
    .long 0
    .long multiboot2_header_end - multiboot2_header
    .long -(0xE85250D6 + 0 + (multiboot2_header_end - multiboot2_header))
    /* Tag 5 (framebuffer), flags=1: pedido opcional. 1024x768x32 e o
       fallback seguro; o grub.cfg tenta o modo nativo primeiro. */
    .short 5
    .short 1
    .long 20
    .long 1024                    /* fallback seguro; GRUB cfg tenta 1800x1200 primeiro */
    .long 768
    .long 32
    .long 0                      /* alinhamento de 8 bytes (tags comecam em fronteira de 8) */
    /* Tag final obrigatoria. */
    .short 0
    .short 0
    .long 8
multiboot2_header_end:

/* C22.8: marca para o loader UEFI do FerOS (boot/uefi-loader): "FER64ENT" + endereco da entrada de 64 bits. Fica
   depois do cabecalho Multiboot2 (o GRUB so le o cabecalho), nos primeiros 32 KiB do arquivo. */
.align 8
fer64_entry_marker:
    .ascii "FER64ENT"
    .quad _start64

.section .text.boot,"ax",@progbits
.code32
.global _start
.type _start, @function
_start:
    cli
    cld
    /* Contrato Multiboot2: EAX=magic, EBX=ponteiro da info. O magic e
       validado em Rust (feros_kernel_entry) para poder reportar pela serial. */
    movl %eax, boot_magic
    movl %ebx, boot_info
    movl $boot_stack_top, %esp

    /* Zera PML4, PDPT, PD, PD da APIC e PT da APIC. */
    movl $pml4_table, %edi
    movl $(4096 * 5 / 4), %ecx
    xorl %eax, %eax
    rep stosl

    movl $pdpt_table, %eax
    orl $0x03, %eax
    movl %eax, pml4_table
    movl $pd_table, %eax
    orl $0x03, %eax
    movl %eax, pdpt_table

    /* 512 x 2 MiB = identity map de 0..1 GiB (P|W|PS), apenas supervisor. */
    movl $pd_table, %edi
    movl $0x00000083, %eax
    movl $512, %ecx
1:
    movl %eax, (%edi)
    movl $0, 4(%edi)
    addl $0x200000, %eax
    addl $8, %edi
    loop 1b

    /* C13: caminho 4 KiB dedicado para a pagina MMIO da xAPIC (0xFEE00000),
       PWT+PCD (UC sob o PAT de reset). PDPT[3] cobre 3..4 GiB. */
    movl $apic_page_directory, %eax
    orl $0x3, %eax
    movl %eax, pdpt_table + 24
    movl $apic_page_table, %eax
    orl $0x3, %eax
    movl %eax, apic_page_directory + 4024   /* PDE[503] */
    movl $0xFEE0001B, apic_page_table       /* P|RW|PWT|PCD */

    /* PAE */
    movl %cr4, %eax
    orl $(1 << 5), %eax
    movl %eax, %cr4

    movl $pml4_table, %eax
    movl %eax, %cr3

    /* EFER.LME (bit 8) e EFER.NXE (bit 11) */
    movl $0xC0000080, %ecx
    rdmsr
    orl $((1 << 8) | (1 << 11)), %eax
    wrmsr

    /* Paging + PE + WP (o kernel respeita paginas somente-leitura) */
    movl %cr0, %eax
    orl $((1 << 31) | (1 << 16) | (1 << 0)), %eax
    movl %eax, %cr0

    lgdt gdt64_pointer
    ljmp $0x08, $long_mode_entry

/* C22.8: entrada de 64 bits (loader UEFI do FerOS). O loader ja saiu dos servicos de boot e chega em modo longo,
   com as tabelas de paginas da UEFI (identidade), interrupcoes desligadas, EAX = magic do Multiboot2 e EBX = info
   Multiboot2 (montada por ele, abaixo de 1 GiB). Daqui em diante e o mesmo caminho do Multiboot2: tabelas proprias
   (identidade de 1 GiB + pagina da xAPIC), NXE e WP, GDT do kernel e long_mode_entry. */
.code64
.global _start64
.type _start64, @function
_start64:
    cli
    cld
    movl %eax, boot_magic(%rip)
    movl %ebx, boot_info(%rip)
    leaq boot_stack_top(%rip), %rsp

    leaq pml4_table(%rip), %rdi
    movl $(4096 * 5 / 8), %ecx
    xorl %eax, %eax
    rep stosq

    leaq pdpt_table(%rip), %rax
    orq $0x03, %rax
    movq %rax, pml4_table(%rip)
    leaq pd_table(%rip), %rax
    orq $0x03, %rax
    movq %rax, pdpt_table(%rip)

    leaq pd_table(%rip), %rdi
    movq $0x00000083, %rax
    movl $512, %ecx
3:
    movq %rax, (%rdi)
    addq $0x200000, %rax
    addq $8, %rdi
    loop 3b

    leaq apic_page_directory(%rip), %rax
    orq $0x3, %rax
    movq %rax, pdpt_table + 24(%rip)
    leaq apic_page_table(%rip), %rax
    orq $0x3, %rax
    movq %rax, apic_page_directory + 4024(%rip)
    movq $0xFEE0001B, %rax
    movq %rax, apic_page_table(%rip)

    /* EFER.NXE (LME ja esta ligado: estamos em modo longo) */
    movl $0xC0000080, %ecx
    rdmsr
    orl $(1 << 11), %eax
    wrmsr
    /* CR0.WP; CR4.PAE ja ligado; desliga PGE enquanto troca as tabelas */
    movq %cr4, %rax
    andq $~(1 << 7), %rax
    movq %rax, %cr4
    movq %cr0, %rax
    orq $(1 << 16), %rax
    movq %rax, %cr0
    leaq pml4_table(%rip), %rax
    movq %rax, %cr3

    lgdt gdt64_pointer64(%rip)
    pushq $0x08
    leaq long_mode_entry(%rip), %rax
    pushq %rax
    lretq

long_mode_entry:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    xorw %ax, %ax
    movw %ax, %fs
    movw %ax, %gs

    /* Pinta a pilha (menos a ultima pagina, em uso) para medir o pico depois. */
    cld
    movq $boot_stack_bottom, %rdi
    movq $((boot_stack_top - boot_stack_bottom - 4096) / 8), %rcx
    movabsq $0xA5A5A5A5A5A5A5A5, %rax
    rep stosq

    movq $boot_stack_top, %rsp
    andq $-16, %rsp
    xorq %rbp, %rbp

    /* SysV: EDI=magic, ESI=ponteiro da info Multiboot2. */
    movl boot_magic, %edi
    movl boot_info, %esi
    call feros_kernel_entry

2:
    cli
    hlt
    jmp 2b

.align 8
gdt64:
    .quad 0x0000000000000000
    .quad 0x00AF9A000000FFFF /* 0x08: codigo 64 bits */
    .quad 0x00CF92000000FFFF /* 0x10: dados */
gdt64_end:
gdt64_pointer:
    .word gdt64_end - gdt64 - 1
    .long gdt64
/* C22.8: o lgdt em modo longo le 10 bytes (base de 64 bits) */
.align 8
gdt64_pointer64:
    .word gdt64_end - gdt64 - 1
    .quad gdt64

.section .bss,"aw",@nobits
.align 8
.global boot_magic
boot_magic:
    .long 0
.global boot_info
boot_info:
    .long 0

.align 4096
.global pml4_table
pml4_table:
    .skip 4096
pdpt_table:
    .skip 4096
pd_table:
    .skip 4096
apic_page_directory:
    .skip 4096
apic_page_table:
    .skip 4096

/* Pilha de boot: 256 KiB precedidos por uma pagina de GUARDA que o kernel
 * desmapeia (mem::kernel_space::init_kernel_paging). Estouro => #PF/#DF com
 * diagnostico, em vez de corromper a IDT. */
.align 4096
.global boot_stack_guard
boot_stack_guard:
    .skip 4096
.global boot_stack_bottom
boot_stack_bottom:
    .skip 262144
.global boot_stack_top
boot_stack_top:
