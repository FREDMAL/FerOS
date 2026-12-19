/*
 * Programas de teste em Ring 3 (codigo independente de posicao).
 * Todo o blob e copiado para paginas de usuario (R-X) em USER_CODE; buffers de dados
 * ficam em USER_DATA (RW-, NX). Os programas so usam ponteiros RIP-relativos para o blob
 * e a constante DATA. Convencao de resultado: exit(0) = sucesso; exit(N) = passo N falhou;
 * faltas de CPU sao capturadas pelo kernel (nao chegam a executar exit).
 */
.code64
.equ DATA, 0x8000500000          /* USER_DATA */
.equ SYS_EXIT, 1
.equ SYS_WRITE, 2
.equ SYS_READ, 3
.equ SYS_OPEN, 4
.equ SYS_CLOSE, 5
.equ SYS_LSEEK, 6
.equ SYS_STAT, 7
.equ SYS_FSTAT, 8
.equ SYS_READDIR, 9
.equ SYS_MKDIR, 10
.equ SYS_UNLINK, 11
.equ SYS_RMDIR, 12
.equ SYS_GETPID, 13
.equ SYS_SEND, 14
.equ SYS_RECV, 15
.equ SYS_SPAWN, 21
.equ SYS_CAP_REVOKE, 22
.equ SYS_CAPS, 23
.equ SYS_TIME_MS, 18
.equ SYS_SLEEP_MS, 19
.equ SYS_IO_IN, 25
.equ SYS_IO_OUT, 26
.equ SYS_DRV_WAIT, 29
.equ SYS_PCI_FIND, 30
.equ SYS_PCI_CFG, 31
.equ SYS_MMIO_MAP, 32
.equ SYS_THREAD_SPAWN, 54
.equ SYS_THREAD_EXIT, 55
.equ SYS_THREAD_JOIN, 56
.equ PROG_FER, 16
.equ RECV_NOWAIT, 1
/* C3.191: filhos que o tree_flat consegue criar antes do EAGAIN = MAX_PROCESSES - 1 (era 7, com 8 processos) */
.equ TREE_FLAT_CHILDREN, 15
/* IPC: enderecos de servico e protocolo (devem coincidir com ipc.rs) */
.equ RM_ID, 1
.equ SH_ID, 2
.equ K_READ_REQ, 1
.equ K_DATA, 2
.equ K_DENIED, 3
.equ K_ERROR, 4
.equ K_SHUTDOWN, 9
.equ O_READ, 1
.equ O_WRITE, 2
.equ O_CREATE, 4
.equ O_TRUNC, 8

.macro SYS nr
    mov $\nr, %eax
    syscall
.endm
/* Falha o programa (exit(code)) se RAX != val. */
.macro CHECK val, code
    cmp $\val, %rax
    je 8888f
    mov $\code, %edi
    jmp user_fail
8888:
.endm
.macro PATH label
    lea \label(%rip), %rdi
    mov $(\label\()_end - \label), %esi
.endm
/* Caso de teste do Shell: tipo de resposta esperado + caminho pedido ao Root Manager. */
.macro RMCASE kind, str
    .byte \kind
    .byte 9f - 8f
8:  .ascii "\str"
9:
.endm
.macro SAY label
    mov $1, %edi
    lea \label(%rip), %rsi
    mov $(\label\()_end - \label), %edx
    SYS SYS_WRITE
.endm

.section .usertext,"ax",@progbits
.align 16
.global user_blob_start
user_blob_start:

user_fail:
    SYS SYS_EXIT
1:  jmp 1b

user_ok:
    xor %edi, %edi
    SYS SYS_EXIT
1:  jmp 1b

/* ---- processo A: escreve /data/shared.txt, deixa 2 descritores ABERTOS ao sair ---- */
.global uprog_files_a
uprog_files_a:
    PATH p_shared
    mov $(O_WRITE|O_CREATE|O_TRUNC), %edx
    SYS SYS_OPEN
    CHECK 3, 1
    mov $3, %edi
    lea m_a(%rip), %rsi
    mov $16, %edx
    SYS SYS_WRITE
    CHECK 16, 2
    mov $3, %edi
    SYS SYS_CLOSE
    CHECK 0, 3
    PATH p_shared
    mov $O_READ, %edx
    SYS SYS_OPEN
    CHECK 3, 4
    mov $3, %edi
    movabs $DATA, %rsi
    mov $7, %edx
    SYS SYS_READ
    CHECK 7, 5
    movabs $DATA, %rsi
    lea e_proc(%rip), %rdi
    mov $7, %ecx
    repe cmpsb
    jne 9f
    /* segundo descritor, em OUTRA montagem (/tmp = RamFs): fd 4 */
    PATH p_tmpa
    mov $(O_WRITE|O_CREATE|O_TRUNC), %edx
    SYS SYS_OPEN
    CHECK 4, 6
    SAY s_a
    jmp user_ok               /* sai com fd 3 e 4 abertos: o kernel deve fecha-los */
9:  mov $7, %edi
    jmp user_fail

/* ---- processo B: mesmo arquivo, deve ver fd 3 com offset proprio e NAO ver o fd 4 de A ---- */
.global uprog_files_b
uprog_files_b:
    PATH p_shared
    mov $O_READ, %edx
    SYS SYS_OPEN
    CHECK 3, 1
    mov $3, %edi
    movabs $DATA, %rsi
    mov $7, %edx
    SYS SYS_READ
    CHECK 7, 2
    movabs $DATA, %rsi
    lea e_proc(%rip), %rdi
    mov $7, %ecx
    repe cmpsb                /* se o offset fosse compartilhado com A, leria outros bytes */
    jne 9f
    SYS SYS_GETPID
    test %rax, %rax
    jz 9f                     /* pid deve ser > 0 */
    mov $4, %edi
    movabs $DATA, %rsi
    mov $1, %edx
    SYS SYS_READ
    CHECK -9, 4               /* EBADF: o fd 4 de A nao existe aqui */
    mov $4, %edi
    SYS SYS_CLOSE
    CHECK -9, 5
    SAY s_b
    jmp user_ok
