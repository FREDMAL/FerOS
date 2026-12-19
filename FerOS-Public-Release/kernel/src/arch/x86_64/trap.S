/*
 * Stubs de excecao (vetores 0..31), entrada SYSCALL e transicao kernel <-> Ring 3.
 * C3.129 (SMP): o estado de syscall e por processador, no bloco PerCpu apontado por GS:
 *   %gs:8 pilha do kernel, %gs:16 RSP do usuario, %gs:24 slot da tarefa.
 * Regra do SWAPGS: em Ring 3, GS_BASE = do usuario e KERNEL_GS_BASE = PerCpu; no kernel, o contrario.
 * Toda entrada vinda do Ring 3 (SYSCALL, interrupcao, excecao) faz SWAPGS; toda saida para o Ring 3 tambem.
 */
.code64
.macro ISR_NOERR n
isr\n:
    pushq $0
    pushq $\n
    jmp isr_common
.endm
.macro ISR_ERR n
isr\n:
    pushq $\n
    jmp isr_common
.endm

.section .text
ISR_NOERR 0
ISR_NOERR 1
ISR_NOERR 2
ISR_NOERR 3
ISR_NOERR 4
ISR_NOERR 5
ISR_NOERR 6
ISR_NOERR 7
ISR_ERR 8
ISR_NOERR 9
ISR_ERR 10
ISR_ERR 11
ISR_ERR 12
ISR_ERR 13
ISR_ERR 14
ISR_NOERR 15
ISR_NOERR 16
ISR_ERR 17
ISR_NOERR 18
ISR_NOERR 19
ISR_NOERR 20
ISR_ERR 21
ISR_NOERR 22
ISR_NOERR 23
ISR_NOERR 24
ISR_NOERR 25
ISR_NOERR 26
ISR_NOERR 27
ISR_NOERR 28
ISR_ERR 29
ISR_ERR 30
ISR_NOERR 31
ISR_NOERR 32
ISR_NOERR 46
ISR_NOERR 47
ISR_NOERR 224
ISR_NOERR 240
ISR_NOERR 241
ISR_NOERR 242
ISR_NOERR 255

/* C27.4: vetores 33..255 sem dono. Um toco de 8 bytes por vetor: `call isr_stray` empilha o endereco de retorno no
   lugar do codigo de erro, e dele sai o numero do vetor. Antes esses vetores nao tinham porta na IDT: uma interrupcao
   espuria do PIC (0x27) ou uma que o firmware deixou ligada virava #NP/#GP no kernel e o boot morria calado. */
.align 16
.global isr_stray_stubs
isr_stray_stubs:
.rept 223
    call isr_stray
    .balign 8
.endr
isr_stray:
    pushq %rax                 /* fica no lugar do vetor */
    leaq isr_stray_stubs(%rip), %rax
    negq %rax
    addq 8(%rsp), %rax         /* retorno - isr_stray_stubs = 8*i + 5 */
    shrq $3, %rax
    addq $33, %rax
    movq $0, 8(%rsp)           /* codigo de erro = 0 */
    xchgq %rax, (%rsp)         /* devolve RAX e deixa o vetor */
    jmp isr_common

isr_common:
    testb $3, 24(%rsp)         /* CS do quadro: veio do Ring 3? */
    jz 1f
    swapgs
1:
    pushq %rax
    pushq %rcx
    pushq %rdx
    pushq %rbx
    pushq %rbp
    pushq %rsi
    pushq %rdi
    pushq %r8
    pushq %r9
    pushq %r10
    pushq %r11
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    movq %rsp, %rdi            /* &TrapFrame */
    cld
    call exception_dispatch    /* RAX = quadro que deve ser restaurado (mesmo ou alternativo) */
    testq %rax, %rax
    jz .Lbad_trap_return
    movq %rax, %rsp            /* ponto de troca de quadro; IRQ0 ainda devolve o proprio quadro */
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %r11
    popq %r10
    popq %r9
    popq %r8
    popq %rdi
    popq %rsi
    popq %rbp
    popq %rbx
    popq %rdx
    popq %rcx
    popq %rax
    addq $16, %rsp             /* vetor + codigo de erro */
    testb $3, 8(%rsp)          /* volta para o Ring 3? */
    jz 2f
    swapgs
2:
    iretq
