.section .text,"ax"
.code64
.extern feros_x86_64_exception_dispatch

.macro C13_ISR_NOERR n
.global c13_isr\n
c13_isr\n:
    pushq $0
    pushq $\n
    jmp c13_isr_common
.endm

.macro C13_ISR_ERR n
.global c13_isr\n
c13_isr\n:
    pushq $\n
    jmp c13_isr_common
.endm

C13_ISR_NOERR 0
C13_ISR_NOERR 1
C13_ISR_NOERR 2
C13_ISR_NOERR 3
C13_ISR_NOERR 4
C13_ISR_NOERR 5
C13_ISR_NOERR 6
C13_ISR_NOERR 7
C13_ISR_ERR 8
C13_ISR_NOERR 9
C13_ISR_ERR 10
C13_ISR_ERR 11
C13_ISR_ERR 12
C13_ISR_ERR 13
C13_ISR_ERR 14
C13_ISR_NOERR 15
C13_ISR_NOERR 16
C13_ISR_ERR 17
C13_ISR_NOERR 18
C13_ISR_NOERR 19
C13_ISR_NOERR 20
C13_ISR_ERR 21
C13_ISR_NOERR 22
C13_ISR_NOERR 23
C13_ISR_NOERR 24
C13_ISR_NOERR 25
C13_ISR_NOERR 26
C13_ISR_NOERR 27
C13_ISR_NOERR 28
C13_ISR_ERR 29
C13_ISR_ERR 30
C13_ISR_NOERR 31

.global c13_isr_default
c13_isr_default:
    /* 0xFE is an internal sentinel for an unexpected/unhandled vector. */
    pushq $0
    pushq $254
    jmp c13_isr_common

.global c13_isr_spurious
c13_isr_spurious:
    pushq $0
    pushq $255
    jmp c13_isr_common

.global c13_isr_test_64
c13_isr_test_64:
    pushq $0
    pushq $64
    jmp c13_isr_common

.type c13_isr_common, @function
c13_isr_common:
    cld
    pushq %rax
    pushq %rbx
    pushq %rcx
    pushq %rdx
    pushq %rbp
    pushq %rdi
    pushq %rsi
    pushq %r8
    pushq %r9
    pushq %r10
    pushq %r11
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    movq %rsp, %rdi
    movq %rsp, %rbx
    andq $-16, %rsp
    call feros_x86_64_exception_dispatch
    movq %rbx, %rsp
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %r11
    popq %r10
    popq %r9
    popq %r8
    popq %rsi
    popq %rdi
    popq %rbp
    popq %rdx
    popq %rcx
    popq %rbx
    popq %rax
    addq $16, %rsp
    iretq

.section .rodata,"a"
.align 8
.global c13_isr_stub_table
c13_isr_stub_table:
    .quad c13_isr0
    .quad c13_isr1
    .quad c13_isr2
    .quad c13_isr3
    .quad c13_isr4
    .quad c13_isr5
    .quad c13_isr6
    .quad c13_isr7
    .quad c13_isr8
    .quad c13_isr9
    .quad c13_isr10
    .quad c13_isr11
    .quad c13_isr12
    .quad c13_isr13
    .quad c13_isr14
    .quad c13_isr15
    .quad c13_isr16
    .quad c13_isr17
    .quad c13_isr18
    .quad c13_isr19
    .quad c13_isr20
    .quad c13_isr21
    .quad c13_isr22
    .quad c13_isr23
    .quad c13_isr24
    .quad c13_isr25
    .quad c13_isr26
    .quad c13_isr27
    .quad c13_isr28
    .quad c13_isr29
    .quad c13_isr30
    .quad c13_isr31

.section .note.GNU-stack,"",@progbits
