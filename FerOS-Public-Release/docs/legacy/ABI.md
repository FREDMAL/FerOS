# Fer ABI v1 (Ring 3 ⇄ kernel) — v0.5.0

Esta é a interface estável entre programas de usuário e o kernel. A implementação de
referência é `kernel/src/syscall.rs`; o comportamento é exercitado por testes de host
(`syscall::tests`, `uaccess::tests`) e, em hardware emulado, pelos programas de `kernel/src/user.S`.

## 1. Convenção de chamada (instrução `SYSCALL`)

| Registrador | Uso |
|---|---|
| `RAX` | número da syscall na entrada; **valor de retorno** na saída |
| `RDI, RSI, RDX, R10, R8, R9` | argumentos 1..6 (nesta ordem; `R10` no lugar de `RCX`) |
| `RCX, R11` | destruídos pela instrução (RIP e RFLAGS de retorno) |
| demais | **preservados** (o kernel salva/restaura todos) |

Retorno: `>= 0` sucesso; `-errno` em erro (valores abaixo). Não existe `errno` global.
Não existem strings terminadas em NUL: todo caminho é um par **(ponteiro, tamanho)**.
Interrupções ficam mascaradas durante a syscall (`FMASK` limpa IF, DF, TF, NT, AC).

## 2. Syscalls

| Nº | Nome | Argumentos | Retorno |
|---|---|---|---|
| 1 | `exit` | `code` | não retorna; código mascarado com `0xFF` |
| 2 | `write` | `fd, buf, len` | bytes escritos (fd 1/2 = console serial; fd ≥ 3 = arquivo) |
| 3 | `read` | `fd, buf, len` | bytes lidos; **0 = EOF** (fd 0 = stdin = sempre EOF por enquanto) |
| 4 | `open` | `path, path_len, flags` | novo fd (≥ 3) |
| 5 | `close` | `fd` | 0 |
| 6 | `lseek` | `fd, offset (i64), whence` | nova posição; whence 0=SET 1=CUR 2=END |
| 7 | `stat` | `path, path_len, out: *mut Stat` | 0 |
| 8 | `fstat` | `fd, out: *mut Stat` | 0 |
| 9 | `readdir` | `path, path_len, out: *mut DirEntry, start, max` | nº de entradas copiadas (`max` limitado a 64) |
| 10 | `mkdir` | `path, path_len` | 0 |
| 11 | `unlink` | `path, path_len` | 0 (só arquivos; diretório → `EISDIR`) |
| 12 | `rmdir` | `path, path_len` | 0 (só diretórios vazios) |
| 13 | `getpid` | — | pid (> 0) |
| 14 | `send` | `dest, kind, buf, len` | 0. Não bloqueia (ver §7). Exige `CAP_IPC` |
| 15 | `recv` | `out: *mut [u8;72], flags` | tamanho do payload. **Bloqueia** se a fila está vazia (ver §7). Exige `CAP_IPC` |
| 16 | `fb_info` | `out: *mut FbDesc` | 0. Exige `CAP_FB` (ver §9) |
| 17 | `input_poll` | `out: *mut Event, max` | nº de eventos (0..=32); nunca bloqueia. Exige `CAP_INPUT` |
| 18 | `time_ms` | — | milissegundos desde o boot (resolução de 10 ms, PIT a 100 Hz) |
| 19 | `sleep_ms` | `ms` | 0 após dormir; `ms` ≤ 60000 (`EINVAL` acima). Cede a CPU |
| 20 | `wall_time` | — | segundos Unix lidos do RTC (UTC, sem fuso) |
| 21 | `spawn` | `prog, caps, dest_mask` | `(endpoint << 32) \| pid` do filho. Exige `CAP_SPAWN` (ver §10) |
| 22 | `cap_revoke` | `pid, caps` | 0. Exige `CAP_SPAWN`; `pid` precisa ser descendente |
| 23 | `caps` | — | máscara de capabilities do próprio processo |
| 25 | `io_in` | `port, width` | valor lido. Exige `CAP_IO`; só portas do ATA primário (`EACCES` nas demais) |
| 26 | `io_out` | `port, width, valor` | 0. Idem |
| 27 | `io_ins` | `port=0x1F0, buf, palavras<=256` | 0. `insw` para `buf` (validado antes) |
| 28 | `io_outs` | `port=0x1F0, buf, palavras<=256` | 0. `outsw` de `buf` |
| 29 | `drv_wait` | `status, req_buf` | só o driver de disco; os demais `EACCES` (ver `docs/DISK.md`) |
| 30 | `pci_find` | `vendor, device, index` | bdf (`bus<<8\|dev<<3\|fn`). Exige `CAP_PCI`; só dispositivos de `pci::ALLOWED` (`EACCES` nos demais, mesmo existindo); `ENODEV` se não achou |
| 31 | `pci_cfg` | `bdf, off` | dword da configuração PCI (só leitura; `off<256`, múltiplo de 4). Exige `CAP_PCI` e dispositivo da lista |
| 32 | `mmio_map` | `bdf, bar` | endereço virtual da BAR, **sem cache**, usuário RW, sem execução. Exige `CAP_PCI`; só as BARs listadas (a BAR0 do VGA do QEMU é o framebuffer do kernel e não é oferecida); até 4 por processo; o kernel mede a BAR (desliga a decodificação de memória só durante a medição). Não liga bus-master/DMA |
| 24 | `power` | `op` (1 = desligar, 2 = reiniciar) | não retorna se der certo. Exige `CAP_POWER`; `EINVAL` se `op` inválida |
| outro | — | — | `-ENOSYS` (-38) |

