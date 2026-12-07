# Fer v0.24.0 — auditoria e correções (kernel, drivers e libs)

Auditoria feita sobre o pacote `Fer-v0.24.0-Bateria2-usb15.zip`. Foram revisados à mão o kernel inteiro na fronteira Ring 3 → kernel
(syscalls, uaccess, paginação, alocador de frames, VFS, NextFS, IPC, árvore de processos, escalonador, ACPI, PCI/DMA, carregador
NXIMG1). Os parsers do userland que recebem dados de fora (pendrive, web, firmware) passaram por *fuzzing* de mutação. Tudo foi
recompilado e validado no QEMU com os próprios testes do projeto.

## Bugs corrigidos

| # | Gravidade | Onde | Problema | Correção |
|---|-----------|------|----------|----------|
| 1 | **Alta** (corrupção de memória) | `kernel/src/process.rs`, `kernel.rs` | O processo guardava só **um** dispositivo com bus-master (`busmaster: Option<u16>`). A GUI liga DMA no HD Audio, no xHCI e no Wi-Fi; se ela morresse (falta, watchdog), só o **último** era desligado e os outros continuavam fazendo DMA em frames já devolvidos ao alocador (memória de outro processo ou do kernel). | Tabela com até 8 dispositivos por processo; ao morrer, **todos** são desligados antes de liberar a memória. Tabela cheia: o pedido é recusado (`-ENOMEM`) e o dispositivo é desligado de novo. +1 teste. |
| 2 | **Alta** (vazamento/corrupção de dados) | `kernel/src/vfs/table.rs` | `unlink`/`rmdir` de um arquivo **aberto** liberava o inode na hora (NextFS e RamFs). O descritor antigo passava a ler e escrever no **próximo arquivo criado** com o mesmo número de inode, inclusive em outra pasta e de outro processo. | O VFS conta descritores por `(montagem, inode)` em todos os processos; apagar algo aberto devolve `EBUSY`. Os chamadores existentes (GUI, net-svc) já fecham antes de apagar. +1 teste; 1 teste antigo que apagava arquivo aberto foi ajustado. |
| 3 | **Alta** (GUI aborta) | `userland/nxrt/src/alloc_pool.rs`, `fer-gui/src/media.rs` | O alocador do userland recusava blocos acima de **16 MiB**, mas a GUI pede até **64 MiB** para carregar uma música na RAM (`Vec::with_capacity(tamanho)`). Resultado: `handle_alloc_error` → **abort da GUI ao tocar qualquer MP3/WAV maior que 16 MiB** (~7 min a 320 kbps). O mesmo valia para abrir fotos grandes (`read_head`, até 48 MB). | Teto do alocador passou a 64 MiB. Nos pontos que dependem do tamanho do arquivo, a alocação passou a ser falível (`try_reserve`): sem memória contígua, a música toca **lida direto do pendrive** (modo que já existia) e a foto mostra "não consegui ler", sem derrubar a GUI. +1 teste. |
| 4 | **Alta** (GUI aborta por página web) | `userland/netcore/src/html.rs` | Achado por fuzzing: um bloco CSS sem `}` terminando num caractere de 2 a 4 bytes (ou em UTF-8 inválido, que vira U+FFFD) fazia o parser cortar a string no meio do caractere → panic → **abort da GUI ao abrir a página**. Qualquer site podia derrubar o sistema gráfico. | Avança pelo tamanho real do caractere (`c.len_utf8()`). +1 teste com os casos achados. Mais 40 000 entradas de fuzz sem falhas. |
| 5 | Média | `kernel/src/kernel.rs` | O tempo que o **driver de disco** (Ring 3) gasta atendendo uma syscall de arquivo contava como CPU do processo que pediu. Uma cópia grande para o disco podia matar a GUI pelo watchdog. | O prazo do watchdog é estendido pelo tempo gasto atendendo aquele pedido. |
| 6 | Média | `userland/xhcicore/src/driver.rs` | Numa resposta de controle curta (o dispositivo devolve menos bytes que o pedido), o resto do buffer vinha com bytes da transferência **anterior**, de outro dispositivo, e era interpretado como descritor deste (interfaces/endpoints errados). | Buffer zerado antes de cada leitura de controle; `parse_config` para no fim real. |
| 7 | Baixa | `kernel/src/paging.rs` | `split_huge_2m` copiava só W/U/NX: dividir uma página de 2 MiB **sem cache** (MMIO/framebuffer) a transformava em write-back. Hoje só é usado no boot em RAM comum, então era latente. | Preserva PWT/PCD/Global e converte o bit PAT de 2 MiB para o de 4 KiB. +1 teste. |
| 8 | Média (testes) | `userland/mp3core/src/tests.rs` | Uma chave fora do lugar colocava os dois testes de **WAV** (e o gerador de WAV) **dentro** de outra função de teste: eles **nunca rodavam**. | Chave corrigida; os 2 testes de WAV rodam e passam (mp3core 15 → 17). |
| 9 | Média (testes) | `userland/corocore/src/lib.rs` | Os testes de corrotina falhavam em ~1/3 das execuções (SIGSEGV/SIGABRT): a corrotina "atual" era um `static` global e o `cargo test` roda testes em threads paralelas. No aparelho (uma thread só) não ocorre. | Nos testes, o ponteiro é por thread; no aparelho continua `static`. 0 falhas em 100 execuções. |
| 10 | Testes desatualizados | `scripts/test-gui.py` | (a) esperava 4→5 entradas na raiz, mas o sistema já cria mais pastas (8→9); (b) `screendump` com espera fixa de 1 s quebrava com a VM ocupada; (c) comparava a home com uma captura anterior ao passo "Papel de parede", que troca o fundo. O teste de GUI **nunca chegava ao fim** no pacote original. | Contagem relativa, espera pelo arquivo do `screendump` e referência recapturada. GUI: 99/99. |