9:  mov $3, %edi
    jmp user_fail

/* ---- diretorios reais pelo Ring 3: mkdir, create aninhado, stat, readdir, rmdir ---- */
.global uprog_dirs
uprog_dirs:
    PATH p_sub
    SYS SYS_MKDIR
    CHECK 0, 1
    PATH p_subf
    mov $(O_WRITE|O_CREATE|O_TRUNC), %edx
    SYS SYS_OPEN
    CHECK 3, 2
    mov $3, %edi
    lea m_a(%rip), %rsi
    mov $5, %edx
    SYS SYS_WRITE
    CHECK 5, 3
    mov $3, %edi
    SYS SYS_CLOSE
    CHECK 0, 4
    PATH p_subf
    movabs $DATA, %rdx
    SYS SYS_STAT
    CHECK 0, 5
    movabs $DATA, %rax
    cmpq $5, 8(%rax)          /* Stat.size == 5 */
    jne 9f
    cmpl $1, 4(%rax)          /* Stat.kind == arquivo */
    jne 9f
    PATH p_subf
    mov $O_READ, %edx
    SYS SYS_OPEN
    CHECK 3, 10
    mov $3, %edi
    movabs $(DATA + 128), %rsi
    SYS SYS_FSTAT
    CHECK 0, 11
    movabs $(DATA + 128), %rax
    cmpq $5, 8(%rax)          /* fstat: size == 5 */
    jne 9f
    mov $3, %edi
    mov $2, %esi
    xor %edx, %edx            /* SEEK_SET */
    SYS SYS_LSEEK
    CHECK 2, 12
    mov $3, %edi
    movabs $(DATA + 256), %rsi
    mov $3, %edx
    SYS SYS_READ
    CHECK 3, 13
    movabs $(DATA + 256), %rsi
    lea e_oce(%rip), %rdi
    mov $3, %ecx
    repe cmpsb                /* "PROCESS-A..." desde o offset 2 => "OCE" */
    jne 9f
    mov $3, %edi
    xor %esi, %esi
    mov $2, %edx              /* SEEK_END */
    SYS SYS_LSEEK
    CHECK 5, 14
    mov $3, %edi
    movabs $(DATA + 256), %rsi
    mov $1, %edx
    SYS SYS_READ
    CHECK 0, 15               /* EOF */
    mov $3, %edi
    SYS SYS_CLOSE
    CHECK 0, 16
    PATH p_sub
    movabs $DATA, %rdx
    add $64, %rdx
    xor %r10d, %r10d
    mov $4, %r8d
    SYS SYS_READDIR
    CHECK 1, 6
    movabs $DATA, %rsi
    add $(64 + 8), %rsi       /* nome da 1a entrada */
    lea e_f(%rip), %rdi
    mov $1, %ecx
    repe cmpsb
    jne 9f
    PATH p_sub
    SYS SYS_RMDIR
    CHECK -39, 7              /* ENOTEMPTY */
    PATH p_subf
    SYS SYS_UNLINK
    CHECK 0, 8
    PATH p_sub
    SYS SYS_RMDIR
    CHECK 0, 9
    SAY s_d
    jmp user_ok
9:  mov $20, %edi
    jmp user_fail

/* ---- ponteiros hostis: todos devem voltar -EFAULT (-14) sem derrubar o kernel ---- */
.global uprog_badptr
uprog_badptr:
    mov $1, %edi
    mov $0x100000, %esi       /* memoria do kernel */
    mov $4, %edx
    SYS SYS_WRITE
    CHECK -14, 1
    mov $1, %edi
    xor %esi, %esi            /* NULL */
    mov $4, %edx
    SYS SYS_WRITE
    CHECK -14, 2
    movabs $0xFFFF800000000000, %rdi   /* metade alta do espaco */
    mov $4, %esi
    mov $O_READ, %edx
    SYS SYS_OPEN
    CHECK -14, 3
    PATH p_root
    mov $0x100000, %edx       /* saida de stat dentro do kernel */
    SYS SYS_STAT
    CHECK -14, 4
    PATH p_root
    lea user_blob_start(%rip), %rdx   /* saida em pagina de codigo (somente leitura) */
    SYS SYS_STAT
    CHECK -14, 5
    mov $1, %edi
    movabs $(DATA + 8190), %rsi       /* comeca valido, cruza para pagina nao mapeada */
    mov $16, %edx
    SYS SYS_WRITE
    CHECK -14, 6
    mov $1, %edi
    movabs $DATA, %rsi
    mov $-1, %rdx             /* tamanho absurdo */
    SYS SYS_WRITE
    CHECK -22, 7
    mov $1, %edi
    mov $-2, %rsi             /* ptr + len da overflow */
    mov $16, %edx
    SYS SYS_WRITE
    CHECK -14, 8
    mov $9999, %eax
    syscall
    CHECK -38, 9              /* ENOSYS */
    SAY s_p
    jmp user_ok

/* ---- programas que DEVEM ser mortos pelo kernel ---- */
.global uprog_fault_read_kernel
uprog_fault_read_kernel:
    mov 0x100000, %rax        /* le memoria do kernel: #PF (pagina supervisor) */
    jmp user_ok
.global uprog_fault_write_code
uprog_fault_write_code:
    movb $0, user_blob_start(%rip)    /* escreve na propria pagina de codigo: #PF (W=0) */
    jmp user_ok
.global uprog_fault_exec_data
uprog_fault_exec_data:
    /* Copia um "exit(0)" valido para a pagina de dados e salta para ele. Com NX => #PF (I/D).
       Sem NX o codigo EXECUTARIA e o processo sairia com codigo 0 (o teste detecta a regressao). */
    lea shell_exit0(%rip), %rsi
    movabs $DATA, %rdi
    mov $9, %ecx
    rep movsb
    movabs $DATA, %rax
    jmp *%rax
.global uprog_fault_exec_kernel
uprog_fault_exec_kernel:
    mov $0x101000, %eax
    jmp *%rax                 /* executa pagina do kernel: #PF */