Caminhos são **absolutos** (começam com `/`), até 255 bytes, componentes até 55 bytes.
`.` e `..` são resolvidos lexicalmente (não há symlinks). Não há diretório corrente por processo ainda.

### Flags de `open` (máscara de bits)

`O_READ=1  O_WRITE=2  O_CREATE=4  O_TRUNC=8  O_APPEND=16  O_EXCL=32`.
Exige `O_READ` ou `O_WRITE`; `O_TRUNC`/`O_APPEND` exigem `O_WRITE`; `O_EXCL` exige `O_CREATE`;
bits desconhecidos → `EINVAL`. Abrir diretório só é permitido para leitura (serve para `fstat`).

### Estruturas (little-endian, `repr(C)`)

```
Stat      (16 B): u32 ino | u32 kind (1=arquivo, 2=diretório) | u64 size
DirEntry  (64 B): u32 ino | u8 kind | u8 name_len | u16 pad | u8 name[56]   (nome sem NUL)
```

## 3. Erros (`-errno`, números POSIX)

| errno | nome | quando |
|---|---|---|
| 2 | `ENOENT` | caminho/arquivo inexistente |
| 3 | `ESRCH` | `send` para um endpoint permitido que não existe (processo já terminou) |
| 5 | `EIO` | erro de dispositivo / estrutura inconsistente |
| 9 | `EBADF` | fd inválido, fechado, 0..2 em `close`/`lseek`, ou operação incompatível com o modo de abertura |
| 11 | `EAGAIN` | `send` com a fila do destino cheia; `recv` com `RECV_NOWAIT` e fila vazia |
| 12 | `ENOMEM` | sem frames para criar o processo |
| 13 | `EACCES` | sem a capability exigida (§8) ou destino de `send` fora da máscara do processo |
| 14 | `EFAULT` | ponteiro de usuário inválido (ver §4) |
| 16 | `EBUSY` | `unlink`/`rmdir`/`mkdir` em ponto de montagem; `umount` com arquivos abertos |
| 17 | `EEXIST` | criar o que já existe (`O_EXCL`, `mkdir`) |
| 20 | `ENOTDIR` | componente intermediário não é diretório |
| 21 | `EISDIR` | `read`/`write`/`unlink` num diretório |
| 22 | `EINVAL` | flags/whence/tamanho inválido; caminho vazio ou relativo |
| 24 | `EMFILE` | tabela de 16 descritores cheia |
| 27 | `EFBIG` | arquivo > 4 MiB (NextFS; era 512 KiB até a v0.13) ou > 2 KiB (`/tmp`); a raiz em RAM (`PoolFs`) só falha por falta de blocos (`ENOSPC`, 32 MiB no total) |
| 28 | `ENOSPC` | sem setores, inodes ou entradas de diretório |
| 29 | `ESPIPE` | `lseek` em diretório |
| 36 | `ENAMETOOLONG` | componente > 55 bytes ou caminho > 255 bytes |
| 38 | `ENOSYS` | syscall inexistente |
| 39 | `ENOTEMPTY` | `rmdir` de diretório não vazio |
| 90 | `EMSGSIZE` | payload de `send` maior que 64 bytes |

