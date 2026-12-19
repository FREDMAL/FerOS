# FerOS — estrutura própria (C14)

Sistema operacional em Rust: kernel SMP x86_64 com processos em Ring 3,
drivers e serviços isolados, interface gráfica, rede (HTTP/TLS), mídia
(MP3/Opus/FLAC/Vorbis, H.264/VP8/VP9/AV1) e aplicativos em processos próprios.

A C14 conclui a migração da árvore legada C3.201 (que seguia o kernel NT e o
modelo BeOS) para a estrutura própria iniciada na C1. Veja
`docs/ARCHITECTURE.md`, `docs/MIGRATION.md`, `docs/STATUS-C14.md`, `docs/STATUS-C15.md`, `docs/STATUS-C16.md`, `docs/STATUS-C17.md`, `docs/STATUS-C18.md`, `docs/STATUS-C19.md`, `docs/STATUS-C20.md`, `docs/STATUS-C21.md`, `docs/STATUS-C22.md`, `docs/STATUS-C22.10.md`, `docs/STATUS-C23.md`, `docs/STATUS-C24.md`, `docs/STATUS-C25.md`, `docs/STATUS-C26.md`, `docs/STATUS-C27.md`, `docs/ROADMAP-NAVEGADOR.md` (e `docs/ISOLAMENTO.md`) e
`docs/INSTALADOR.md` (instalação e atualização A/B).

```
boot/        imagem de boot x86_64 (Multiboot2 + preflight C13 + GRUB); loaders futuros
kernel/      kernel: arch, boot, platform, mem, sched, proc, ipc, kobj, sync, irq,
             syscall, fs, io, ring0, runtime, diag, init
sdk/         contratos (fer-abi, fer-cap, fer-ipc, fer-pkg, fer-ui) e bibliotecas
             compartilhadas (fer-core, fer-window, fer-mediagraph)
system/      supervisor, runtimes (fer-rt, netcore, web-engine, media), drivers Ring 3
             (storage, bus, display, audio, input, network) e serviços
             (display-svc, media-svc, net-svc, storage-svc, security-svc)
apps/        shell, browser, files, photos, media-player, demo
third_party/ decodificadores VP8/VP9/AV1 adaptados para no_std
tools/       build, fer-pack, qemu, contracts, bench, fuzz, vectors, golden-tests, host-demo
assets/      recursos visuais compartilhados
docs/        arquitetura, ADRs, status por etapa e docs/legacy (histórico C3)
```

## Uso rápido
```sh
make check          # verificação de host
make test           # testes de host (kernel + bibliotecas)
make iso            # build/feros-v0.25.0.iso (kernel + userland + GRUB)
make run            # QEMU
make contracts      # contratos estáticos herdados da C3
make test-install   # QEMU: instala pela ISO, sobe o disco por UEFI, atualiza e volta sozinho
make update         # repositório de atualização assinado (build/update) + make serve-update
make atualizacao    # C18: compila, assina e publica uma versão nova; o FerOS instalado baixa sozinho
make proteger-chave # C18: cifra a chave de assinatura com senha
make test-freeze    # C18: QEMU: navegador + barra + fechar janela com página pesada, sem travar a interface
make test-install-nvme # C19: instala num SSD NVMe e sobe só por ele (UEFI)
make test-install-sd   # C19: instala num cartão SD (SDHCI, o mesmo driver do eMMC)
make test-selfheal     # C21/C22: derruba disco, acpi-svc, net-svc, usb-svc, audio-svc e input-svc de propósito; a interface continua e eles voltam
make test-disk-batch   # C22: disco com e sem lote de setores (dois boots, mesmo build)
make test-iommu        # C22: o kernel lê a DMAR (IOMMU VT-d) numa q35 com intel-iommu
make test-surface      # C27.4: boot com o que o Surface Go tem de diferente (UEFI, 4 processadores, PIT mudo, relógio TSC)
make test-toque        # C22.2: arrastar com o toque em processo próprio (painel sintético; continuidade do arrasto)
```
Detalhes de toolchain e targets em `docs/BUILD.md`.

## Histórico de etapas
C1 fundação · C2 contratos · C3 núcleo · C4/C5 memória · C6 processos ·
C7 escalonador · C8 contexto · C9 interrupções/timer · C10 boot x86_64 ·
C11 IDT/memória · C12 PMM · C13 buddy/SMP/ACPI/APIC/framebuffer ·
C14 estrutura própria com todo o sistema da C3.201 · C15 falhas herdadas corrigidas (disco ATA, shell, CSS, relógio de áudio), ABI de syscalls única e runtime dividido · C16 modelos C3–C7 ligados ao mecanismo em execução e Configurações reorganizadas · C17 Instalador + atualização A/B assinada pela rede, IRQ do disco corrigida, test-gui reescrito · C18 travamentos da multitarefa medidos e corrigidos e `make atualizacao` com download em segundo plano · C19 driver do disco interno do Surface Go (NVMe e eMMC) · C20 arquivos grandes, seleção múltipla e Calculadora · **C21 auto-recuperação: driver de disco, bateria/botões (acpi-svc, fora da interface), rede e mídia são recriados sozinhos quando caem** · **C22 USB, som, toque e sensores em processos próprios (supervisionados), disco em lotes de 8 KiB, mapa do IOMMU** · **C22.10 Compasso: um relógio de quadros único para a interface (prazo pelo custo, animação no instante do vblank, cadência estável, regra do feixe sem rasgo no buffer único, dano em várias passadas)** · **C23 navegador próprio, etapa N1: busca pela barra, HTTP/1.1 com gzip, cookies, endereço longo e final, meta refresh, linha de base do JavaScript (mapa até o YouTube em `docs/ROADMAP-NAVEGADOR.md`)** · **C24 navegador N2 (conexão mantida, cache HTTP, cookies no disco, `Range`, resposta em fluxo, codec HTTP/2) e N2½ (analisador HTML5 pela especificação, 1792/1792 no html5lib, um DOM só e `requestAnimationFrame` no quadro do Compasso); toque: a tela apaga sozinha mesmo com app aberto e o painel é reaberto ao apagar e ao acordar** · **C25 dreno de bateria corrigido (dica de energia ao kernel, EPP pelo modo, acordadas alinhadas, processador 0 sem conferir PS/2 à toa, serviços devagar com a tela apagada, economia do Wi-Fi), Configurações → Bateria (saúde, ciclos, consumo, modo de energia) e testador da bateria no Monitor** · **C26 sono profundo com a tela bloqueada (painel e Wi-Fi desligados, processador no teto mais eficiente, tudo acordando a cada 1 s, desligamento seguro com 3%, resumo do gasto ao acordar)** · **C27 (C27.1 e C27.2: boot no QEMU, inclusive com KVM, corrigido; C27.4: boot no Surface Go parado em 0%, relógio sem depender do PIT, motivo da parada na tela; C27.5: dois toques abrem, segurar abre o menu com quadradinhos de seleção em Arquivos e Vídeos, som mais alto com som envolvente e volume até 200% com aviso, faixa verde nos vídeos corrigida e leitura adiantada do arquivo; C27.6: processadores parados não se acordam mais uns aos outros, frequência garantida com a tela em uso, HEVC 8/10 bits e VP9 10 bits pela GPU, H.264 de 10 bits, filmes em MKV e som AC-3/E-AC-3; C27.7: borrão verde dos filmes do pendrive corrigido na origem (leitura USB ocupada, bloco pela metade, pedido repetido) e nada que dependa de uma amostra perdida aparece; fala dos filmes 5.1 mais alta) · **C28 navegador N3a: JavaScript em bytecode de registradores com inline caches, convivendo com o interpretador de árvore (4,3× na linha de base, até 7× em laços), bibliotecas reais com o mesmo resultado nos dois motores** · **C28.1 tela cheia no Vídeos (botão, `f`, e sozinha depois de 1 min de vídeo, com animação suave do retângulo e dos cantos) e parser do JavaScript ~1,9× mais rápido nos scripts grandes** · **C29 navegador N3b (1ª parte): geradores, `async` de verdade (a função para no `await` e volta quando a promessa decide), geradores `async` e `for await`, for…of preguiçoso que fecha o iterador, `Proxy` com as 13 armadilhas e `Reflect` completo** · **C30 GRID8: o jogo de sinuca do Godot reescrito em Rust como app `.fer` nativo (3D por software visto de cima, IA de 3 níveis, 24 skins, sons sintetizados, salvamento em `/cache`); apps `.fer` ganham tela cheia com tamanho exato, banco de sons no serviço de áudio e sandbox** · **C31 navegador N3b (2ª parte): `Symbol` completo, `BigInt`, `ArrayBuffer`/arrays tipados/`DataView` com memória compartilhada, `WeakRef`, módulos ES (`<script type=module>`, `import()`), `Intl` em pt-BR e inglês e buracos de array; d3 e jQuery passam a carregar** · **C32 estilo FerStyle em Configurações → Estilo: paleta preta e cinza neutra com cores vivas, fonte FerStyle Sans, cantos mais redondos, ícones em ladrilhos com gradiente e borda, chaves azul/vermelha, controles com brilho, botões redondos da janela e faixa de arco-íris; o Fer continua o padrão** duas rodovias no IPC: cada endereço com pista de ida (comandos e pedidos) e de volta (respostas e eventos), resposta com lugar reservado (nunca engarrafa atrás de eventos), ninguém espera para mandar, serviços e interface dormem na própria fila e acordam com a mensagem**. Os documentos
`docs/STATUS-C*.md` e `docs/ADR-*.md` registram cada etapa.