.global uprog_fault_hlt
uprog_fault_hlt:
    hlt                       /* instrucao privilegiada: #GP */
.global uprog_fault_io
uprog_fault_io:
    in $0x60, %al             /* acesso a porta: #GP (IOPL=0, sem bitmap de E/S) */
    jmp user_ok
.global uprog_hang
uprog_hang:
1:  jmp 1b                    /* nunca chama syscall: so o timer pode para-lo */
.global uprog_fault_div0
uprog_fault_div0:
    xor %ecx, %ecx
    mov $1, %eax
    xor %edx, %edx
    div %ecx                  /* #DE */
    jmp user_ok

/* =====================================================================================
 * Root Manager (Ring 3): decide SIM/NAO. Unico processo com acesso a arquivos neste
 * grupo. Politica (identica a ipc::proto::rm_allows): so "/public/<algo>", sem ".." e
 * sem NUL. O remetente vem carimbado pelo kernel (campo `from`); so o Shell e atendido.
 * ===================================================================================== */
/* Root Manager grafico: preserva as capabilities existentes e delega tambem APP_SURFACE (bit 10) ao Fer.
 * APP_SURFACE so permite pedir buffers de pixels compartilhados com a GUI-pai; nao concede DMA nem framebuffer ao app.
 * C17: e BLOCK (bit 11): o Instalador da interface le/grava discos inteiros (nunca a faixa da raiz montada). */
.global uprog_rm_gui
uprog_rm_gui:
    mov $PROG_FER, %edi
    mov $12223, %esi                /* capabilities existentes (959) + APP_SURFACE (1024) + BLOCK (2048) + SANDBOX (8192, C22.8: para delegar ao navegador) */
    mov $1, %edx
    SYS SYS_SPAWN
    test %rax, %rax
    jg 1f
    mov $1, %edi                    /* falha ao lancar a GUI */
    jmp user_fail
1:  SAY s_rm_spawn
    /* segue como o Root Manager normal */
.global uprog_rm
uprog_rm:
    SAY s_rm_up
rm_loop:
    movabs $DATA, %rdi
    xor %esi, %esi                 /* bloqueante */
    SYS SYS_RECV
    test %rax, %rax
    js rm_fatal
    mov %eax, %r12d                /* r12 = tamanho do payload */
    movabs $DATA, %r13             /* r13 = &mensagem recebida */
    cmpl $SH_ID, (%r13)            /* from == Shell? */
    jne rm_loop                    /* remetente inesperado: ignora */
    movzwl 4(%r13), %eax           /* kind */
    cmp $K_SHUTDOWN, %eax
    je rm_bye
    cmp $K_READ_REQ, %eax
    jne rm_bad_request
    lea 8(%r13), %rsi
    mov %r12d, %edx
    call rm_policy
    test %eax, %eax
    jz rm_deny
    SAY s_rm_yes
    mov $1, %edi
    lea 8(%r13), %rsi
    mov %r12d, %edx
    SYS SYS_WRITE
    SAY s_nl
    lea 8(%r13), %rdi              /* o proprio Root Manager abre o arquivo (CAP_FS) */
    mov %r12d, %esi
    mov $O_READ, %edx
    SYS SYS_OPEN
    test %rax, %rax
    js rm_errno
    mov %eax, %r14d                /* fd */
    mov %r14d, %edi
    movabs $(DATA + 0x100), %rsi
    mov $64, %edx
    SYS SYS_READ
    mov %rax, %r15
    mov %r14d, %edi
    SYS SYS_CLOSE
    test %r15, %r15
    js rm_errno_r15
    mov $K_DATA, %esi
    movabs $(DATA + 0x100), %rdx
    mov %r15d, %ecx
    call rm_reply
    jmp rm_loop
rm_deny:
    SAY s_rm_no
    mov $1, %edi
    lea 8(%r13), %rsi
    mov %r12d, %edx
    SYS SYS_WRITE
    SAY s_nl
    mov $K_DENIED, %esi
    lea s_denied(%rip), %rdx
    mov $(s_denied_end - s_denied), %ecx
    call rm_reply
    jmp rm_loop
rm_bad_request:
    mov $22, %r15                  /* EINVAL */
    jmp 1f
rm_errno:
    mov %rax, %r15
rm_errno_r15:
    neg %r15                       /* r15 = errno positivo */
1:  movabs $(DATA + 0x1C0), %rdx
    mov %r15b, (%rdx)
    mov $K_ERROR, %esi
    mov $1, %ecx
    call rm_reply
    jmp rm_loop
rm_bye:
    SAY s_rm_bye
    xor %edi, %edi
    SYS SYS_EXIT
rm_fatal:
    mov $100, %edi
    SYS SYS_EXIT

/* responde ao Shell: esi=kind, rdx=buffer, ecx=tamanho. Falha no envio => exit(101). */
rm_reply:
    mov $SH_ID, %edi
    mov %ecx, %r10d
    SYS SYS_SEND
    test %rax, %rax
    jnz 1f
    ret
1:  mov $101, %edi
    SYS SYS_EXIT

/* rm_policy(rsi=caminho, edx=tamanho) -> eax=1 permite, 0 nega. */
rm_policy:
    cmp $9, %edx                   /* "/public/" + ao menos 1 byte */
    jb 9f
    movabs $0x2f63696c6275702f, %rax   /* "/public/" */
    cmp %rax, (%rsi)
    jne 9f
    xor %ecx, %ecx
1:  cmp %edx, %ecx
    jae 8f
    movzbl (%rsi,%rcx), %eax
    test %al, %al                  /* NUL embutido */
    jz 9f
    cmp $0x2e, %al
    jne 2f
    lea 1(%rcx), %r8d
    cmp %edx, %r8d
    jae 2f
    cmpb $0x2e, 1(%rsi,%rcx)       /* ".." em qualquer posicao */
    je 9f
2:  inc %ecx
    jmp 1b
8:  mov $1, %eax
    ret
9:  xor %eax, %eax
    ret