## 4. Regras de ponteiros de usuário

Um intervalo `[addr, addr+len)` só é aceito se **todas** as condições valem:

1. `addr + len` não dá overflow e o intervalo está dentro da janela `[0x80_0000_0000, 0x100_0000_0000)`;
2. todas as páginas tocadas estão presentes com **U/S efetivo = 1** (o bit é o AND de todos os níveis);
3. para escrita (`read`, `stat`, `fstat`, `readdir` gravam no buffer do usuário), o bit **W efetivo = 1**
   — o código do processo (R-X) e a pilha de guarda **não** aceitam escrita do kernel em seu nome.

`len == 0` é aceito sem tocar na memória. A validação ocorre **antes** de qualquer efeito colateral:
uma chamada que falha com `EFAULT` não cria arquivo, não escreve no console e não copia parcialmente.
`len > i64::MAX` → `EINVAL`. `write`/`read` copiam em blocos de 512 B; se um erro ocorre depois de
algum progresso, a chamada devolve os bytes já transferidos.

## 5. Espaço de endereços do processo

```
0x0000_0080_0040_0000  código (R-X, U)          imagem copiada do blob de user.S (até 32 KiB)
0x0000_0080_0050_0000  dados  (RW-, NX, U)      2 páginas
0x0000_0080_007F_C000  pilha  (RW-, NX, U)      4 páginas; topo em 0x0000_0080_0080_0000
                       página abaixo da pilha e todo o resto: NÃO mapeado (guarda)
PML4[0]                identidade do kernel, compartilhada, SOMENTE supervisor
```

Nenhuma página é W+X. Cada processo tem seu próprio PML4 (CR3) e sua própria tabela de
descritores; nada é compartilhado entre processos além do mapeamento supervisor do kernel.

## 6. Ciclo de vida, falhas e limites

* Um processo termina por `exit(code)` → `Exited(code)`.
* Uma exceção de CPU em Ring 3 (`#PF`, `#GP`, `#DE`, `#UD`…) **mata o processo** → `Faulted(vetor)`;
  o kernel continua. Exceções em Ring 0 são `panic` com dump de registradores.
* Watchdog: o PIT (100 Hz) interrompe o Ring 3; um processo que consome ≥ 100 ticks (1 s) de CPU
  é morto → `Faulted(32)`. Interrupções só são entregues em Ring 3 (no kernel IF=0).
* Ao terminar (de qualquer forma) o kernel fecha todos os descritores do processo e libera todos os
  seus frames. Os testes verificam que o número de frames livres volta ao valor inicial.
* Um processo pode **bloquear** em `recv`. O kernel salva todos os registradores, roda outro processo
  e, quando chegar mensagem, **reexecuta** a instrução `syscall` (os argumentos continuam nos mesmos
  registradores). Se ninguém mais pode rodar e há processos esperando, é *deadlock*: eles são mortos com
  `Faulted(254)`. Um grupo que ultrapassa 10 000 trocas de contexto é encerrado com `Faulted(253)`.
* O watchdog de 1 s vale por **fatia de CPU** (zera a cada vez que o processo é escalonado).
* Ring 3 não executa `IN/OUT` (sem bitmap de E/S no TSS, IOPL=0), nem `HLT`, `CLI`, `MOV CRn`, `WRMSR`.

## 7. IPC (`send` / `recv`)

Mensagem entre processos, de tamanho fixo, entregue em filas de 8 posições por endpoint.

```
Mensagem recebida (72 B, little-endian):  u32 from | u16 kind | u8 len | u8 pad(0) | u8 payload[64]
```

