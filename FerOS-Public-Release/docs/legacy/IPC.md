# Fer — IPC, Root Manager e Shell (v0.5.0)

Esta versão implementa o primeiro trecho da “árvore” do desenho NestOs/Fer: a **Shell** (folha) não toca no
disco; ela pede ao **Root Manager** (pai), que diz SIM ou NÃO e só então lê o arquivo. O kernel é o canal e o
fiscal de identidade e de capabilities, não o decisor da política.

```text
  Shell (Ring 3, endpoint 2)                     Root Manager (Ring 3, endpoint 1)
  CAP_IPC; só envia ao endpoint 1                CAP_FS + CAP_IPC; só envia ao endpoint 2
        │  send(1, READ_REQ, "/public/readme.txt")            │
        ├────────────────────────────────────────────────────▶│  política: só /public/…, sem "..", sem NUL
        │                                                     │  SIM  → open/read/close (CAP_FS) → DATA
        │◀────────────────────────────────────────────────────┤  NÃO  → DENIED  |  falha de leitura → ERROR
        │  recv(...)  (bloqueia; o kernel roda o Root Manager) │
        ▼                                                     ▼
                       kernel: carimba `from`, aplica máscara e capabilities, escalona
```

## O que o kernel garante (e os testes provam)

| Garantia | Onde é testada |
|---|---|
| A Shell não abre arquivos nem diretamente: `open` → `EACCES` | `syscall::tests::capabilities_*`; Shell em Ring 3 (passo 1) |
| A Shell só alcança o Root Manager: `send` a outro endpoint ou a si mesma → `EACCES` | `send_checks_permission_first…`; Shell (passos 2–3) |
| `EACCES` é idêntico para destino existente e inexistente (não vaza quem existe) | `send_checks_permission_first…` |
| O remetente não é forjável (`from` vem do kernel) | `ipc_roundtrip_stamps_the_sender…` |
| `recv` com ponteiro ruim não perde a mensagem | `recv_with_bad_pointer_does_not_consume…` |
| Retomada após bloqueio reexecuta a `syscall` certa, sem herdar IOPL | `process::tests::retry_context_*` |
| Deadlock não trava o kernel | `sched::tests` + boot: `waiter` → `Faulted(254)` |
| Ping-pong infinito é interrompido (10 000 trocas) | boot: `ping`/`pong` → `Faulted(253)` |
| Endpoints e frames são liberados ao terminar | boot: “nenhum frame vazou”, “endpoints removidos” |
| O segredo em `/system/shadow_passwords` nunca chega ao console | `scripts/test-qemu.sh` (`expect_not SEGREDO-NAO-VAZAR`) |

## Política do Root Manager

Fonte única de verdade em Rust: `ipc::proto::rm_allows`. O Root Manager em Ring 3 (`user.S`, `rm_policy`) é a mesma
regra em assembly. Dois testes impedem que divirjam: `shell_case_table_in_user_s_agrees_with_the_reference_policy`
lê a tabela de 13 casos do `user.S` e confere cada um contra `rm_allows`; no boot, a Shell em Ring 3 executa a mesma
tabela contra o Root Manager real e exige a resposta esperada (DATA / DENIED / ERROR).

Permitido: `/public/<algo>`. Negado: `/system/…`, `/public/` sozinho, `/publicx/…`, caminhos relativos, `/PUBLIC/…`,
`//public/…`, qualquer `..` (inclusive `x..y`, por conservadorismo) e NUL embutido. Caminhos permitidos que não
podem ser lidos (inexistente, diretório) voltam como `ERROR` com o errno, não como `DENIED`.

## Escalonador

Cooperativo, round-robin (`sched.rs`, lógica pura testada no host; a troca de contexto está em `trap.S::enter_ctx`).
Só deixa a CPU quem termina, morre ou bloqueia em `recv`. Não há preempção entre processos; o watchdog do PIT continua
matando quem passa de 1 s numa fatia. Máximo de 4 processos por grupo (`MAX_PROCS`).

**v0.3.0 — sono e ociosidade.** Um processo pode dormir (`sleep_ms`, ≤ 60 s); o escalonador o acorda quando
`now_ms` passa do prazo. Se todos dormem, devolve `Idle`: o kernel espera com `sti; hlt; cli` e bombeia a entrada PS/2.
Deadlock só é declarado quando ninguém dorme; o contador de trocas (limite 10 000) é zerado quando um dormente acorda,
senão um programa gráfico de longa duração seria encerrado. Processos de imagem (GUI) têm watchdog de 30 s por fatia.

## Pilhas e páginas de guarda (correção de um defeito latente)

Ao integrar o escalonador o boot passou a corromper a IDT: o pico da pilha de boot era **83 848 bytes** (o
`NextFs` tem 20 KiB e é movido por valor várias vezes em `init_filesystems`) e a pilha antiga tinha 64 KiB, logo
acima da IDT. Correção: pilha de boot de 256 KiB, **páginas de guarda desmapeadas** abaixo das três pilhas (boot,
syscall e IST1) e dois autotestes que medem o pico de uso e exigem ficar abaixo de 75 %.

## Limites

Sem `fork/exec` (os programas vêm do blob embutido), sem memória compartilhada, sem filas por prioridade, sem
timeout em `recv`, sem revogação de capabilities em tempo de execução, no máximo 32 endpoints endereçáveis.
O Root Manager ainda lê arquivos pelo VFS do kernel (o driver ATA continua dentro do kernel): o “driver de disco
isolado” do desenho original **não** foi feito.

## Endpoints de filhos (v0.5.0)

`Ipc::claim(id)` é a versão **exclusiva** de `register`: falha com `EEXIST` se o endpoint já existe. O `spawn` usa `claim`
para escolher o endereço do filho. (O `register` idempotente fazia dois processos dividirem a mesma fila; o teste da árvore
no QEMU pegou isso.) Ver `docs/TREE.md`.