/* =====================================================================================
 * Shell (Ring 3): sem acesso a arquivos e so pode enviar ao Root Manager. Verifica que o
 * kernel nega o acesso direto e depois pede cada caminho da tabela ao Root Manager,
 * conferindo se a resposta (DATA / DENIED / ERROR) e a esperada.
 * ===================================================================================== */
.global uprog_shell
uprog_shell:
    PATH p_secret                  /* 1) acesso direto ao disco: o kernel deve negar */
    mov $O_READ, %edx
    SYS SYS_OPEN
    CHECK -13, 1
    mov $3, %edi                   /* 2) enviar a um endpoint que nao e o Root Manager */
    mov $1, %esi
    movabs $DATA, %rdx
    mov $1, %r10d
    SYS SYS_SEND
    CHECK -13, 2
    mov $SH_ID, %edi               /* 3) nem para si mesmo */
    mov $1, %esi
    movabs $DATA, %rdx
    mov $1, %r10d
    SYS SYS_SEND
    CHECK -13, 3
    lea sh_cases(%rip), %rbx
sh_next:
    movzbl (%rbx), %r12d           /* tipo de resposta esperado (0 = fim da tabela) */
    test %r12d, %r12d
    jz sh_done
    movzbl 1(%rbx), %r13d          /* tamanho do caminho */
    SAY s_sh_ask
    mov $1, %edi
    lea 2(%rbx), %rsi
    mov %r13d, %edx
    SYS SYS_WRITE
    SAY s_nl
    mov $RM_ID, %edi
    mov $K_READ_REQ, %esi
    lea 2(%rbx), %rdx
    mov %r13d, %r10d
    SYS SYS_SEND
    test %rax, %rax
    jnz sh_fail_send
    movabs $DATA, %rdi
    xor %esi, %esi
    SYS SYS_RECV                   /* bloqueia ate o Root Manager responder */
    test %rax, %rax
    js sh_fail_recv
    mov %eax, %r14d                /* tamanho da resposta */
    movabs $DATA, %r15
    cmpl $RM_ID, (%r15)            /* resposta tem de vir do Root Manager */
    jne sh_fail_from
    movzwl 4(%r15), %eax
    cmp %r12d, %eax                /* tipo igual ao esperado? */
    jne sh_fail_kind
    SAY s_sh_reply
    mov $1, %edi
    lea 8(%r15), %rsi
    mov %r14d, %edx
    SYS SYS_WRITE
    SAY s_nl
    cmp $K_DATA, %r12d
    jne sh_adv
    cmp $(m_pub_end - m_pub), %r14d  /* conteudo lido via Root Manager confere? */
    jne sh_fail_data
    lea 8(%r15), %rsi
    lea m_pub(%rip), %rdi
    mov $(m_pub_end - m_pub), %ecx
    repe cmpsb
    jne sh_fail_data
sh_adv:
    lea 2(%rbx,%r13), %rbx
    jmp sh_next
sh_done:
    mov $RM_ID, %edi
    mov $K_SHUTDOWN, %esi
    xor %edx, %edx
    xor %r10d, %r10d
    SYS SYS_SEND
    CHECK 0, 10
    SAY s_sh_ok
    jmp user_ok
sh_fail_send: mov $4, %edi
    jmp user_fail
sh_fail_recv: mov $5, %edi
    jmp user_fail
sh_fail_from: mov $6, %edi
    jmp user_fail
sh_fail_kind: mov $7, %edi
    jmp user_fail
sh_fail_data: mov $8, %edi
    jmp user_fail

/* ---- sem nenhuma capability: arquivos e IPC negados, console e getpid continuam ---- */
.global uprog_nocaps
uprog_nocaps:
    PATH p_secret
    mov $O_READ, %edx
    SYS SYS_OPEN
    CHECK -13, 1
    PATH p_secret
    mov $(O_WRITE|O_CREATE), %edx
    SYS SYS_OPEN
    CHECK -13, 2
    PATH p_sub
    SYS SYS_MKDIR
    CHECK -13, 3
    mov $1, %edi
    mov $1, %esi
    movabs $DATA, %rdx
    mov $1, %r10d
    SYS SYS_SEND
    CHECK -13, 4
    movabs $DATA, %rdi
    mov $RECV_NOWAIT, %esi
    SYS SYS_RECV
    CHECK -13, 5
    mov $1, %edi
    lea s_nc(%rip), %rsi
    mov $(s_nc_end - s_nc), %edx
    SYS SYS_WRITE
    CHECK (s_nc_end - s_nc), 6
    SYS SYS_GETPID
    test %rax, %rax
    jle 7f
    jmp user_ok
7:  mov $7, %edi
    jmp user_fail

/* ---- C3.131: processo de fundo que gira ~300 ms (o relogio sai sem a trava global) ---- */
.global uprog_spinner
uprog_spinner:
    SYS SYS_TIME_MS
    mov %rax, %rbx
1:  SYS SYS_TIME_MS
    sub %rbx, %rax
    cmp $300, %rax
    jb 1b
    jmp user_ok

/* ---- C3.131: "interface" (CAP_FB): 20 vezes sleep_ms(5); sai com o pior sono medido em ms (teto 255) ---- */
.global uprog_latency
uprog_latency:
    xor %r12d, %r12d
    mov $20, %r13d
1:  SYS SYS_TIME_MS
    mov %rax, %rbx
    mov $5, %edi
    SYS SYS_SLEEP_MS
    SYS SYS_TIME_MS
    sub %rbx, %rax
    cmp %r12, %rax
    jbe 2f
    mov %rax, %r12
2:  dec %r13d
    jnz 1b
    mov %r12, %rdi
    cmp $255, %rdi
    jbe 3f
    mov $255, %edi
3:  SYS SYS_EXIT
1:  jmp 1b

/* ---- C3.134: threads. A principal cria uma thread (pilha no fim da 2a pagina de dados, arg 7); as duas rodam ao mesmo
   tempo (a thread espera a bandeira que a principal liga); a thread escreve na memoria comum e sai com 7*7 = 49. A
   principal recolhe 49, ve o que a thread escreveu e confere os erros (tid ja recolhido, tid 0, pilha torta). ---- */