* **`from` é carimbado pelo kernel** (endpoint do processo que chamou `send`). O usuário nunca escolhe o remetente.
* Bytes de `payload` além de `len` chegam **zerados** (não vazam lixo).
* `send(dest, kind, buf, len)`: `dest` precisa estar na **máscara de destinos** do processo (bit *n* = endpoint *n*,
  `n < 32`); caso contrário `EACCES` — **a mesma resposta** exista ou não o destino (não revela quem existe).
  `kind` cabe em 16 bits (`EINVAL`), `len <= 64` (`EMSGSIZE`), `len == 0` não toca a memória.
* `recv(out, flags)`: valida `out` (72 bytes graváveis) **antes** de retirar a mensagem da fila — um ponteiro
  ruim devolve `EFAULT` e a mensagem continua na fila. `flags`: `RECV_NOWAIT = 1`; outros bits → `EINVAL`.
* Endpoints de serviço: `1 = Root Manager`, `2 = Shell`. Protocolo `kind`: `1 READ_REQ` (payload = caminho),
  `2 DATA`, `3 DENIED`, `4 ERROR` (payload = 1 byte de errno), `9 SHUTDOWN`.

## 8. Capabilities

| Capability | Libera |
|---|---|
| `CAP_FS = 1` | `open`, `stat`, `readdir`, `mkdir`, `unlink`, `rmdir` (sem ela: `EACCES`) |
| `CAP_IPC = 2` | `send`, `recv` (e o processo precisa ter um endpoint) |
| `CAP_FB = 4` | `fb_info` e o mapeamento do framebuffer em `FB_BASE` (sem ela: `EACCES`; sem framebuffer: `ENODEV`) |
| `CAP_INPUT = 8` | `input_poll` (teclado e mouse PS/2) |
| `CAP_PCI = 128` | `pci_find`/`pci_cfg`/`mmio_map` só para dispositivos da lista (GPU HD 615, Wi-Fi 88W8897 do Surface Go, VGA padrão do QEMU usado no autoteste) |
| `CAP_IO = 64` | `io_*` nas portas do ATA primário (0x1F0–0x1F7, 0x3F6), nada mais |
| `CAP_POWER = 32` | `power` (desligar/reiniciar). Só QEMU/Bochs/VirtualBox desligam; em hardware real a CPU apenas para |
| `CAP_SPAWN = 16` | `spawn` e `cap_revoke` (ver §10) |

`read/write/close/lseek/fstat` só atuam em descritores que o próprio processo possui, e `write` nos fds 1/2
(console) e `getpid`/`exit` não exigem capability. Um processo comum começa só com `CAP_FS`, sem endpoint
(privilégio mínimo); quem usa IPC recebe capability, endpoint e máscara de destinos explicitamente.


## 9. Vídeo, entrada e imagens (v0.3.0)

**Framebuffer.** O GRUB entrega um framebuffer linear (tag Multiboot2 tipo 5, 1024x768x32). O kernel o mapeia
no processo com `CAP_FB` em `FB_BASE = 0x0000_0080_2000_0000` como página *device* (RW, NX, nunca liberada
ao encerrar o processo). `fb_info` preenche:

```
FbDesc (32 B): u64 addr | u32 width | u32 height | u32 pitch (bytes) | u8 bpp | u8 red_pos | u8 green_pos | u8 blue_pos | u64 flags (bit 0 = o kernel já mostrou a animação de boot; a GUI então não repete a dela)
```

O mapeamento é write-back (não write-combining) e a escrita é direta; não há dupla-bufferização no kernel.

**Eventos de entrada** (8 B, little-endian): `u8 kind | u8 flags | i16 a | i16 b | u16 reservado`.
`kind 1` = tecla: `a` = scancode set 1 (`0x100 | cod` com prefixo E0), `flags` bit0 = pressionada;
`kind 2` = mouse: `a`,`b` = dx,dy, `flags` = botões (bits 0..2). Eventos de mouse consecutivos com os mesmos
botões são fundidos na fila (64 posições); eventos que não cabem são descartados e contados. A tradução
scancode → caractere é feita no usuário (somente layout US).

**Imagens NXIMG1** (produzidas por `scripts/pack-image.py` a partir dos PT_LOAD de um ELF):

