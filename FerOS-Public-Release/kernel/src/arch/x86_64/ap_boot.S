/*
 * C3.129: partida dos APs (os outros processadores).
 *
 * O BSP copia o trecho ap_tramp_start..ap_tramp_end para uma pagina livre abaixo de 1 MiB (P) e preenche os campos
 * do fim (enderecos absolutos baseados em P, CR3 provisorio, pilha, argumento e destino). O SIPI acorda o AP em modo
 * real com CS = P >> 4, IP = 0. Daqui: modo real -> protegido (32 bits) -> longo (64 bits) com o mapa PROVISORIO do
 * boot.S (1 GiB em identidade, paginas de 2 MiB sem NX), salto para ap_long_entry (no .text do kernel), que carrega
 * o CR3 definitivo do kernel e chama ap_rust_main(cpu).
 */
.section .text
.code16
.global ap_tramp_start
ap_tramp_start:
    cli
    cld
    movw %cs, %ax
    movw %ax, %ds
    movzwl %ax, %ebx
    shll $4, %ebx                           /* EBX = P (base fisica do trampolim) */
    lgdtl ap_gdtr - ap_tramp_start
    movl %cr0, %eax
    orl $1, %eax                            /* PE */
    movl %eax, %cr0
    ljmpl *(ap_pm_ptr - ap_tramp_start)

.code32
ap_pm:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movl %cr4, %eax
    orl $(1 << 5), %eax                     /* PAE */
    movl %eax, %cr4
    movl (ap_cr3 - ap_tramp_start)(%ebx), %eax
    movl %eax, %cr3
    movl $0xC0000080, %ecx                  /* EFER: LME e NXE */
    rdmsr
    orl $((1 << 8) | (1 << 11)), %eax
    wrmsr
    movl %cr0, %eax
    orl $((1 << 31) | (1 << 16) | 1), %eax  /* PG, WP, PE */
    movl %eax, %cr0
    ljmpl *(ap_lm_ptr - ap_tramp_start)(%ebx)

.code64
ap_lm:
    movl %ebx, %ebx                         /* zera a metade alta (indefinida na troca de modo) */
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movq (ap_stack - ap_tramp_start)(%rbx), %rsp
    movq (ap_arg - ap_tramp_start)(%rbx), %rdi
    movq (ap_entry - ap_tramp_start)(%rbx), %rax
    jmpq *%rax

.align 8
ap_gdt:
    .quad 0
    .quad 0x00CF9A000000FFFF                /* 0x08 codigo 32 bits */
    .quad 0x00CF92000000FFFF                /* 0x10 dados */
    .quad 0x00AF9A000000FFFF                /* 0x18 codigo 64 bits */
.global ap_gdtr
ap_gdtr:
    .word 31
    .long 0                                 /* P + (ap_gdt - ap_tramp_start) */
.global ap_pm_ptr
ap_pm_ptr:
    .long 0                                 /* P + (ap_pm - ap_tramp_start) */
    .word 0x08
.global ap_lm_ptr
ap_lm_ptr:
    .long 0                                 /* P + (ap_lm - ap_tramp_start) */
    .word 0x18
.align 8
.global ap_cr3
ap_cr3:   .quad 0                           /* CR3 provisorio do boot.S (abaixo de 4 GiB) */
.global ap_stack
ap_stack: .quad 0
.global ap_arg
ap_arg:   .quad 0
.global ap_entry
ap_entry: .quad 0
.global ap_tramp_end
ap_tramp_end:

/* Simbolos que o BSP usa para calcular os deslocamentos (relativos a ap_tramp_start). */
.global ap_tramp_gdt
.set ap_tramp_gdt, ap_gdt
.global ap_tramp_pm
.set ap_tramp_pm, ap_pm
.global ap_tramp_lm
.set ap_tramp_lm, ap_lm

/* Ja no .text do kernel (mapeado RX no CR3 definitivo): troca para o CR3 do kernel e entra no Rust. */
.code64
.global ap_long_entry
ap_long_entry:
    movq KERNEL_CR3(%rip), %rax
    movq %rax, %cr3
    andq $-16, %rsp
    call ap_rust_main
1:
    cli
    hlt
    jmp 1b