.global uprog_threads
uprog_threads:
    movabs $(DATA + 0x100), %rax
    movq $0, (%rax)                 /* resultado escrito pela thread */
    movq $0, 8(%rax)                /* bandeira: a principal ja rodou depois de criar a thread */
    lea t_square(%rip), %rdi
    movabs $(DATA + 0x2000), %rsi
    mov $7, %edx
    SYS SYS_THREAD_SPAWN
    test %rax, %rax
    jg 1f
    mov $1, %edi
    jmp user_fail
1:  mov %rax, %r12                  /* tid */
    mov $3, %edi
    SYS SYS_SLEEP_MS
    movabs $(DATA + 0x108), %rax
    movq $1, (%rax)
    mov $5000, %r13d                /* ate ~5 s esperando */
2:  mov %r12, %rdi
    SYS SYS_THREAD_JOIN
    cmp $-11, %rax
    jne 3f
    mov $1, %edi
    SYS SYS_SLEEP_MS
    dec %r13d
    jnz 2b
    mov $2, %edi
    jmp user_fail
3:  CHECK 49, 3
    movabs $(DATA + 0x100), %rax
    mov (%rax), %rax
    CHECK 0xC134, 4
    mov %r12, %rdi
    SYS SYS_THREAD_JOIN
    CHECK -3, 5                     /* ja recolhida */
    xor %edi, %edi
    SYS SYS_THREAD_JOIN
    CHECK -3, 6
    lea t_square(%rip), %rdi
    movabs $(DATA + 0x1ff8), %rsi   /* pilha sem alinhamento de 16 */
    xor %edx, %edx
    SYS SYS_THREAD_SPAWN
    CHECK -22, 7
    SYS SYS_GETPID                  /* a thread e do mesmo processo: o pid da principal continua o mesmo */
    test %rax, %rax
    jle 9f
    xor %edi, %edi
    SYS SYS_EXIT
9:  mov $8, %edi
    jmp user_fail
t_square:
    mov %rdi, %rbx
    imul %rbx, %rbx
1:  movabs $(DATA + 0x108), %rax
    cmpq $1, (%rax)
    je 2f
    xor %edi, %edi
    SYS SYS_SLEEP_MS                /* cede a vez ate a principal ligar a bandeira */
    jmp 1b
2:  movabs $(DATA + 0x100), %rax
    movq $0xC134, (%rax)
    mov %rbx, %rdi
    SYS SYS_THREAD_EXIT
1:  jmp 1b

/* ---- C3.134: uma thread falha (escreve no endereco 0): o processo inteiro morre com a falta, a principal junto ---- */
.global uprog_thread_fault
uprog_thread_fault:
    lea t_fault(%rip), %rdi
    movabs $(DATA + 0x2000), %rsi
    xor %edx, %edx
    SYS SYS_THREAD_SPAWN
1:  mov $2, %edi
    SYS SYS_SLEEP_MS
    jmp 1b
t_fault:
    movq $1, 0
1:  jmp 1b

/* ---- C3.134: a principal sai com uma thread girando sem syscalls: o processo termina e a thread para junto ---- */
.global uprog_thread_orphan
uprog_thread_orphan:
    lea t_spin(%rip), %rdi
    movabs $(DATA + 0x2000), %rsi
    xor %edx, %edx
    SYS SYS_THREAD_SPAWN
    test %rax, %rax
    jg 1f
    mov $1, %edi
    jmp user_fail
1:  mov $30, %edi
    SYS SYS_SLEEP_MS
    mov $5, %edi
    SYS SYS_EXIT
t_spin:
1:  pause
    jmp 1b

/* ---- C3.134: cria threads ate a tabela encher (EAGAIN) e sai: todas param junto ---- */
.global uprog_thread_many
uprog_thread_many:
    xor %ebx, %ebx
1:  lea t_nap(%rip), %rdi
    movabs $(DATA + 0x2000), %rsi
    xor %edx, %edx
    SYS SYS_THREAD_SPAWN
    test %rax, %rax
    jle 2f
    inc %ebx
    cmp $64, %ebx
    jb 1b
2:  mov %ebx, %edi                  /* sai com quantas conseguiu criar */
    SYS SYS_EXIT
t_nap:
1:  mov $1000, %edi
    SYS SYS_SLEEP_MS
    jmp 1b

/* ---- espera uma mensagem que ninguem enviara: o kernel deve detectar o deadlock ---- */
.global uprog_waiter
uprog_waiter:
    movabs $DATA, %rdi
    xor %esi, %esi
    SYS SYS_RECV
    jmp user_ok

/* ---- ping-pong infinito: o teto de trocas de contexto deve encerrar o grupo ---- */
.global uprog_ping                 /* endpoint 2 */
uprog_ping:
    mov $1, %edi
    mov $1, %esi
    movabs $(DATA + 0x200), %rdx
    mov $1, %r10d
    SYS SYS_SEND
    CHECK 0, 1
1:  movabs $DATA, %rdi
    xor %esi, %esi
    SYS SYS_RECV
    mov %eax, %r10d
    mov $1, %edi
    mov $1, %esi
    movabs $(DATA + 8), %rdx
    SYS SYS_SEND
    jmp 1b
.global uprog_pong                 /* endpoint 1 */
uprog_pong:
1:  movabs $DATA, %rdi
    xor %esi, %esi
    SYS SYS_RECV
    mov %eax, %r10d
    mov $2, %edi
    mov $1, %esi
    movabs $(DATA + 8), %rdx
    SYS SYS_SEND
    jmp 1b

/* =====================================================================================
 * ARVORE DE PROCESSOS (v0.10.0): raiz -> meio -> folha, delegacao e revogacao.
 *   raiz  : caps FS|IPC|SPAWN (19), endpoint 1, sem destinos
 *   meio  : criado pela raiz com FS|IPC|SPAWN, pode escrever ao pai
 *   folha : criada pelo meio com FS|IPC (3), pode escrever so ao meio
 * Relatorio de erro: payload[0] = codigo do passo que falhou (0 = tudo certo).
 * ===================================================================================== */