.Lbad_trap_return:
    cli
    ud2

/* ------------------------------------------------------------------ SYSCALL
 * Ordem dos pushes espelhada por process::SyscallFrame:
 * r15,r14,r13,r12,rbp,rbx,r9,r8,r10,rdx,rsi,rdi,rcx,r11,rax.
 * Qualquer alteracao aqui exige atualizar os asserts de offset em process.rs.
 */
.global syscall_entry
.type syscall_entry, @function
syscall_entry:
    swapgs                                  /* GS = bloco PerCpu deste processador */
    movq %rsp, %gs:16                       /* guarda RSP do usuario */
    movq %gs:8, %rsp                        /* pilha confiavel do kernel */
    pushq %rax
    pushq %r11
    pushq %rcx
    pushq %rdi
    pushq %rsi
    pushq %rdx
    pushq %r10
    pushq %r8
    pushq %r9
    pushq %rbx
    pushq %rbp
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    movq %rsp, %rdi            /* &SyscallFrame */
    subq $8, %rsp              /* alinhamento de 16 bytes para a chamada */
    cld
    call syscall_rust
    addq $8, %rsp
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %rbp
    popq %rbx
    popq %r9
    popq %r8
    popq %r10
    popq %rdx
    popq %rsi
    popq %rdi
    popq %rcx                  /* RIP de retorno do usuario */
    popq %r11                  /* RFLAGS do usuario */
    popq %rax                  /* valor de retorno */
    movq %gs:16, %rsp
    swapgs
    sysretq
.size syscall_entry, .-syscall_entry

/* ------------------------------------------------------- entrada em Ring 3
 * UserCtx possui 18 u64: registradores em 0..112, RIP@120, RSP@128,
 * RFLAGS@136. Os offsets sao fixados por asserts em process.rs.
 */
/* i64 enter_ctx(ctx=rdi, cr3=rsi): carrega TODOS os registradores de um UserCtx (layout em
 * process.rs: rax..r15 a cada 8 bytes, rip@120, rsp@128, rflags@136) e entra em Ring 3 por
 * iretq. So "retorna" quando resume_kernel e chamado (saida, falta ou bloqueio). */
.global enter_ctx
.type enter_ctx, @function
enter_ctx:
    /* Salva o RSP de retorno do chamador Rust antes de abandonar sua pilha.
     * ATENCAO C3.9: esse RSP pertence ao chamador/scheduler compartilhado.
     * Portanto esta continuacao so pode ser retomada cooperativamente, depois
     * que o fluxo atual devolveu o controle ao scheduler; nao e um stack Rust
     * independente por tarefa e NAO autoriza preempcao por IRQ. */
    leaq SAVED_CALLER_RSP_BY_TASK(%rip), %rax
    movq %gs:24, %rcx
    movq %rsp, (%rax,%rcx,8)

    /* A continuacao de cada processo tem stack proprio, distinto da pilha TSS/syscall. */
    leaq TASK_CONT_STACK_TOPS(%rip), %rax
    movq (%rax,%rcx,8), %rsp
    testq %rsp, %rsp
    jz .Lbad_task_cont_stack

    pushq %rbx
    pushq %rbp
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    leaq SAVED_KERNEL_RSP_BY_TASK(%rip), %rax
    movq %rsp, (%rax,%rcx,8)
    movq %rsi, %cr3            /* espaco de enderecos do processo (kernel identico em PML4[0]) */
    movq %rdi, %r15            /* r15 = &UserCtx (memoria do kernel, visivel em qualquer CR3) */
    pushq $0x1b                /* SS  = dados de usuario (DPL3) */
    pushq 128(%r15)            /* RSP */
    pushq 136(%r15)            /* RFLAGS (IF=1, IOPL=0) */
    pushq $0x23                /* CS  = codigo de usuario (DPL3) */
    pushq 120(%r15)            /* RIP */
    movq 0(%r15), %rax
    movq 8(%r15), %rbx
    movq 16(%r15), %rcx
    movq 24(%r15), %rdx
    movq 32(%r15), %rsi
    movq 40(%r15), %rdi
    movq 48(%r15), %rbp
    movq 56(%r15), %r8
    movq 64(%r15), %r9
    movq 72(%r15), %r10
    movq 80(%r15), %r11
    movq 88(%r15), %r12
    movq 96(%r15), %r13
    movq 104(%r15), %r14
    movq 112(%r15), %r15       /* por ultimo: r15 era o ponteiro */
    swapgs                     /* GS do usuario daqui em diante */
    iretq
