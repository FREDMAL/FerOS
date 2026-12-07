.PHONY: demo test test-gpucore test-wifi h1-contracts h1-report-tests c3-build-capture c3-setup-help c3-setup-build-help c3-preflight c3-preflight-build c3-build c3-build-inputs test-c3-contracts test-userland userland iso run test-qemu test-disks test-gui test-net test-tls check clean reset-disk
HOST_TARGET := x86_64-unknown-linux-gnu

demo:
	cargo run --target $(HOST_TARGET) --no-default-features --features host-demo -p fer-kernel

test:
	cargo test --target $(HOST_TARGET) --workspace

# Contratos estaticos da instrumentacao H1 (nao substitui build/boot/bench no Surface Go).
h1-contracts:
	python3 ./scripts/test-h1-contracts.py
	python3 ./scripts/test-compare-h1.py

# Testes isolados do relatório comparativo H1.
h1-report-tests:
	python3 ./scripts/test-compare-h1.py

# Mostra os comandos para preparar dependencias; nao instala nada.
c3-setup-help:
	bash ./scripts/setup-c3-host.sh --print-commands

# Mostra apenas os pacotes necessarios para compilar e gerar ISO (sem instalar).
c3-setup-build-help:
	bash ./scripts/setup-c3-host.sh --print-build-commands

# Diagnostico do ambiente antes de iniciar compilacao/ISO/QEMU.
c3-preflight:
	python3 ./scripts/check-c3-environment.py --profile full

# Preflight apenas para compilar kernel/userland e gerar ISO (sem exigir QEMU).
c3-preflight-build:
	python3 ./scripts/check-c3-environment.py --profile build

# Pipeline real, sequencial e fail-fast: nao instala dependencias nem mascara falhas.
c3-build:
	$(MAKE) c3-preflight-build
	$(MAKE) c3-build-inputs
	$(MAKE) test-c3-contracts
	$(MAKE) test
	$(MAKE) test-userland
	$(MAKE) iso

# Executa o pipeline real e captura log/JSON sem instalar dependencias.
c3-build-capture:
	python3 ./scripts/run-c3-build-capture.py

# Valida manifests, target Ring 3, scripts e modulos da ISO antes da compilacao.
c3-build-inputs:
	python3 ./scripts/validate-c3-build-inputs.py

# Contratos estaticos Rust/Assembly da migracao C3 (nao substitui build nem QEMU).
test-c3-contracts:
	python3 ./scripts/test-c3201-session-lifecycle.py
	python3 ./scripts/test-c3138-architecture.py
	python3 ./scripts/test-c3139-team-thread.py
	python3 ./scripts/test-c3140-beos-smp-scheduler.py
	python3 ./scripts/test-c3141-beos-kernel-synchronization.py
	python3 ./scripts/test-c3142-beos-wait-queues.py
	python3 ./scripts/test-c3143-beos-ipc-waitqueue.py
	python3 ./scripts/test-c3144-beos-thread-join-driver-io.py
	python3 ./scripts/test-c3145-beos-async-irq-completion.py
	python3 ./scripts/test-c3146-ata-irq-pio.py
	python3 ./scripts/test-c3147-ata-request-queue.py
	python3 ./scripts/test-c3148-ata-irq-resumable-context.py
	python3 ./scripts/test-c3149-vfs-async-io.py
	python3 ./scripts/test-c3150-vfs-worker.py
	python3 ./scripts/test-c3151-fer-shell-brand-lock-switcher.py
	python3 ./scripts/test-c3151-compile-fix.py
	python3 ./scripts/test-c3152-kernel-facade-visibility.py
	python3 ./scripts/test-c3152-desktop-session.py
	python3 ./scripts/test-c3152-1-unlock-direct-resume.py
	python3 ./scripts/test-c3153-video-benchmark.py
	python3 ./scripts/test-c3153-1-lock-drag-live-app.py
	python3 ./scripts/test-c3154-window-swipe.py
	python3 ./scripts/test-c3155-display-activity-inhibit.py
	python3 ./scripts/test-c3156-app-media-isolation.py
	python3 ./scripts/test-c3157-window-close-fer-runtime.py
	python3 ./scripts/test-c3158-fer-vfs-loader.py
	python3 ./scripts/test-c3158-1-kernel-userspace-lifetime.py
	python3 ./scripts/test-c3159-app-manager.py
	python3 ./scripts/test-c3160-app-manager-ui.py
	python3 ./scripts/test-c3161-app-ipc-broker.py
	python3 ./scripts/test-c3162-app-runtime-title.py
	python3 ./scripts/test-c3163-app-surface.py
	python3 ./scripts/test-c3164-app-window.py
	python3 ./scripts/test-c3165-fer-demo.py
	python3 ./scripts/test-c31654-tree-capability-probe.py
	python3 ./scripts/test-c3166-multiple-app-windows.py
	python3 ./scripts/test-c3167-display-settings.py
	python3 ./scripts/test-c3168-home-layout.py
	python3 ./scripts/test-c3170-intel-edid-safe-boot.py
	python3 ./scripts/test-c3171-intel-display.py
	python3 ./scripts/test-c3172-pci-display-enumeration.py
	python3 ./scripts/test-c3173-intel-display-driver.py
	python3 ./scripts/test-c3174-beos-kernel-kit.py
	python3 ./scripts/test-c3175-mediakit-appserver.py
	python3 ./scripts/test-c3176-appserver-owner-video.py
	python3 ./scripts/test-c3177-video-failsafe.py
	python3 ./scripts/test-c3178-hw-overlay.py
	python3 ./scripts/test-c3179-av-sync.py
	python3 ./scripts/test-c3180-gpu-window-usb-slices.py
	python3 ./scripts/test-c3181-video-scrub.py
	python3 ./scripts/test-c3182-rotacao.py
	python3 ./scripts/test-c3183-trava-navegador.py
	python3 ./scripts/test-c3184-navegador-processo.py
	python3 ./scripts/test-c3185-arquivos-processo.py
	python3 ./scripts/test-c3186-wifi-fora-da-interface.py
	python3 ./scripts/test-c3187-imagens-videos-processo.py
	python3 ./scripts/test-c3188-estabilidade-apps.py
	python3 ./scripts/test-c3189-desempenho-apps.py
	python3 ./scripts/test-c3190-pausa-apps.py
	python3 ./scripts/test-c3191-kernel-apps-separados.py
	python3 ./scripts/test-c3192-animacao-boot.py
	python3 ./scripts/test-c3193-carrossel-navegador-css.py
	python3 ./scripts/test-c3194-degrade-sem-listras.py
	python3 ./scripts/test-c3195-css-fontes-fer.py
	python3 ./scripts/test-c316x-shell-restore.py
	python3 ./scripts/test-c31652-page-size.py
	python3 ./scripts/test-c3-contracts.py
	python3 ./scripts/test-c382-efi-audit.py
	python3 ./scripts/test-c383-efi-export.py
	python3 ./scripts/test-c384-efi-runtime-classification.py
	python3 ./scripts/test-c397-wifi-driver.py
	python3 ./scripts/test-c3102-net-speed.py
	python3 ./scripts/test-c3106-javascript.py
	python3 ./scripts/test-c3107-rede-paralela-fetch.py
	python3 ./scripts/test-c3108-video-leve.py
	python3 ./scripts/test-c3120-fast-boot.py
	python3 ./scripts/test-c3121-video-plane.py
	python3 ./scripts/test-c3122-memoria-home.py
	python3 ./scripts/test-c3123-preempcao.py
	python3 ./scripts/test-c3124-navegador.py
	python3 ./scripts/test-c3125-drivers.py
	python3 ./scripts/test-c3126-fermedia.py
	python3 ./scripts/test-c3127-vp9-luz.py
	python3 ./scripts/test-c3128-ram-toda.py
	python3 ./scripts/test-c3129-smp.py
	python3 ./scripts/test-c3130-relogio-irq.py
	python3 ./scripts/test-c3131-prioridade.py
	python3 ./scripts/test-c3132-botao-e-picos.py
	python3 ./scripts/test-c3133-tetos-relogio.py
	python3 ./scripts/test-c3134-threads.py
	python3 ./scripts/test-c3135-travas-finas.py
	python3 ./scripts/test-c31351-botao-acpi.py

	python3 ./scripts/test-c3196-video-reliability.py
	python3 ./scripts/test-c3197-async-gpu-watchdog.py
	python3 ./scripts/test-c3198-vdbox-state-machine.py
	python3 ./scripts/test-c3199-async-seek.py
	python3 ./scripts/test-c3200-seek-startup-guard.py
# Driver de exibicao Intel HD 615 (C3.173): AUX/eDP, EDID, enlace, modeset e troca de resolucao contra o simulador. Nao substitui o Surface Go.
test-gpucore:
	cd userland && cargo test --release --ignore-rust-version --target $(HOST_TARGET) -p gpucore
	python3 ./scripts/test-c3173-intel-display-driver.py

# Driver Wi-Fi QCA6174 (C3.97): logica + simulador de ponta a ponta no host, protocolo IPC e contratos. Nao substitui o Surface Go.
test-wifi:
	cd userland && cargo test --release --target $(HOST_TARGET) -p athcore -p netcore
	python3 ./scripts/test-c397-wifi-driver.py

# Shell grafico (Ring 3): compila o userland e gera build/gui.nximg (modulo do GRUB).
userland:
	bash ./scripts/build-userland.sh

# Testes de host do userland (workspace separado: usa SSE e alvo proprio no bare-metal).
test-userland:
	cd userland && cargo test --release --ignore-rust-version --target $(HOST_TARGET) --workspace --exclude fer-gui --exclude disk-svc --exclude net-svc --exclude media-svc --exclude fer-demo --exclude app-server

iso: userland
	bash ./scripts/build-iso.sh

run:
	bash ./scripts/run-qemu.sh

# Boot automatizado (headless) com verificacao de persistencia entre boots.
test-qemu:
	bash ./scripts/test-qemu.sh

# Politicas de seguranca do disco (v1, CRC invalido, sem disco): o kernel nao pode alterar nada.
test-disks:
	bash ./scripts/test-disk-policies.sh

# Interface grafica de ponta a ponta no QEMU: teclado/mouse injetados, capturas de tela conferidas.
test-gui:
	python3 ./scripts/test-gui.py

# Rede ponta a ponta: navegador -> net-svc -> e1000 -> servidor HTTP real (usa -nic user do QEMU).
test-net:
	python3 ./scripts/test-net.py

# HTTPS ponta a ponta (CA de teste + imagem de teste do net-svc; precisa do modulo `cryptography` do Python).
test-tls:
	python3 ./scripts/test-tls.py

# Tudo: testes de host (kernel + userland) + ISO + boots no QEMU + politicas de disco + GUI.
check: c3-preflight c3-build-inputs test test-c3-contracts test-userland iso test-qemu test-disks test-gui test-net test-tls

reset-disk:
	rm -f build/fer-disk.img build/test-disk.img

clean:
	cargo clean
	cd userland && cargo clean
	rm -rf build