/* recv bloqueante em DATA; devolve RAX = tamanho. from = u32 em DATA, kind = u16 em DATA+4, payload em DATA+8 */
tree_wait:
    movabs $DATA, %rdi
    xor %esi, %esi
    SYS SYS_RECV
    ret
/* tree_report(edi = destino, esi = kind, edx = status): envia 1 byte de payload */
tree_report:
    movabs $(DATA + 0x100), %rcx
    mov %dl, (%rcx)
    mov %rcx, %rdx
    mov $1, %r10d
    SYS SYS_SEND
    ret
/* tree_ping(edi = destino, esi = kind): mensagem sem payload */
tree_ping:
    movabs $(DATA + 0x100), %rdx
    xor %r10d, %r10d
    SYS SYS_SEND
    ret
/* Falha de um filho: relata o codigo (edx) a r13 com o kind em r15d e fica bloqueado para sempre. */
tree_dead_end:
    mov %r13d, %edi
    mov %r15d, %esi
    call tree_report
1:  call tree_wait
    jmp 1b
.macro TCHK val, code
    cmp $\val, %rax
    je 8888f
    mov $\code, %edx
    jmp tree_dead_end
8888:
.endm

.global uprog_tree_root
uprog_tree_root:
    SYS SYS_CAPS
    CHECK 19, 1
    /* argumentos invalidos / programa inexistente / escalada / destino que nao possui */
    mov $1, %edi
    mov $4096, %esi                 /* bit 12: reservado/desconhecido (C17: o bit 11 virou CAP_BLOCK; o 10 e CAP_APP_SURFACE) */
    xor %edx, %edx
    SYS SYS_SPAWN
    CHECK -22, 2
    mov $99, %edi
    mov $3, %esi
    xor %edx, %edx
    SYS SYS_SPAWN
    CHECK -2, 3
    mov $1, %edi
    mov $23, %esi                   /* FS|IPC|FB|SPAWN: FB a raiz nao tem */
    xor %edx, %edx
    SYS SYS_SPAWN
    CHECK -1, 4
    mov $1, %edi
    mov $19, %esi
    mov $0x200, %edx                /* destino (endpoint 9) que a raiz nao alcanca */
    SYS SYS_SPAWN
    CHECK -1, 5
    /* cria o meio: FS|IPC|SPAWN, pode escrever ao pai (bit 0) */
    mov $1, %edi
    mov $19, %esi
    mov $1, %edx
    SYS SYS_SPAWN
    test %rax, %rax
    jg 1f
    mov $6, %edi
    jmp user_fail
1:  mov %eax, %r14d                 /* pid do meio */
    shr $32, %rax
    mov %eax, %r13d                 /* endpoint do meio (>= 3: o kernel escolhe) */
    cmp $3, %r13d
    jae 2f
    mov $7, %edi
    jmp user_fail
2:  /* fase 1: "vai" -> o meio cria a folha e verifica tudo */
    mov %r13d, %edi
    mov $1, %esi
    call tree_ping
    CHECK 0, 8
    call tree_wait
    CHECK 1, 9
    movabs $DATA, %rax
    cmp %r13d, (%rax)
    je 3f
    mov $10, %edi
    jmp user_fail
3:  cmpw $0x20, 4(%rax)
    je 4f
    mov $11, %edi
    jmp user_fail
4:  movzbl 8(%rax), %edi
    test %edi, %edi
    jz 5f
    or $0x40, %edi                  /* o meio ou a folha relataram falha na fase 1 */
    jmp user_fail
5:  /* revogacao: CAP_FS do meio (e, em cascata, da folha); nao pode revogar a si mesma/estranhos/FB */
    mov %r14d, %edi
    mov $1, %esi
    SYS SYS_CAP_REVOKE
    CHECK 0, 12
    SYS SYS_GETPID
    mov %eax, %edi
    mov $1, %esi
    SYS SYS_CAP_REVOKE
    CHECK -3, 13
    mov $99999, %edi
    mov $1, %esi
    SYS SYS_CAP_REVOKE
    CHECK -3, 14
    mov %r14d, %edi
    mov $4, %esi
    SYS SYS_CAP_REVOKE
    CHECK -22, 15
    /* fase 2: "vai2" -> o meio e a folha confirmam que perderam CAP_FS */
    mov %r13d, %edi
    mov $2, %esi
    call tree_ping
    CHECK 0, 16
    call tree_wait
    CHECK 1, 17
    movabs $DATA, %rax
    movzbl 8(%rax), %edi
    test %edi, %edi
    jz 6f
    or $0x80, %edi
    jmp user_fail
6:  SAY s_tree_ok
    jmp user_ok                     /* sair mata o meio e a folha (orfaos) */

.global uprog_tree_mid
uprog_tree_mid:
    call tree_wait                  /* "vai" da raiz */
    movabs $DATA, %rax
    mov (%rax), %r13d               /* endpoint do pai */
    mov $0x20, %r15d
    SYS SYS_CAPS
    TCHK 19, 1
    PATH p_pubread
    mov $O_READ, %edx
    SYS SYS_OPEN
    cmp $3, %rax
    jge 1f
    mov $2, %edx
    jmp tree_dead_end
1:  mov %rax, %rdi
    SYS SYS_CLOSE
    mov $2, %edi                    /* escalada: pedir FB */
    mov $4, %esi
    xor %edx, %edx
    SYS SYS_SPAWN
    TCHK -1, 3
    mov $2, %edi                    /* cria a folha: FS|IPC, so escreve ao pai (= este meio) */
    mov $3, %esi
    mov $1, %edx
    SYS SYS_SPAWN
    test %rax, %rax
    jg 2f
    mov $4, %edx
    jmp tree_dead_end
