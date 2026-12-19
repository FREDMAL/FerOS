# FerOS C14 — estrutura própria (kernel + sistema + aplicativos num workspace único).
#
#   make check        verifica o workspace no host (kernel, SDK, bibliotecas do sistema)
#   make test         testes de host: kernel (383) + bibliotecas Ring 3 + modelos
#   make kernel       imagem do kernel x86_64 (boot/x86_64: preflight C13 + kernel completo)
#   make userland     programas Ring 3 (alvo x86_64-fer-user) -> build/*.nximg e build/apps/*.fer
#   make iso          kernel + userland + GRUB -> build/feros-v0.25.0.iso
#   make run          QEMU (KVM se disponível)
#   make contracts    contratos estáticos herdados da C3 (caminhos da nova árvore)
#   make validate     insumos de build (manifests, alvo Ring 3, GRUB, scripts)
#   make demo         demonstração no host (Root Manager + IPC do kernel)
#
# Toolchain: o build bare-metal usa -Z build-std (rust-src). Com stable, os scripts
# ligam RUSTC_BOOTSTRAP=1; FER_TOOLCHAIN=nightly usa o nightly. Veja docs/BUILD.md.

.PHONY: test-grid8 test-surface test-uefi-loader test-compositor test-iommu-isolamento test-video-disco test-video-disco-vp8 test-persist test-persist-nvme test-selfheal test-disk-batch test-iommu test-toque test-install-nvme test-install-sd atualizacao proteger-chave test-freeze help check fmt test test-kernel test-userland kernel userland iso update serve-update test-install run build-x86_64 build-arm64 build-arm32 \
	contracts contracts-all validate demo test-qemu test-disks test-gui test-net test-tls test-gpucore test-wifi \
	h1-contracts h1-report-tests c3-preflight c3-preflight-build c3-setup-help c3-setup-build-help c3-build \
	c3-build-capture c3-build-inputs test-c3-contracts full-check clean reset-disk

CARGO ?= cargo
CARGO_FLAGS ?= --ignore-rust-version
KERNEL ?= fer-kernel

help:
	@sed -n '1,14p' Makefile

check:
	$(CARGO) check $(CARGO_FLAGS)

fmt:
	$(CARGO) fmt --all

# Testes de host. O userland roda em --release como no workspace C3 (codecs pesados).
test: test-kernel test-userland

test-kernel:
	$(CARGO) test $(CARGO_FLAGS) -p fer-kernel -p fer-abi -p fer-cap -p fer-ipc -p fer-pkg -p fer-ui -p fer-supervisor

test-userland:
	$(CARGO) test $(CARGO_FLAGS) --release --workspace \
		--exclude fer-kernel --exclude feros-x86_64-boot \
		--exclude fer-gui --exclude disk-svc --exclude net-svc --exclude media-svc --exclude fer-demo \
		--exclude display-svc --exclude web-app --exclude files-app --exclude photos-app --exclude vids-app \
		--exclude wifi-diag --exclude acpi-svc --exclude input-svc --exclude audio-svc --exclude usb-svc --exclude grid8

kernel:
	bash tools/build/build-kernel.sh

# Alias da C1/C10 (x86_64 continua sendo a imagem completa; AArch64/ARMv7 só o crate do kernel).
build-x86_64: kernel

build-arm64:
	$(CARGO) build -p $(KERNEL) --target aarch64-unknown-none

build-arm32:
	$(CARGO) build -p $(KERNEL) --target armv7a-none-eabihf

userland:
	bash tools/build/build-userland.sh

iso: userland
	bash tools/build/build-iso.sh

# C17: repositorio de atualizacao a partir da ultima ISO (build/update) e servidor HTTP na porta 8090
update:
	bash tools/build/build-update.sh

serve-update:
	bash tools/update/serve.sh

# C18: compila, assina e publica uma versao nova; o FerOS instalado acha sozinho, baixa em segundo plano e instala
# quando a pessoa mandar (docs/INSTALADOR.md)
atualizacao:
	bash tools/build/publish-update.sh

# C18: cifra a chave de assinatura com senha (a mesma chave: os aparelhos continuam aceitando)
proteger-chave:
	python3 tools/build/feros_update.py proteger

run:
	bash tools/build/run-qemu.sh

validate c3-build-inputs:
	python3 tools/build/validate-build-inputs.py

demo:
	$(CARGO) run $(CARGO_FLAGS) -p fer-host-demo --bin fer-host-demo

# Contratos estáticos Rust/Assembly herdados da C3 (não substituem build nem QEMU).
contracts test-c3-contracts:
	python3 tools/contracts/test-c3201-session-lifecycle.py
	python3 tools/contracts/test-c3138-architecture.py
	python3 tools/contracts/test-c3139-team-thread.py
	python3 tools/contracts/test-c3140-beos-smp-scheduler.py
	python3 tools/contracts/test-c3141-beos-kernel-synchronization.py
	python3 tools/contracts/test-c3142-beos-wait-queues.py
	python3 tools/contracts/test-c3143-beos-ipc-waitqueue.py
	python3 tools/contracts/test-c3144-beos-thread-join-driver-io.py
	python3 tools/contracts/test-c3145-beos-async-irq-completion.py
	python3 tools/contracts/test-c3146-ata-irq-pio.py
	python3 tools/contracts/test-c3147-ata-request-queue.py
	python3 tools/contracts/test-c3148-ata-irq-resumable-context.py
	python3 tools/contracts/test-c3149-vfs-async-io.py
	python3 tools/contracts/test-c3150-vfs-worker.py
	python3 tools/contracts/test-c3151-fer-shell-brand-lock-switcher.py
	python3 tools/contracts/test-c3151-compile-fix.py
	python3 tools/contracts/test-c3152-kernel-facade-visibility.py
	python3 tools/contracts/test-c3152-desktop-session.py
	python3 tools/contracts/test-c3152-1-unlock-direct-resume.py
	python3 tools/contracts/test-c3153-video-benchmark.py
	python3 tools/contracts/test-c3153-1-lock-drag-live-app.py
	python3 tools/contracts/test-c3154-window-swipe.py
	python3 tools/contracts/test-c3155-display-activity-inhibit.py
	python3 tools/contracts/test-c3156-app-media-isolation.py
	python3 tools/contracts/test-c3157-window-close-fer-runtime.py
	python3 tools/contracts/test-c3158-fer-vfs-loader.py
	python3 tools/contracts/test-c3158-1-kernel-userspace-lifetime.py
	python3 tools/contracts/test-c3159-app-manager.py
	python3 tools/contracts/test-c3160-app-manager-ui.py
	python3 tools/contracts/test-c3161-app-ipc-broker.py
	python3 tools/contracts/test-c3162-app-runtime-title.py
	python3 tools/contracts/test-c3163-app-surface.py
	python3 tools/contracts/test-c3164-app-window.py
	python3 tools/contracts/test-c3165-fer-demo.py
	python3 tools/contracts/test-c31654-tree-capability-probe.py
	python3 tools/contracts/test-c3166-multiple-app-windows.py
	python3 tools/contracts/test-c3167-display-settings.py
	python3 tools/contracts/test-c3168-home-layout.py
	python3 tools/contracts/test-c3170-intel-edid-safe-boot.py
	python3 tools/contracts/test-c3171-intel-display.py
	python3 tools/contracts/test-c3172-pci-display-enumeration.py
	python3 tools/contracts/test-c3173-intel-display-driver.py
	python3 tools/contracts/test-c3174-beos-kernel-kit.py
	python3 tools/contracts/test-c3175-mediakit-appserver.py
	python3 tools/contracts/test-c3176-appserver-owner-video.py
	python3 tools/contracts/test-c3177-video-failsafe.py
	python3 tools/contracts/test-c3178-hw-overlay.py
	python3 tools/contracts/test-c3179-av-sync.py
	python3 tools/contracts/test-c3180-gpu-window-usb-slices.py
	python3 tools/contracts/test-c3181-video-scrub.py
	python3 tools/contracts/test-c3182-rotacao.py
	python3 tools/contracts/test-c3183-trava-navegador.py
	python3 tools/contracts/test-c3184-navegador-processo.py
	python3 tools/contracts/test-c3185-arquivos-processo.py
	python3 tools/contracts/test-c3186-wifi-fora-da-interface.py
	python3 tools/contracts/test-c3187-imagens-videos-processo.py
	python3 tools/contracts/test-c3188-estabilidade-apps.py
	python3 tools/contracts/test-c3189-desempenho-apps.py
	python3 tools/contracts/test-c3190-pausa-apps.py
	python3 tools/contracts/test-c3191-kernel-apps-separados.py
	python3 tools/contracts/test-c3192-animacao-boot.py
	python3 tools/contracts/test-c3193-carrossel-navegador-css.py
	python3 tools/contracts/test-c3194-degrade-sem-listras.py
	python3 tools/contracts/test-c3195-css-fontes-fer.py
	python3 tools/contracts/test-c316x-shell-restore.py
	python3 tools/contracts/test-c31652-page-size.py
	python3 tools/contracts/test-c3-contracts.py
	python3 tools/contracts/test-c382-efi-audit.py
	python3 tools/contracts/test-c383-efi-export.py
	python3 tools/contracts/test-c384-efi-runtime-classification.py
	python3 tools/contracts/test-c397-wifi-driver.py
	python3 tools/contracts/test-c3102-net-speed.py
	python3 tools/contracts/test-c3106-javascript.py
	python3 tools/contracts/test-c3107-rede-paralela-fetch.py
	python3 tools/contracts/test-c3108-video-leve.py
	python3 tools/contracts/test-c3120-fast-boot.py
	python3 tools/contracts/test-c3121-video-plane.py
	python3 tools/contracts/test-c3122-memoria-home.py
	python3 tools/contracts/test-c3123-preempcao.py
	python3 tools/contracts/test-c3124-navegador.py
	python3 tools/contracts/test-c3125-drivers.py
	python3 tools/contracts/test-c3126-fermedia.py
	python3 tools/contracts/test-c3127-vp9-luz.py
	python3 tools/contracts/test-c3128-ram-toda.py
	python3 tools/contracts/test-c3129-smp.py
	python3 tools/contracts/test-c3130-relogio-irq.py
	python3 tools/contracts/test-c3131-prioridade.py
	python3 tools/contracts/test-c3132-botao-e-picos.py
	python3 tools/contracts/test-c3133-tetos-relogio.py
	python3 tools/contracts/test-c3134-threads.py
	python3 tools/contracts/test-c3135-travas-finas.py
	python3 tools/contracts/test-c31351-botao-acpi.py
	python3 tools/contracts/test-c3196-video-reliability.py
	python3 tools/contracts/test-c27-duas-rodovias.py
	python3 tools/contracts/test-c27-4-boot-surface.py
	python3 tools/contracts/test-c3197-async-gpu-watchdog.py
	python3 tools/contracts/test-c3198-vdbox-state-machine.py
	python3 tools/contracts/test-c3199-async-seek.py
	python3 tools/contracts/test-c3200-seek-startup-guard.py

# Todos os scripts de contrato, inclusive os históricos que a C3 não listava no make.
contracts-all:
	@for s in tools/contracts/test-*.py; do python3 "$$s" >/dev/null 2>&1 && echo "OK    $$s" || echo "FALHA $$s"; done

h1-contracts:
	python3 tools/contracts/test-h1-contracts.py
	python3 tools/bench/test-compare-h1.py

h1-report-tests:
	python3 tools/bench/test-compare-h1.py

c3-setup-help:
	bash tools/build/setup-host.sh --print-commands

c3-setup-build-help:
	bash tools/build/setup-host.sh --print-build-commands

c3-preflight:
	python3 tools/build/check-environment.py --profile full

c3-preflight-build:
	python3 tools/build/check-environment.py --profile build

# Pipeline real, sequencial e fail-fast: não instala dependências nem mascara falhas.
c3-build:
	$(MAKE) c3-preflight-build
	$(MAKE) validate
	$(MAKE) contracts
	$(MAKE) test
	$(MAKE) iso

c3-build-capture:
	python3 tools/build/run-build-capture.py

# Driver de exibição Intel HD 615: lógica + simulador no host.
test-gpucore:
	$(CARGO) test $(CARGO_FLAGS) --release -p gpucore
	python3 tools/contracts/test-c3173-intel-display-driver.py

# Driver Wi-Fi QCA6174: lógica + simulador de ponta a ponta no host.
test-wifi:
	$(CARGO) test $(CARGO_FLAGS) --release -p athcore -p netcore
	python3 tools/contracts/test-c397-wifi-driver.py

test-qemu:
	bash tools/qemu/test-qemu.sh

test-disks:
	bash tools/qemu/test-disk-policies.sh

test-gui:
	python3 tools/qemu/test-gui.py

# C30: GRID8 (sinuca) como app .fer nativo: abre do modulo, tela cheia, banco de sons, janela, SAIR
test-grid8:
	python3 tools/qemu/test-grid8.py

# C17: instala pela ISO num disco de 2 GiB, sobe esse disco por UEFI (OVMF), atualiza pela rede e testa a volta automatica
test-install:
	python3 tools/qemu/test-install.py

# C19: o mesmo roteiro com o disco alvo num SSD NVMe ou num cartao SD (SDHCI, o driver do eMMC do Surface Go)
test-install-nvme:
	python3 tools/qemu/test-install.py --alvo nvme

# C22.4: as configuracoes do sistema instalado sobrevivem ao reinicio (usa o disco do test-install)
test-persist:
	python3 tools/qemu/test-persist.py

test-persist-nvme:
	python3 tools/qemu/test-persist.py --alvo nvme

# C22.5: video no disco do sistema instalado comeca logo (usa o disco do test-install-nvme)
test-video-disco:
	python3 tools/qemu/test-video-disco.py

# C22.7: VP8 (FerMedia por software no QEMU): o motor le o arquivo direto do disco, sem a GUI servir blocos
test-video-disco-vp8:
	python3 tools/qemu/test-video-disco.py --codec vp8

test-install-sd:
	python3 tools/qemu/test-install.py --alvo sd

# C21: derruba o driver de disco, o acpi-svc e o net-svc de proposito; a interface tem de continuar e eles voltam
test-selfheal:
	python3 tools/qemu/test-selfheal.py

# C22: disco com e sem lote de setores (dois boots, mesmo build)
test-disk-batch:
	python3 tools/qemu/test-disk-batch.py

# C22: o kernel le a DMAR (IOMMU VT-d) numa q35 com intel-iommu (so leitura)
# C22.8: carregador UEFI do FerOS (depois do test-install) e compositor no boot
test-uefi-loader:
	python3 tools/qemu/test-uefi-loader.py

# C27.4: o que o Surface Go tem de diferente, imitado no QEMU (UEFI, 4 processadores, 4 GB, PIT mudo, relogio TSC)
test-surface:
	python3 tools/qemu/test-surface.py

test-compositor:
	python3 tools/qemu/test-compositor.py

# C22.8: IOMMU ligado (fer.iommu=1): NVMe e xHCI em dominios proprios
test-iommu-isolamento:
	python3 tools/qemu/test-iommu-isolamento.py

test-iommu:
	python3 tools/qemu/test-iommu.py

# C22.2: arrastar com o toque em processo proprio (painel sintetico; mede a continuidade do arrasto)
test-toque:
	python3 tools/qemu/test-toque.py

# C18: navegador + barra de endereco + minimizar/fechar com pagina pesada carregando; a interface responde ao pulso
test-freeze:
	python3 tools/qemu/test-freeze.py

test-net:
	python3 tools/qemu/test-net.py

test-tls:
	python3 tools/qemu/test-tls.py

full-check: c3-preflight validate test contracts iso test-qemu test-disks test-gui test-install test-net test-tls

reset-disk:
	rm -f build/fer-disk.img build/test-disk.img

clean:
	$(CARGO) clean
	rm -rf build/
