# Desempenho (v0.11.0) — medido, não presumido

Metodologia: microbenchmarks no host (`userland/fer-core/tests/bench.rs`, `cargo test --release -- --ignored --nocapture`)
e logs do QEMU/TCG (sem KVM, resolução de ~10 ms). Números de TCG são ruidosos e **não** representam hardware real.

## O que mudou e o que medimos
| Item | Antes | Depois | Observação |
|---|---|---|---|
| Leituras ao driver de disco (cache de 32 setores, write-through, `CachedDisk`) | base | **-83 %** | Ring 3 `disk-svc` recebe bem menos pedidos; tempo de boot não mudou |
| Apresentação com rotação (blocos 16x16) | 5,3 ms | **2,9 ms** | cache-friendly; resultado idêntico pixel a pixel (testado) |
| Apresentação por linhas (`RowPresenter`) | cópia completa de 3 MiB (14,2 ms no Surface Go) | **ligada na GUI** | guarda só um hash de 64 bits por linha (~6 KiB, não os 4 MiB do `Presenter`) e escreve no framebuffer só as linhas que mudaram, com escritas de 128 bits (`copy_u32`); idêntica pixel a pixel à cópia completa (testado); sem rotação o quadro vai inteiro. **Não medido no aparelho ainda** |
| (histórico) Apresentação incremental com cópia do quadro anterior (`Presenter`/`AutoPresenter`) | — | **desligada na GUI** | existe e é testada (idêntica pixel a pixel), mas reteria +4 MiB no heap de 32 MiB: com ela, girar a tela causou *falta de memória* (pânico) no teste de GUI. A GUI usava `AutoPresenter::full_only()` (substituído pelo `RowPresenter`) |
| Sombra (`Canvas::shadow`) | margem 2·blur+2 | margem blur+1 | cobertura já é 0 além de blur; saída idêntica (goldens passam); ganho não mensurável |
| Alocador de quadros (dica de busca) | — | — | sem ganho mensurável; mantido por ser inofensivo |
| GRUB `timeout` | 3 s | **1 s** | o maior ganho de boot visível; entrada padrão inalterada |

## O que NÃO foi otimizado (e por quê)
- Tempo de autotestes: dominado pelo teste proposital de watchdog (~1 s).
- Painel de ajustes: ~7 ms/quadro no host; a sombra não era o gargalo; não identifiquei um corte simples sem mudar o visual.
- Apresentação incremental só ganha se escrita na VRAM for mais lenta que comparar; **não validado em hardware real** (no TCG o modo completo venceu).

## Sobre o esboço `ExtremeRootManager`
Não foi adotado literalmente: `sender_id` vindo do chamador é falsificável (o kernel já carimba o remetente no IPC) e
as capacidades já são máscara de bits O(1). `payload_addr` bruto exigiria validação de endereço do remetente.

## Achado importante: o heap do Fer está apertado
O alocador de classes (potências de 2, sem fusão) não reaproveita blocos entre classes. Medido no QEMU: pico de **29,3 MiB de 32 MiB**
após as 4 rotações (17,9 MiB em uso). Isso já era uma margem fina antes da v0.11.0; o modo incremental estourou. Próximo passo
real de desempenho/robustez: reduzir o pico ao girar (caches por tamanho de tela) ou aumentar `HEAP_PAGES` (muda o ABI/imagem).