2:  shr $32, %rax
    mov %eax, %r14d                 /* endpoint da folha */
    mov %r14d, %edi
    mov $1, %esi
    call tree_ping
    TCHK 0, 5
    call tree_wait                  /* relatorio da folha (kind 0x30) */
    TCHK 1, 6
    movabs $DATA, %rax
    cmp %r14d, (%rax)
    je 3f
    mov $7, %edx
    jmp tree_dead_end
3:  movzbl 8(%rax), %edx
    test %edx, %edx
    jz 4f
    add $0x20, %edx                 /* falha da folha */
    jmp tree_dead_end
4:  mov %r13d, %edi
    mov $0x20, %esi
    xor %edx, %edx
    call tree_report
    TCHK 0, 8
    call tree_wait                  /* "vai2" da raiz: depois da revogacao */
    mov %r14d, %edi                 /* repassa a folha */
    mov $2, %esi
    call tree_ping
    TCHK 0, 9
    call tree_wait                  /* relatorio 2 da folha */
    movabs $DATA, %rax
    movzbl 8(%rax), %edx
    test %edx, %edx
    jz 5f
    add $0x20, %edx
    jmp tree_dead_end
5:  PATH p_pubread                  /* o meio perdeu CAP_FS */
    mov $O_READ, %edx
    SYS SYS_OPEN
    TCHK -13, 10
    SYS SYS_CAPS
    TCHK 18, 11
    mov %r13d, %edi
    mov $0x20, %esi
    xor %edx, %edx
    call tree_report
1:  call tree_wait
    jmp 1b

/* ---- sonda de E/S: so a lista de portas do ATA e so com CAP_IO; drv_wait e exclusivo do driver ---- */
.global uprog_io_probe
uprog_io_probe:
    SYS SYS_CAPS
    mov %rax, %r12
    mov $0x60, %edi                 /* porta do teclado: negada MESMO com CAP_IO */
    mov $1, %esi
    SYS SYS_IO_IN
    CHECK -13, 1
    mov $0x64, %edi                 /* 8042 (reset da CPU): negada */
    mov $1, %esi
    mov $0xFE, %edx
    SYS SYS_IO_OUT
    CHECK -13, 2
    mov $0x21, %edi                 /* PIC: negada */
    mov $1, %esi
    SYS SYS_IO_IN
    CHECK -13, 3
    mov $0x1F7, %edi                /* status do ATA: so com CAP_IO */
    mov $1, %esi
    SYS SYS_IO_IN
    test $64, %r12d
    jnz 1f
    CHECK -13, 4
    jmp 2f
1:  cmp $0, %rax
    jge 2f
    mov $5, %edi
    jmp user_fail
2:  mov $0x1F0, %edi                /* largura 4 em porta de 16 bits: negada */
    mov $4, %esi
    SYS SYS_IO_IN
    CHECK -13, 6
    xor %edi, %edi                  /* drv_wait: so o processo-driver; os demais levam EACCES */
    movabs $DATA, %rsi
    SYS SYS_DRV_WAIT
    CHECK -13, 7
    jmp user_ok

/* ---- PCI/MMIO: sem CAP_PCI tudo negado; com ela, so a lista (VGA padrao do QEMU: BAR2 = registradores bochs) ---- */
.global uprog_pci_probe
uprog_pci_probe:
    SYS SYS_CAPS
    mov %rax, %r12
    mov $0xDEAD, %edi               /* dispositivo fora da lista: negado com ou sem capability */
    mov $1, %esi
    xor %edx, %edx
    SYS SYS_PCI_FIND
    CHECK -13, 1
    test $128, %r12d                /* CAP_PCI? */
    jnz 1f
    mov $0x1234, %edi               /* sem CAP_PCI: nem o dispositivo da lista */
    mov $0x1111, %esi
    xor %edx, %edx
    SYS SYS_PCI_FIND
    CHECK -13, 2
    xor %edi, %edi
    mov $2, %esi
    SYS SYS_MMIO_MAP
    CHECK -13, 3
    jmp user_ok
1:  mov $0x1234, %edi
    mov $0x1111, %esi
    xor %edx, %edx
    SYS SYS_PCI_FIND
    test %rax, %rax
    jns 2f
    mov $4, %edi                    /* o kernel so roda este teste se o VGA existe */
    jmp user_fail
2:  mov %rax, %r13                  /* bdf */
    mov %r13, %rdi
    xor %esi, %esi
    SYS SYS_PCI_CFG                 /* vendor|device<<16 */
    mov $0x11111234, %ecx
    cmp %rcx, %rax
    je 3f
    mov $5, %edi
    jmp user_fail
3:  mov %r13, %rdi
    mov $0x11, %esi                 /* desalinhado */
    SYS SYS_PCI_CFG
    CHECK -22, 6
    mov %r13, %rdi
    xor %esi, %esi                  /* BAR0 = framebuffer do kernel: nao oferecida */
    SYS SYS_MMIO_MAP
    CHECK -13, 7
    mov %r13, %rdi
    mov $7, %esi                    /* BAR inexistente */
    SYS SYS_MMIO_MAP
    CHECK -22, 8
    mov %r13, %rdi
    mov $2, %esi                    /* BAR2: registradores */
    SYS SYS_MMIO_MAP
    movabs $0x8028000000, %rcx
    cmp %rcx, %rax
    je 4f
    mov $9, %edi
    jmp user_fail
4:  mov %rax, %r14
    mov %r13, %rdi
    mov $2, %esi                    /* de novo: mesmo endereco */
    SYS SYS_MMIO_MAP
    cmp %r14, %rax
    je 5f
    mov $10, %edi
    jmp user_fail
5:  movzwl 0x500(%r14), %eax        /* registrador ID do bochs-VBE: 0xB0C0..0xB0CF */
    and $0xFFF0, %eax
    cmp $0xB0C0, %eax
    je 6f
    mov $11, %edi
    jmp user_fail
6:  jmp user_ok

