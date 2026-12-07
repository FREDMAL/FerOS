# Fer v0.5.0 — drivers e NextFS v2 (experimental)

## Drivers

- **ATA PIO primary master** (`kernel/src/storage.rs`, módulo `ata`): IDENTIFY, LBA28, leitura/escrita de
  setores de 512 B, polling com limite de espera, detecção de ERR/DF e FLUSH CACHE após cada escrita.
  Sem IRQ; síncrono; só deve ser chamado em contexto de kernel.
- **PS/2 (scancode cru) e VGA texto** (`kernel/src/devices.rs`): inalterados desde a v0.2.3.
- **Serial COM1** (`kernel/src/serial.rs`): saída de log e console dos processos (`write` nos fds 1 e 2).

## NextFS v2 (`kernel/src/nextfs.rs`)

O NextFS v1 (diretório raiz plano, sem escrita parcial) foi **substituído**. O v2 não é compatível com o v1.

```text
LBA 0          reservado (boot)
LBA 1          superbloco: "NEXTFS02", versão 2, geometria, CRC32 nos últimos 4 bytes
LBA 2..10      bitmap de setores (1 bit/setor; até 32768 setores = 16 MiB)
LBA 10..42     tabela de inodes: 256 inodes × 64 B (CRC32 por inode)
LBA 42..       dados
```

* **Inodes e diretórios reais**: inode 1 é a raiz; diretórios aninhados são entradas de 64 B
  (`ino, tipo, tamanho do nome, nome[56]`) guardadas no extent do próprio diretório, que cresce
  (até 16 setores = 128 entradas) relocando o extent quando necessário.
* **Arquivos**: um extent contíguo por arquivo, até 1024 setores (512 KiB). `write_at` faz **escrita parcial
  e append de verdade** (leitura-modificação-escrita por setor); crescer além da capacidade realoca o extent.
  Invariante: bytes do extent além de `size` são sempre zero, então lacunas (`lseek` além do EOF) leem como zero
  e `truncate` seguido de crescimento não ressuscita dados antigos.
* **Nomes**: 1–55 bytes ASCII imprimível (0x21–0x7E) sem `/`; `.` e `..` são reservados.
* **Integridade**: `mount` valida CRC do superbloco e de cada inode, limites e consistência dos extents com o
  bitmap; qualquer divergência → `Corrupt` e **nada é escrito**.
* **Ordem de escrita (sem journal)**: reservar extent (bitmap) → copiar/gravar dados → gravar inode (commit)
  → liberar extent antigo. Uma queda de energia no meio pode **vazar** setores, mas não deve fazer um inode
  apontar para dados inexistentes. Ainda **não há fsck, journal, permissões nem concorrência**.

### Política de formatação (segurança dos dados)

`NextFs::mount` nunca formata. O kernel só formata automaticamente quando o setor 1 do disco é **inteiramente
zero** (disco virgem). Disco com qualquer outro conteúdo (inclusive NextFS v1) ou volume corrompido
**não é tocado**: o kernel avisa e usa um RamFs volátil como `/`. Verificado no QEMU comparando o hash do
disco antes/depois. Para recomeçar: `make reset-disk`. **Não conecte discos com dados importantes.**

## Teste

```bash
make iso && make test-qemu
```

`scripts/test-qemu.sh` cria um disco virgem de 16 MiB e faz três boots: (1) formata e roda os autotestes;
(2) remonta o mesmo disco e prova que `/data/persist.txt` e o contador de boots sobreviveram;
(3) repete com `-cpu max` (SMEP). O contador de boots (`/data/boot_count`) é o marcador de persistência.