```
Header (32 B):  "NXIMG1\0\0" | u64 entry | u32 heap_pages | u32 stack_pages | u32 nsegs | u32 0
Segmento (24 B): u64 vaddr | u32 file_off | u32 file_len | u32 mem_len | u32 perm (R=1 W=2 X=4)
```

O parser valida limites, alinhamento, sobreposição, W^X e o ponto de entrada. Layout (base `USER_BASE = 0x80_0000_0000`):

| Região | Endereço | Observação |
|---|---|---|
| Imagem | `USER_BASE + 0x100_0000` (16 MiB máx.) | segmentos conforme `perm` |
| Heap | `USER_BASE + 0x1000_0000` | até 8192 páginas (32 MiB) |
| Framebuffer | `USER_BASE + 0x2000_0000` | só com `CAP_FB` |
| BARs PCI (MMIO) | `USER_BASE + 0x2800_0000` | 4 janelas de 32 MiB, só com `CAP_PCI` |
| Pilha | topo em `USER_BASE + 0x3000_0000` | 4..256 páginas + página de guarda |

**SSE.** O kernel não usa XMM; habilita SSE/SSE2 para Ring 3 e salva/restaura FXSAVE por processo.

**Dormir.** `sleep_ms` e a espera por entrada não contam como CPU; o watchdog de processos de imagem é de 30 s
por fatia. Se todos dormem, a CPU espera com `sti; hlt` e a fila de entrada é bombeada.

## 10. Árvore de processos, delegação e revogação (v0.5.0)

Regras puras em `kernel/src/tree.rs` (testadas no host); detalhes e exemplo em `docs/TREE.md`.

* `spawn(prog, caps, dest_mask)`: `prog` é um número do **catálogo do kernel** (não há caminho nem ELF). O filho recebe
  **só** `caps ⊆ caps do pai` (atenuação monotônica: pedir o que o pai não tem → `EPERM`; bit desconhecido → `EINVAL`).
* `dest_mask`: bits `n ≥ 1` = endpoints que o pai já alcança; **bit 0 = "o filho pode escrever ao pai"**. Destino fora do
  alcance do pai → `EPERM`; máscara sem `CAP_IPC` no filho → `EINVAL`.
* O **kernel** escolhe o endpoint do filho (3..31, exclusivo) — o pai não escolhe, então não ocupa os endereços de serviço 1 e 2.
  O pai passa a poder escrever ao filho. Retorno: `(endpoint << 32) | pid` (endpoint 0 se o filho não tem `CAP_IPC`).
* Limites: profundidade 4 (raiz = 0) e `MAX_PROCS = 8` por grupo → `EAGAIN`. Programa inexistente → `ENOENT`.
* `cap_revoke(pid, caps)`: só um **ancestral estrito** revoga; vale para o alvo **e todos os descendentes**. Alvo inexistente,
  irmão, o próprio chamador ou fora da árvore → o mesmo `ESRCH` (não revela quem existe). `CAP_FB` não é revogável
  (`EINVAL`): o mapeamento do framebuffer não pode ser retirado em execução.
* Quando um processo termina (exit, falta, watchdog), **todos os seus descendentes são encerrados** com `Faulted(0xFC)`.

## Syscalls 33–34 (v0.14.0) — DMA (`CAP_DMA` = bit 8)
- `33 dma_alloc(paginas, ptr_fisico_out) -> vaddr`: `paginas` 1..=256 contíguas fisicamente, mapeadas RW/NX em `USER_BASE + 0x4000_0000` (acumulado ≤ 4096 páginas por processo); grava o endereço físico (u64) em `ptr_fisico_out`. Erros: `-22` (argumento/ponteiro), `-12` (sem memória contígua).
- `34 pci_busmaster(bdf, ligar 0|1) -> 0`: liga/desliga bus-master + memória de um dispositivo da lista com `dma` (hoje só 8086:100E). `-13` se o dispositivo não permite DMA, `-19` se não existe. Encerrar o processo desliga o bus-master.
- **Sem IOMMU**: quem tem isto controla a memória física pelo dispositivo.

## Syscalls 44–45 — mapa de memória do boot (C3.72)

As duas chamadas exigem `CAP_BOOTMAP` e são estritamente somente-leitura:

- `44 boot_mmap_count() -> n`: número de entradas do snapshot Multiboot2 (0..64).
- `45 boot_mmap_entry(indice, out) -> 0`: copia 24 bytes para o buffer Ring 3 validado: `u64 base | u64 len | u32 tipo | u32 reservado(0)`. Índice fora do snapshot devolve `ENODEV`; ponteiro inválido devolve `EFAULT`.
- `46 boot_mmap_audit(out) -> 0`: copia 32 bytes de metadados estruturais C3.75: `u32 tags | u32 entry_size | u32 version | u32 entradas_completas | u32 bytes_residuais | u32 tipos_desconhecidos | u64 bytes_desconhecidos`. Somente leitura; exige `CAP_BOOTMAP`.

O snapshot é copiado uma vez no boot. Não mapeia nem lê o conteúdo das regiões físicas. O mapa é o formato normalizado entregue pelo GRUB via Multiboot2, não o mapa UEFI bruto.

Capability adicional: `CAP_BOOTMAP = 512` libera somente a consulta do snapshot Multiboot2; não concede PCI, MMIO ou DMA.

## Syscalls 62–81 — Kernel Kit BeOS/Haiku (C3.174)

Sem capability: todo processo pode criar e usar seus objetos. Objetos pertencem ao processo (team) que os criou e são
apagados quando ele termina. Erros: `-22` valor inválido, `-12` sem memória/tabela cheia, `-1` não permitido,
`-11` não esperaria (`B_WOULD_BLOCK`), `-110` tempo esgotado, `-14` ponteiro inválido, `-1001` semáforo inválido,
`-1002` porta inválida, `-1003` área inválida, `-1004`/`-1005` sem semáforos/portas livres, `-3` thread inexistente.
Flags de espera: `0x8` = prazo relativo (µs), `0x10` = prazo absoluto (µs de `system_time`); sem elas = espera infinita;
prazo relativo 0 = não espera. `0x2` em `release_sem_etc` = `B_DO_NOT_RESCHEDULE`.

| Nº | Chamada | Argumentos → retorno |
|----|---------|----------------------|
| 62 | `create_sem` | `(contagem, nome, nome_len, flags)` → id (`flags 0x1000` = mutex com herança de prioridade) |
| 63 | `delete_sem` | `(id)` → 0; quem esperava recebe `-1001` |
| 64 | `acquire_sem_etc` | `(id, unidades, flags, prazo_us)` → 0 |
| 65 | `release_sem_etc` | `(id, unidades, flags)` → 0 |
| 66 | `get_sem_count` | `(id)` → livres − pedidas por quem espera |
| 67 | `create_port` | `(capacidade 1..64, nome, nome_len)` → id |
| 68/69 | `delete_port`/`close_port` | `(id)` → 0 |
| 70 | `write_port_etc` | `(id, código, buf, len ≤ 1024, flags, prazo_us)` → 0 |
| 71 | `read_port_etc` | `(id, *código, buf, tamanho, flags, prazo_us)` → tamanho real da mensagem |
| 72 | `port_info` | `(id, 0 = na fila | 1 = capacidade | 2 = port_buffer_size_etc, flags, prazo)` |
| 73 | `find_port` | `(nome, nome_len)` → id |
| 74 | `create_area` | `(nome, nome_len, páginas ≤ 4096, proteção, *endereço)` → id |
| 75 | `clone_area` | `(nome, nome_len, id_origem, proteção, *[endereço, páginas])` → id |
| 76 | `delete_area` | `(id)` → 0 |
| 77 | `area_for` | `(endereço)` → id |
| 78 | `system_time` | `()` → µs desde o boot |
| 79 | `snooze_until` | `(instante_us, flags)` → 0 |
| 80 | `set_thread_priority` | `(tid ou 0, 0..120 ou −1 = consultar)` → prioridade anterior |
| 81 | `time_source` | `(0, nome, len)` criar · `(1, id, perf, real, drift | ligado<<32)` publicar · `(2, id, *perf)` agora · `(3, id, perf, *real)` instante real · `(4, id)` apagar |

Proteção de área: `1` leitura, `2` escrita, `0x100` clonável por outro team. A área é mapeada no MESMO endereço em todos
os teams que a enxergam; sem `2` o clone é só leitura.