Limpezas: avisos do compilador do kernel zerados (import sem uso, `mut` desnecessário); imports sem uso nos testes do userland;
parênteses desnecessários em `fer-gui`; operação `x & 0` no simulador xHCI explicitada; comentário do `net-svc/rng.rs`
corrigido (ele dizia que a saída do RDRAND passava por SHA-256, o que o código não faz; o RDRAND já sai condicionado pelo hardware).

## Validação (tudo executado aqui, a partir do código corrigido)

Ambiente: Ubuntu 24.04, Rust 1.97.0 stable + `RUSTC_BOOTSTRAP=1` + `rust-src` 1.97.0 (o mesmo "toolchain alternativo" do README),
QEMU 8.2.2 (TCG), GRUB 2.12.

| Etapa | Antes | Depois |
|-------|-------|--------|
| `cargo test` kernel (host) | 173 + drivers, 2 avisos | **201/201**, 0 avisos |
| `cargo test` userland (host) | ~505 (2 testes de WAV mortos; corocore intermitente) | **509/509** |
| Build bare-metal kernel + userland + ISO | ok | ok |
| `test-qemu.sh` (3 boots, persistência, SMEP) | 70/71/71 | **70/71/71** |
| `test-disk-policies.sh` | ok | **ok** |
| `test-gui.py` (E2E por pixels) | **travava no meio** (1 falha + exceção) | **99/99** |
| `test-net.py` (e1000 + TCP/IP + HTTP) | não executado | **42/42** |
| `test-tls.py` (HTTPS com CA de teste) | não executado | **20/20** |

Fuzzing (modo debug, com checagem de overflow e de limites; sementes reais geradas com `mkfs.vfat`/`mkfs.exfat`/`mkntfs`/`genisoimage`/`iasl`):

| Alvo | Entradas | Resultado |
|------|----------|-----------|
| `fatcore` (MBR + FAT12/16/32, exFAT, NTFS, ISO9660): montar, listar e ler a árvore | 30 000 | sem falhas |
| `jpegcore` (decode, miniatura, escala) | 36 000 | sem falhas |
| `netcore::image` (PNG em fluxo, PNG/JPEG) | 46 000 | sem falhas |
| `mp3core` (MP3/MP2/WAV, diagnóstico) | 21 000 | sem falhas |
| `amlcore` (interpretador AML do DSDT) | 66 000 | sem falhas |
| `netcore::html` / HTTP / URL | 46 000 | **bug #4 achado e corrigido**; depois 40 000 sem falhas |

## O que NÃO foi possível validar / observações honestas

- **Hardware real (Surface Go)**: nada aqui roda no aparelho. Os drivers de toque, bateria, som, Wi-Fi e xHCI reais só foram
  exercitados nos simuladores/testes de host do próprio projeto.
- **`gui.nximg` está no limite**: 23,2 MB para um teto de 24 MiB (`image::MAX_IMAGE_PAGES`). Quase qualquer asset novo (música,
  papel de parede) vai fazer a imagem ser recusada no boot.
- **Heap da GUI (96 MiB) com blocos em potência de 2 e sem coalescência**: músicas grandes podem não caber na RAM depois de muito
  uso. Agora isso degrada para "ler do pendrive" em vez de abortar, mas a solução de fundo é um alocador com coalescência.
- **Revogar `CAP_PCI`/`CAP_DMA`** de um processo não desfaz MMIO já mapeado nem bus-master já ligado (é uma limitação de projeto,
  não mexi).
- **Crypto do HTTPS**: usa `rustls-rustcrypto 0.0.2-alpha` (o próprio crate se declara alfa). Funciona nos testes, mas não é
  uma base auditada.
- Avisos de *dead code* na GUI (métodos e campos não usados) foram mantidos de propósito: são partes de recursos em andamento.

## Etapa C1 — contexto e quantum
- `TrapFrame` agora possui asserções de layout e detecção de origem Ring 3.
- `UserCtx::from_trap_frame` captura registradores e saneia RFLAGS, recusando frames Ring 0.
- `QuantumBudget` modela expiração/recarga do quantum de 50 ms.
- Não ativar preempção: `SAVED_KERNEL_RSP` ainda é global e precisa virar continuação por processo antes da alternância em IRQ.