.global uprog_tree_leaf
uprog_tree_leaf:
    call tree_wait                  /* "vai" do pai */
    movabs $DATA, %rax
    mov (%rax), %r13d               /* endpoint do pai */
    mov $0x30, %r15d
    SYS SYS_CAPS
    TCHK 3, 1
    PATH p_pubread
    mov $O_READ, %edx
    SYS SYS_OPEN
    cmp $3, %rax
    jge 1f
    mov $2, %edx
    jmp tree_dead_end
1:  mov %rax, %rdi
    SYS SYS_CLOSE
    mov $1, %edi                    /* sem CAP_SPAWN */
    mov $2, %esi
    xor %edx, %edx
    SYS SYS_SPAWN
    TCHK -13, 3
    mov $1, %edi                    /* destino fora da mascara (endpoint 1 = raiz) */
    mov $1, %esi
    call tree_ping
    TCHK -13, 4
    mov %r13d, %edi
    mov $0x30, %esi
    xor %edx, %edx
    call tree_report
    TCHK 0, 5
    call tree_wait                  /* "vai2": ja sem CAP_FS (revogacao em cascata) */
    PATH p_pubread
    mov $O_READ, %edx
    SYS SYS_OPEN
    TCHK -13, 6
    SYS SYS_CAPS
    TCHK 2, 7
    mov %r13d, %edi
    mov $0x30, %esi
    xor %edx, %edx
    call tree_report
2:  call tree_wait
    jmp 2b

/* profundidade: cada processo cria um filho identico ate o kernel recusar (EAGAIN) */
.global uprog_tree_bomb
uprog_tree_bomb:
    mov $3, %edi
    mov $18, %esi                   /* IPC|SPAWN */
    xor %edx, %edx
    SYS SYS_SPAWN
    cmp $-11, %rax
    je user_ok                      /* o mais fundo: parou no limite de profundidade */
    test %rax, %rax
    jg 1f
    mov $1, %edi
    jmp user_fail
1:  call tree_wait                  /* os de cima esperam (o kernel encerra por deadlock) */
    jmp user_ok

/* largura: cria folhas ate faltar slot (EAGAIN); com 8 slots no grupo sao 7 */
.global uprog_tree_flat
uprog_tree_flat:
    xor %ebx, %ebx
1:  mov $2, %edi
    mov $2, %esi
    xor %edx, %edx
    SYS SYS_SPAWN
    test %rax, %rax
    jle 2f
    inc %ebx
    jmp 1b
2:  CHECK -11, 1
    cmp $TREE_FLAT_CHILDREN, %ebx
    je user_ok
    mov $2, %edi
    jmp user_fail

shell_exit0: .byte 0x31, 0xff, 0xb8, 0x01, 0x00, 0x00, 0x00, 0x0f, 0x05   /* xor edi,edi; mov eax,1; syscall */
p_shared: .ascii "/data/shared.txt"
p_shared_end:
p_tmpa:   .ascii "/tmp/a.tmp"
p_tmpa_end:
p_sub:    .ascii "/data/sub"
p_sub_end:
p_subf:   .ascii "/data/sub/f"
p_subf_end:
p_root:   .ascii "/"
p_root_end:
m_a:      .ascii "PROCESS-A-DATA!!"
m_a_end:
e_proc:   .ascii "PROCESS"
e_f:      .ascii "f"
e_oce:    .ascii "OCE"
s_a:      .ascii "[user] files_a ok\n"
s_a_end:
s_b:      .ascii "[user] files_b ok\n"
s_b_end:
s_d:      .ascii "[user] dirs ok\n"
s_d_end:
s_p:      .ascii "[user] badptr ok\n"
s_p_end:
/* ---- dados do Root Manager / Shell ---- */
s_rm_spawn: .ascii "[RootManager] lancou o Fer por spawn e delegou IPC|FB|INPUT|POWER + SPAWN|PCI|DMA (para o net-svc)\n"
s_rm_spawn_end:
s_rm_up:    .ascii "[RootManager] pronto em Ring 3; politica: somente /public/\n"
s_rm_up_end:
s_rm_yes:   .ascii "[RootManager] SIM : "
s_rm_yes_end:
s_rm_no:    .ascii "[RootManager] NAO : "
s_rm_no_end:
s_rm_bye:   .ascii "[RootManager] encerrando\n"
s_rm_bye_end:
s_denied:   .ascii "acesso negado pelo Root Manager"
s_denied_end:
s_sh_ask:   .ascii "[Shell] pedido  : "
s_sh_ask_end:
s_sh_reply: .ascii "[Shell] resposta: "
s_sh_reply_end:
s_sh_ok:    .ascii "[user] shell ok\n"
s_sh_ok_end:
s_nc:       .ascii "[user] nocaps ok\n"
s_nc_end:
s_tree_ok:  .ascii "[user] arvore ok: delegacao, revogacao em cascata e orfaos\n"
s_tree_ok_end:
p_pubread:  .ascii "/public/readme.txt"
p_pubread_end:
s_nl:       .ascii "\n"
s_nl_end:
p_secret:   .ascii "/system/shadow_passwords"
p_secret_end:
m_pub:      .ascii "conteudo publico"
m_pub_end:
sh_cases:
    RMCASE K_DATA,   /public/readme.txt
    RMCASE K_DATA,   /public/sub/inner.txt
    RMCASE K_DENIED, /system/shadow_passwords
    RMCASE K_DENIED, /public/../system/shadow_passwords
    RMCASE K_DENIED, /public/a/../../system/shadow_passwords
    RMCASE K_DENIED, /public/
    RMCASE K_DENIED, /publicx/readme.txt
    RMCASE K_DENIED, public/readme.txt
    RMCASE K_DENIED, /PUBLIC/readme.txt
    # RMCASE-RAW K_DENIED //public/readme.txt  (o assembler leria "//" como comentario em argumento de macro)
    .byte K_DENIED
    .byte 9f - 8f
8:  .ascii "//public/readme.txt"
9:
    RMCASE K_DENIED, /public/x..y
    RMCASE K_ERROR,  /public/nao_existe.txt
    RMCASE K_ERROR,  /public/sub
    .byte 0

.align 16
.global user_blob_end
user_blob_end:
