# FerOS — Sistema Operacional em Rust

**FerOS** é um sistema operacional desenvolvido em Rust, com kernel SMP x86_64, processos em Ring 3, drivers e serviços isolados, interface gráfica, rede, suporte a mídia e aplicativos executados em processos próprios.

## Arquitetura própria — C14

A C14 conclui a migração da árvore legada C3.201, que seguia o kernel NT e o modelo BeOS, para a estrutura própria iniciada na C1.

O projeto possui arquitetura modular, com kernel, drivers, serviços, bibliotecas compartilhadas, ferramentas e aplicativos independentes.

Consulte a documentação técnica:

- `docs/ARCHITECTURE.md` — arquitetura do sistema.
- `docs/MIGRATION.md` — histórico da migração.
- `docs/STATUS-C14.md` até `docs/STATUS-C22.md` — evolução por etapas.
- `docs/ISOLAMENTO.md` — isolamento de processos.
- `docs/INSTALADOR.md` — instalação e atualização A/B.

## Estrutura do projeto

```text
boot/        imagem de boot x86_64 (Multiboot2 + preflight C13 + GRUB)
kernel/      kernel: arch, boot, platform, mem, sched, proc, ipc, kobj,
             sync, irq, syscall, fs, io, ring0, runtime, diag e init
sdk/         contratos e bibliotecas compartilhadas
system/      supervisor, runtimes, drivers Ring 3 e serviços
apps/        shell, browser, files, photos, media-player e demo
third_party/ decodificadores VP8/VP9/AV1 adaptados para no_std
tools/       build, fer-pack, qemu, contracts, bench, fuzz e testes
assets/      recursos visuais compartilhados
docs/        arquitetura, ADRs, status por etapa e histórico C3
```

## Uso rápido

```sh
make check              # verificação de host
make test               # testes de host (kernel + bibliotecas)
make iso                # build da ISO
make run                # execução no QEMU
make contracts          # contratos estáticos herdados da C3
make test-install       # instalação e atualização A/B
make update             # repositório de atualização
make atualizacao        # compila, assina e publica uma versão
make proteger-chave     # protege a chave de assinatura
make test-freeze        # teste de estabilidade da interface
make test-install-nvme  # instalação em SSD NVMe
make test-install-sd    # instalação em cartão SD
make test-selfheal      # teste de recuperação de serviços
make test-disk-batch    # teste de leitura em lotes
make test-iommu         # teste de IOMMU VT-d
make test-toque         # teste de interação por toque
```

Detalhes da toolchain e dos targets em `docs/BUILD.md`.

## Histórico de desenvolvimento

- **C1:** fundação.
- **C2:** contratos.
- **C3:** núcleo.
- **C4/C5:** memória.
- **C6:** processos.
- **C7:** escalonador.
- **C8:** contexto.
- **C9:** interrupções e timer.
- **C10:** boot x86_64.
- **C11:** IDT e memória.
- **C12:** PMM.
- **C13:** buddy, SMP, ACPI, APIC e framebuffer.
- **C14:** estrutura própria com o sistema da C3.201.
- **C15:** correções de falhas herdadas e runtime dividido.
- **C16:** modelos e Configurações reorganizados.
- **C17:** instalador e atualização A/B.
- **C18:** estabilidade da multitarefa e atualização em segundo plano.
- **C19:** suporte ao disco interno do Surface Go.
- **C20:** arquivos grandes, seleção múltipla e Calculadora.
- **C21:** auto-recuperação de serviços.
- **C22:** USB, som, toque, sensores, disco em lotes e IOMMU.

Os documentos `docs/STATUS-C*.md` e `docs/ADR-C*.md` registram cada etapa.

## FerOS C22.7 — Public Release

Gere uma ISO pública sem servidores locais/QEMU embutidos e com atualização automática desativada:

```bash
make public-release
```

Saída:

`build/FerOS-C22.7-Public-Release.iso`

A atualização manual permanece desativada por padrão. Se for habilitada futuramente, a edição pública aceita somente um servidor HTTPS configurado explicitamente em `/data/atualizacao.cfg`.

**A chave privada de assinatura nunca deve ser adicionada ao repositório.**

## Compatibilidade com Microsoft Surface Go

O FerOS foi testado em um Microsoft Surface Go, com desenvolvimento e integração de drivers específicos para o dispositivo.

Recursos funcionais testados:

- Tela sensível ao toque (touchscreen).
- Sensor de rotação da tela.
- Botões físicos do dispositivo.
- Controle de brilho da tela.
- Gráficos Intel.
- Rede sem fio (Wi-Fi).

A disponibilidade e o funcionamento dos recursos podem variar conforme o modelo e a revisão do hardware do Surface Go.

---

# Capturas de tela

Conheça a interface gráfica e alguns dos aplicativos disponíveis no FerOS.

## Sistema e interface

![Configurações](FerOS-Public-Release/screenshots/config.png)

![Monitor do sistema](FerOS-Public-Release/screenshots/monitor.png)

![Widgets](FerOS-Public-Release/screenshots/widgets.png)

## Aplicativos

![Aplicativos](FerOS-Public-Release/screenshots/apps.png)

![Calculadora](FerOS-Public-Release/screenshots/calculadora.png)

![Relógio](FerOS-Public-Release/screenshots/relogio.png)

![Música](FerOS-Public-Release/screenshots/music.png)

![Imagens](FerOS-Public-Release/screenshots/imagens.png)

## Instalador

![Instalador do FerOS](FerOS-Public-Release/screenshots/instalador.png)

 
