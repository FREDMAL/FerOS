# FerOS — estrutura própria (C14)

Sistema operacional em Rust: kernel SMP x86_64 com processos em Ring 3,
drivers e serviços isolados, interface gráfica, rede (HTTP/TLS), mídia
(MP3/Opus/FLAC/Vorbis, H.264/VP8/VP9/AV1) e aplicativos em processos próprios.

A C14 conclui a migração da árvore legada C3.201 (que seguia o kernel NT e o
modelo BeOS) para a estrutura própria iniciada na C1. Veja
`docs/ARCHITECTURE.md`, `docs/MIGRATION.md`, `docs/STATUS-C14.md`, `docs/STATUS-C15.md`, `docs/STATUS-C16.md`, `docs/STATUS-C17.md`, `docs/STATUS-C18.md`, `docs/STATUS-C19.md`, `docs/STATUS-C20.md`, `docs/STATUS-C21.md`, `docs/STATUS-C22.md` (e `docs/ISOLAMENTO.md`) e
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
make test-toque        # C22.2: arrastar com o toque em processo próprio (painel sintético; continuidade do arrasto)
```
Detalhes de toolchain e targets em `docs/BUILD.md`.

## Histórico de etapas
C1 fundação · C2 contratos · C3 núcleo · C4/C5 memória · C6 processos ·
C7 escalonador · C8 contexto · C9 interrupções/timer · C10 boot x86_64 ·
C11 IDT/memória · C12 PMM · C13 buddy/SMP/ACPI/APIC/framebuffer ·
C14 estrutura própria com todo o sistema da C3.201 · C15 falhas herdadas corrigidas (disco ATA, shell, CSS, relógio de áudio), ABI de syscalls única e runtime dividido · C16 modelos C3–C7 ligados ao mecanismo em execução e Configurações reorganizadas · C17 Instalador + atualização A/B assinada pela rede, IRQ do disco corrigida, test-gui reescrito · C18 travamentos da multitarefa medidos e corrigidos e `make atualizacao` com download em segundo plano · C19 driver do disco interno do Surface Go (NVMe e eMMC) · C20 arquivos grandes, seleção múltipla e Calculadora · **C21 auto-recuperação: driver de disco, bateria/botões (acpi-svc, fora da interface), rede e mídia são recriados sozinhos quando caem** · **C22 USB, som, toque e sensores em processos próprios (supervisionados), disco em lotes de 8 KiB, mapa do IOMMU**. Os documentos
`docs/STATUS-C*.md` e `docs/ADR-*.md` registram cada etapa.


## FerOS C22.7 Public Release

Gere uma ISO pública sem servidores locais/QEMU embutidos e com atualização automática desativada:

```bash
make public-release
```

Saída: `build/FerOS-C22.7-Public-Release.iso`. A atualização manual permanece desativada por padrão; se for habilitada futuramente, a edição pública aceita somente um servidor HTTPS configurado explicitamente em `/data/atualizacao.cfg`. A chave privada de assinatura nunca deve ser adicionada ao repositório.