.Lbad_task_cont_stack:
    cli
    ud2
.size enter_ctx, .-enter_ctx

/* ! resume_kernel(raw=rdi): volta ao chamador de enter_ctx com RAX = raw.
 * Pre-condicao: CURRENT_TASK_SLOT ainda identifica a tarefa que entrou em
 * enter_ctx, e seu SAVED_KERNEL_RSP_BY_TASK/SAVED_CALLER_RSP_BY_TASK continuam
 * vivos. Trocar CURRENT_TASK_SLOT para outra tarefa antes daqui corrompe a
 * retomada. Este caminho nao e um switch preemptivo de Ring0. */
.global resume_kernel
.type resume_kernel, @function
resume_kernel:
    /* Retoma a continuacao salva na pilha privada do slot. */
    leaq SAVED_KERNEL_RSP_BY_TASK(%rip), %rax
    movq %gs:24, %rcx
    movq (%rax,%rcx,8), %rsp
    movq KERNEL_CR3(%rip), %rax
    movq %rax, %cr3            /* abandona o espaco de enderecos do processo */
    movq %rdi, %rax
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %rbp
    popq %rbx

    /* Retorna ao chamador Rust original; sua pilha nao e usada como stack suspenso. */
    leaq SAVED_CALLER_RSP_BY_TASK(%rip), %rdx
    movq (%rdx,%rcx,8), %rsp
    ret
.size resume_kernel, .-resume_kernel

/* ------------------------------------------------ callback em pilha kernel privada
 * i64 call_on_stack(top=rdi, callback=rsi, arg=rdx)
 * Preserva os registradores callee-saved e retorna ao stack original.
 * O callback C ABI roda com RSP alinhado para uma chamada normal.
 */
.global call_on_stack
.type call_on_stack, @function
call_on_stack:
    pushq %rbp
    pushq %rbx
    pushq %r12
    movq %rsp, %r12            /* stack original, incluindo saves */
    movq %rdi, %rsp            /* topo da pilha privada do slot */
    andq $-16, %rsp
    movq %rsi, %rax            /* callback */
    movq %rdx, %rdi            /* argumento */
    call *%rax
    movq %r12, %rsp            /* retorna ao stack do scheduler */
    popq %r12
    popq %rbx
    popq %rbp
    ret
.size call_on_stack, .-call_on_stack

/* ------------------------------------------------ restaura TrapFrame persistido */
.global resume_saved_user_frame
.type resume_saved_user_frame, @function
resume_saved_user_frame:
    /* RDI = TrapFrame persistido; RSI = CR3 da tarefa. */
    cli
    movq %rsi, %cr3
    movq %rdi, %rsp
    /* Layout identico ao quadro produzido por isr_common. */
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %r11
    popq %r10
    popq %r9
    popq %r8
    popq %rdi
    popq %rsi
    popq %rbp
    popq %rbx
    popq %rdx
    popq %rcx
    popq %rax
    addq $16, %rsp             /* vetor + codigo de erro */
    swapgs                     /* o quadro e sempre de Ring 3 */
    iretq
.size resume_saved_user_frame, .-resume_saved_user_frame

.section .rodata
.align 8
.global isr_table
isr_table:
    .quad isr0
    .quad isr1
    .quad isr2
    .quad isr3
    .quad isr4
    .quad isr5
    .quad isr6
    .quad isr7
    .quad isr8
    .quad isr9
    .quad isr10
    .quad isr11
    .quad isr12
    .quad isr13
    .quad isr14
    .quad isr15
    .quad isr16
    .quad isr17
    .quad isr18
    .quad isr19
    .quad isr20
    .quad isr21
    .quad isr22
    .quad isr23
    .quad isr24
    .quad isr25
    .quad isr26
    .quad isr27
    .quad isr28
    .quad isr29
    .quad isr30
    .quad isr31
    .quad isr32
.global isr_extra
isr_extra:
    .quad isr240
    .quad isr241
    .quad isr242
    .quad isr255
    .quad isr224
    .quad isr46
    .quad isr47

.section .text
