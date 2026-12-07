# Fer — Disco como serviço em Ring 3 (v0.6.0, etapa 3)

O driver **ATA PIO** saiu do kernel. Agora é o programa `userland/disk-svc`, um processo Ring 3 que só tem a
capability **`CAP_IO`** (sem arquivos, sem IPC, sem framebuffer). O kernel não contém mais nenhum código ATA.

```text
GRUB ──module2 /boot/disk.nximg disk──▶ kernel ──▶ disk-svc (Ring 3, CAP_IO)   ◀── in/out só em 0x1F0-0x1F7, 0x3F6
                                           │              ▲ drv_wait(status, buf)
              NextFS (no kernel) ─ RemoteDisk.read/write_sector ─┘   (pedido: op | lba | setor[512])
```

## Como funciona

* **Portas**: `io_in`, `io_out`, `io_ins`, `io_outs` (syscalls 25–28) exigem `CAP_IO` **e** que a porta esteja na lista
  `syscall::io_port_allowed`: ATA primário `0x1F0–0x1F7` (a de dados também em 16 bits) e `0x3F6`. Teclado, 8042, PIC, PCI,
  VGA, disco secundário, larguras erradas → `EACCES`, sem tocar no hardware. Blocos: só a porta `0x1F0`, 1–256 palavras,
  ponteiro validado antes.
* **Chamada ao driver**: `drv_wait(status, buf)` (syscall 29) entrega o resultado do pedido anterior e dorme. Para cada setor,
  o kernel escreve `op u32 | lba u32 | dados[512]` no buffer do driver, roda-o até o próximo `drv_wait` e lê o resultado.
  Só o processo-driver pode chamar `drv_wait` (os outros levam `EACCES`, mesmo com `CAP_IO`).
* **Syscalls de arquivo adiadas**: como o disco agora é Ring 3, `open/read/write/close/lseek/stat/fstat/readdir/mkdir/unlink/rmdir`
  são executadas no laço do escalonador (`RAW_FS`), não dentro da syscall — não se entra em Ring 3 de dentro de uma syscall
  (a pilha de syscall é única). O mesmo mecanismo do `spawn`.
* **Falhas**: se o driver morrer (exceção, watchdog de 6 s por pedido) o kernel o encerra, registra no log e o disco passa a
  devolver erro; o kernel continua de pé. Sem o módulo `disk` ou sem disco ATA a raiz vira RamFs (volátil).
* O driver vive **entre** os grupos de processos (não está na tabela `PROCS`), e não conta nos 8 processos do grupo.

## O que isto NÃO é (honestidade)

* **Não é "só IPC com o Root Manager".** O NextFS e o VFS continuam **dentro do kernel**; o cliente do driver é o kernel
  (por `RemoteDisk`), não o Root Manager, e a conversa usa a chamada `drv_wait` + um buffer, não mensagens IPC de 64 bytes
  (um setor de 512 bytes não cabe numa mensagem). Para o Root Manager ser o único cliente, o NextFS teria de sair do kernel
  para um serviço Ring 3 (etapa 3b, não feita).
* O driver foi lançado **pelo kernel**, não pelo Root Manager (o FS precisa existir antes de qualquer processo rodar).
* `CAP_IO` é delegável como as outras capabilities, mas nada a delega ainda.
* Só ATA PIO primary master com polling (sem DMA, sem IRQ, sem SATA/AHCI/NVMe). Cada setor custa várias syscalls: é mais lento
  que no kernel (não medi em hardware real).
* Não testado em hardware real nem KVM.

## Testes

* Host: 3 testes novos (portas/`CAP_IO`/blocos, `drv_wait`, classificação das syscalls de arquivo) + layout do protocolo.
* QEMU: boot 1/2/3 = 68/69/69 autotestes (eram 63/64/64): o NextFS monta/grava/persiste pelo driver; uma sonda em Ring 3 (sem e com
  `CAP_IO`) tenta teclado, 8042, PIC, largura 4 e `drv_wait` e é negada; `test-disk-policies` e `test-gui` passam.
* Mutação: 4 no host (porta 0x60 liberada, sem `CAP_IO`, `drv_wait` sem `CAP_IO`, bloco sem validar ponteiro) e 2 no QEMU
  (`drv_wait` de qualquer processo, `open` não adiado) — todos detectados.
