# Migração da árvore legada (C3.201, NT/BeOS) para a estrutura própria (C14)

A C1 definiu a nova árvore e a regra de migração incremental; as etapas C2..C13.15
construíram o kernel novo (boot x86_64, IDT, PMM, buddy, SMP, ACPI, framebuffer).
A **C14 migra tudo o que existia na árvore legada** — kernel completo, userland,
drivers, serviços, aplicativos, ferramentas, testes e documentação — para essa
estrutura. Nada foi descartado: o que não tem lugar ativo foi para `docs/legacy/`.

## Princípios aplicados

1. **Mesma ABI, mesmo comportamento.** Números de syscall, `UserCtx`,
   `SyscallFrame`, NXIMG1, protocolo IPC e formato dos pacotes `.fer` não mudaram.
2. **Organização por responsabilidade.** Os diretórios `Ke/ Mm/ Ps/ Ob/ Ex/ HAL/
   Io/ Fs/ nt/` e a fachada `architecture/` deram lugar aos módulos próprios
   (`platform`, `mem`, `sched`, `proc`, `ipc`, `kobj`, `syscall`, `fs`, `io`,
   `ring0`, `runtime`, `diag`, `init`). Veja `docs/ARCHITECTURE.md`.
3. **Nomes próprios no lugar dos nomes BeOS.** Renomeações de crates e tipos:

| Legado | Novo | Observação |
|---|---|---|
| `nxrt` | `fer-rt` (`fer_rt`) | runtime Ring 3; substitui o stub C1 de `system/runtime/fer-rt` |
| `appserver` | `fer-window` (`fer_window`) | biblioteca do servidor de janelas |
| `mediakit` | `fer-mediagraph` (`fer_mediagraph`) | grafo de mídia |
| `app-server` | `display-svc` | processo do servidor de janelas (`build/apps/display-svc.fer`) |
| `Ke/kkit` ("Kernel Kit") | `kernel/src/kobj` | semáforos, portas, áreas, fontes de tempo |
| `architecture/team` (Team) | `kernel/src/proc/group` (Group) | `TeamId`→`GroupId`, `TeamIdentity`→`GroupIdentity`, `belongs_to_team`→`belongs_to_group`, `is_team_member`→`is_group_member` |
| `Ke/kernel.rs` | `kernel/src/runtime` | estado global e laço de execução |
| `main.rs` (`rust_main`) | `kernel/src/init` (`kernel_main`) + `boot/x86_64/src/main.rs` | o boot chama o preflight C13 e depois `kernel_main` |
| `HAL/boot.S` + `boot/linker.ld` | `boot/x86_64/src/boot.S` + `boot/x86_64/linker.ld` | boot unificado C13 + C3 |
| workspace `userland/` separado | workspace único na raiz | perfil `[profile.userland]` e alvo `system/runtime/fer-rt/x86_64-fer-user.json` |

   Strings de execução (nomes de áreas como `fer:app_server:janela`, a chave
   `mediakit=0` de `/downloads/fermedia.txt`, nomes de módulos GRUB) foram
   mantidas para não mudar o comportamento.

4. **Caminhos reescritos de forma mecânica e verificável.** Os mapas completos
   arquivo a arquivo estão em `docs/MIGRATION-MAP-KERNEL.tsv`,
   `docs/MIGRATION-MAP-USERLAND.tsv` e `docs/MIGRATION-MAP-OTHER.tsv`. Os
   caminhos `crate::…` do kernel, as dependências por caminho dos `Cargo.toml`,
   os caminhos dos scripts e as referências em comentários foram reescritos a
   partir desses mapas.

## Kernel

| Legado (C3.201) | Nova árvore (C14) |
|---|---|
| `kernel/src/Ke/serial.rs` | `kernel/src/platform/serial.rs` |
| `kernel/src/HAL/bootfx.rs` | `kernel/src/platform/bootfx.rs` |
| `kernel/src/HAL/pci.rs` | `kernel/src/platform/pci.rs` |
| `kernel/src/HAL/intel_display.rs` | `kernel/src/platform/intel_display.rs` |
| `kernel/src/HAL/acpi.rs` | `kernel/src/platform/acpi.rs` |
| `kernel/src/HAL/power.rs` | `kernel/src/platform/power.rs` |
| `kernel/src/Ke/rtc.rs` | `kernel/src/platform/rtc.rs` |
| `kernel/src/Io/devices.rs` | `kernel/src/platform/devices.rs` |
| `kernel/src/HAL/mbinfo.rs` | `kernel/src/boot/mbinfo.rs` |
| `kernel/src/HAL/bootmap.rs` | `kernel/src/boot/bootmap.rs` |
| `kernel/src/HAL/arch.rs` | `kernel/src/arch/x86_64/cpu.rs` |
| `kernel/src/HAL/msi.rs` | `kernel/src/arch/x86_64/msi.rs` |
| `kernel/src/Ke/smp_hw.rs` | `kernel/src/arch/x86_64/smp_hw.rs` |
| `kernel/src/Mm/frames.rs` | `kernel/src/mem/frames.rs` |
| `kernel/src/Mm/paging.rs` | `kernel/src/mem/paging.rs` |
| `kernel/src/Mm/uaccess.rs` | `kernel/src/mem/uaccess.rs` |
| `kernel/src/Mm/mm.rs` | `kernel/src/mem/kernel_space.rs` |
| `kernel/src/Ke/sched.rs` | `kernel/src/sched/engine.rs` |
| `kernel/src/Ke/smp.rs` | `kernel/src/sched/smp.rs` |
| `kernel/src/Ke/ipc.rs` | `kernel/src/ipc/messages.rs` |
| `kernel/src/Ke/shm.rs` | `kernel/src/ipc/shm.rs` |
| `kernel/src/Ps/process.rs` | `kernel/src/proc/task.rs` |
| `kernel/src/Ps/image.rs` | `kernel/src/proc/image.rs` |
| `kernel/src/Ps/tree.rs` | `kernel/src/proc/tree.rs` |
| `kernel/src/nt/syscall.rs` | `kernel/src/syscall/mod.rs` |
| `kernel/src/Fs/nextfs.rs` | `kernel/src/fs/nextfs.rs` |
| `kernel/src/Io/storage.rs` | `kernel/src/io/storage.rs` |
| `kernel/src/Io/irq_completion.rs` | `kernel/src/io/irq_completion.rs` |
| `kernel/src/Io/ata_pio.rs` | `kernel/src/io/ata_pio.rs` |
| `kernel/src/Io/ata_requests.rs` | `kernel/src/io/ata_requests.rs` |
| `kernel/src/Io/input.rs` | `kernel/src/io/input.rs` |
| `kernel/src/Io/drivers_ring3/mod.rs` | `kernel/src/io/user_drivers.rs` |
| `kernel/src/Ke/kernel.rs` | `kernel/src/runtime/mod.rs` |
| `kernel/src/Ex/benchmark.rs` | `kernel/src/diag/benchmark.rs` |
| `kernel/src/Ex/selftest.rs` | `kernel/src/diag/selftest.rs` |
| `kernel/src/Fs/vfs/async_io.rs` | `kernel/src/fs/vfs/async_io.rs` |
| `kernel/src/Fs/vfs/fdtable.rs` | `kernel/src/fs/vfs/fdtable.rs` |
| `kernel/src/Fs/vfs/mod.rs` | `kernel/src/fs/vfs/mod.rs` |
| `kernel/src/Fs/vfs/path.rs` | `kernel/src/fs/vfs/path.rs` |
| `kernel/src/Fs/vfs/ramfs.rs` | `kernel/src/fs/vfs/ramfs.rs` |
| `kernel/src/Fs/vfs/table.rs` | `kernel/src/fs/vfs/table.rs` |
| `kernel/src/Ke/kkit/area.rs` | `kernel/src/kobj/area.rs` |
| `kernel/src/Ke/kkit/mod.rs` | `kernel/src/kobj/mod.rs` |
| `kernel/src/Ke/kkit/port.rs` | `kernel/src/kobj/port.rs` |
| `kernel/src/Ke/kkit/sem.rs` | `kernel/src/kobj/sem.rs` |
| `kernel/src/Ke/kkit/timesrc.rs` | `kernel/src/kobj/timesrc.rs` |
| `kernel/src/Ke/ring0/drivers_ring0/gpu_core.rs` | `kernel/src/ring0/drivers/gpu_core.rs` |
| `kernel/src/Ke/ring0/drivers_ring0/mod.rs` | `kernel/src/ring0/drivers/mod.rs` |
| `kernel/src/Ke/ring0/drivers_ring0/storage_core.rs` | `kernel/src/ring0/drivers/storage_core.rs` |
| `kernel/src/Ke/ring0/mm.rs` | `kernel/src/ring0/mm.rs` |
| `kernel/src/Ke/ring0/mod.rs` | `kernel/src/ring0/mod.rs` |
| `kernel/src/Ke/ring0/sched.rs` | `kernel/src/ring0/sched.rs` |
| `kernel/src/Ke/ring0/syscall.rs` | `kernel/src/ring0/syscall.rs` |
| `kernel/src/architecture/team/lifecycle.rs` | `kernel/src/proc/group/lifecycle.rs` |
| `kernel/src/architecture/team/mod.rs` | `kernel/src/proc/group/mod.rs` |
| `kernel/src/architecture/team/model.rs` | `kernel/src/proc/group/model.rs` |
| `kernel/src/architecture/synchronization/mod.rs` | `kernel/src/sync/primitives.rs` |
| `kernel/src/HAL/trap.S` | `kernel/src/arch/x86_64/trap.S` |
| `kernel/src/HAL/ap_boot.S` | `kernel/src/arch/x86_64/ap_boot.S` |
| `kernel/src/nt/user.S` | `kernel/src/syscall/user.S` |

Arquivos legados sem código ativo: `kernel/src/ARCHITECTURE.md`, os `README.md`
de cada diretório NT, `subsystems.rs` e os `mod.rs` da fachada `architecture/`
foram preservados em `docs/legacy/kernel/`.

## Userland, drivers, serviços e aplicativos

- C22.9 (vídeo): o quadro troca só logo depois do vblank (contador 0x70040; sem ele, grade de 60 Hz), escolhido no
  começo da volta pelo relógio do áudio extrapolado (`H_CLOCK_AT`/`H_CLOCK_SEQ` no cabeçalho do audio-svc) e filtrado,
  com a fase centrada (`fer_core::vpace`); `video_vsync=0` / `fer.video_vsync=0` volta ao modo antigo. Monitor: linhas
  "Vídeo" e "Processos" (`SYS_PROC_CPU`, 91); `/downloads/video-ritmo.txt`.
  Rodada 3: a virada do segundo do vídeo no plano não redesenha mais a tela inteira (só a barra, via
  `VideoState::pos_rect`, ou nada com os controles escondidos); parcial permitido fora do plano
  (`video_plane_finish(partial)`); `RowPresenter::set_damage`; `Shell::needs_full_redraw`; desenho adiado se não
  cabe antes da borda (`VPace::ui_would_cross`); pendrive em pedaços de 32 KiB até um prazo
  (`VideoPlay::set_io_deadline`).
  Rodada 4: `VPace::ui_gate` / `UiGate` / `MAX_UI_DEFERS` (o desenho nunca fica sem acontecer);
  `SYS_PCI_HDA_SNOOP` (92, `SYS_MAX` 92; `sys::pci_hda_snoop`): TCSEL 2:0 e "no snoop" do HD Audio Intel;
  `hdacore::driver::AHEAD` 120 ms e `Driver::take_low_ahead`; cabeçalho do som `H_STARVE`/`H_LATE_MAX`/`H_LOW_AHEAD`;
  `PerfData::audio_line` (linha "Som" do Monitor).
  Rodada 5 (kernel): despertares com afinidade (`Sched::runnable_cpus`/`next_wake_cpus`/`endpoint_cpus`,
  `smp_hw::wake_for_mask`/`kick_mask`/`idle_mask`, `NEXT_WAKE_CPUS`, `EP_CPUS`); net-svc dorme 1 ms com a rede
  quieta (`Stack::idle_polls`).
  Rodada 6: `Mix::cut_now` (parar/pausar cortam na hora); `Som::post` devolve `bool` e OP_STOP/OP_CTL/OP_EOF são
  repetidos até entrar; `runtime::cidle` + `sched::cstate::pick_hint` (MWAIT C6, `fer.cstate=`), `SYS_CPU_IDLE` (93,
  `SYS_MAX` 93; `sys::cpu_idle`), `PerfData::idle_line`; input-svc reabre o painel mudo depois do boot; home não
  engole toque de janela já encolhida (`HOME_TAP_SHRINK`); `BG_BUDGET` 16 KiB; net-svc parado dorme 20 ms.

- C22.9 (desempenho): app em tela cheia não desenha a home por baixo; redesenho parcial (`request_redraw_rect`,
  `Canvas::set_limit`) para a bateria e o Wi-Fi da barra de status; degradê com 4 cores por linha; o Instalador só pede
  quadro quando visível e mudou; o laço mede a "Atualização" por parte e quem pede quadros e espera até o prazo da
  volta; o Monitor mostra o processador (`SYS_CPU_STATS`, 90) e grava `/downloads/desempenho-agora.txt`. Kernel:
  `runtime/cpufreq.rs` (HWP ou EIST; `fer.cpufreq=0`/`max`) e tempo ocioso por processador. Ver `docs/STATUS-C22.9.md`.

- C22.8 (atualização): o repositório publica os blocos de `BOOTX64.EFI` e `grubx64.efi` e falha se faltar algum;
  o instalador tenta de novo cada bloco (2/5/15/30/60 s), aproveita pedaços já baixados de uma tentativa interrompida,
  trata resposta cortada como erro (o net-svc agora acusa conexão fechada antes do `Content-Length`), confere tamanho e SHA de cada bloco e grava o registro em `/downloads/atualizacao.txt`; `make atualizacao` usa
  `tools/update/serve.py`.

| Legado (C3.201) | Nova árvore (C14) |
|---|---|
| `userland/nxrt` | `system/runtime/fer-rt` |
| `userland/corocore` | `system/runtime/corocore` |
| `userland/netcore` | `system/runtime/netcore` |
| `userland/jscore` | `system/runtime/web-engine/jscore` |
| `userland/jpegcore` | `system/runtime/media/jpegcore` |
| `userland/mp3core` | `system/runtime/media/mp3core` |
| `userland/fermedia` | `system/runtime/media/fermedia` |
| `userland/fer-core` | `sdk/fer-core` |
| `userland/appserver` | `sdk/fer-window` |
| `userland/mediakit` | `sdk/fer-mediagraph` |
| `userland/drivercore` | `system/drivers/drivercore` |
| `userland/disk-svc` | `system/drivers/storage/disk-svc` |
| `userland/xhcicore` | `system/drivers/bus/xhcicore` |
| `userland/acpicore` | `system/drivers/bus/acpicore` |
| `userland/amlcore` | `system/drivers/bus/amlcore` |
| `userland/gpucore` | `system/drivers/display/gpucore` |
| `userland/hdacore` | `system/drivers/audio/hdacore` |
| `userland/touchcore` | `system/drivers/input/touchcore` |
| `userland/sensorcore` | `system/drivers/input/sensorcore` |
| `userland/wificore` | `system/drivers/network/wificore` |
| `userland/athcore` | `system/drivers/network/athcore` |
| `userland/wifi-diag` | `system/drivers/network/wifi-diag` |
| `userland/fatcore` | `system/services/storage-svc/fatcore` |
| `userland/net-svc` | `system/services/net-svc` |
| `userland/media-svc` | `system/services/media-svc` |
| `userland/app-server` | `system/services/display-svc` |
| `userland/fer-gui` | `apps/shell` |
| `userland/web-app` | `apps/browser` |
| `userland/files-app` | `apps/files` |
| `userland/photos-app` | `apps/photos` |
| `userland/vids-app` | `apps/media-player` |
| `userland/fer-demo` | `apps/demo` |
| `userland/vendor/vp8-decoder` | `third_party/vp8-decoder` |
| `userland/vendor/rusty-vp9` | `third_party/rusty-vp9` |
| `userland/vendor/filmcraft-bitstream` | `third_party/filmcraft-bitstream` |
| `userland/vendor/filmcraft-av1` | `third_party/filmcraft-av1` |
| `userland/appshared/remote.rs` | `apps/shared/remote.rs` |
| `userland/x86_64-fer-user.json` | `system/runtime/fer-rt/x86_64-fer-user.json` |
| `userland/link.ld` | `system/runtime/fer-rt/link.ld` |
| `drivers/keyboard_driver` | `system/drivers/input/hid-keyboard` |
| `drivers/video_driver` | `system/drivers/display/hd615-video` |
| `drivers/wifi_driver` | `system/drivers/network/mrvl-wifi` |
| `drivers/disk_driver` | `system/drivers/storage/disk-model` |
| `services/root_manager` | `system/services/security-svc/root-manager` |
| `drivers/hdmi_audio_driver/README.md` | `system/drivers/audio/hdmi-audio/README.md` |
| `services/security/README.md` | `system/services/security-svc/README.md` |
| `apps/shell (host)` | `tools/host-demo/src/bin/fer-shell.rs` |
| `kernel/src/main.rs (host-demo)` | `tools/host-demo/src/main.rs` |

## Scripts e ferramentas

| Legado (C3.201) | Nova árvore (C14) |
|---|---|
| `scripts/build-iso.sh` | `tools/build/build-iso.sh` |
| `scripts/build-userland.sh` | `tools/build/build-userland.sh` |
| `scripts/check-c3-environment.py` | `tools/build/check-environment.py` |
| `scripts/compare-h1.py` | `tools/bench/compare-h1.py` |
| `scripts/gen-fermedia-h264-fixtures.py` | `tools/generators/gen-fermedia-h264-fixtures.py` |
| `scripts/gen-fermedia-vp9-fixtures.py` | `tools/generators/gen-fermedia-vp9-fixtures.py` |
| `scripts/gen-fermedia-vp9-probs.py` | `tools/generators/gen-fermedia-vp9-probs.py` |
| `scripts/gen-musicas-snes.py` | `tools/generators/gen-musicas-snes.py` |
| `scripts/gen-sons-snes.py` | `tools/generators/gen-sons-snes.py` |
| `scripts/make-fer-fonts.py` | `tools/generators/make-fer-fonts.py` |
| `scripts/pack-image.py` | `tools/fer-pack/pack-image.py` |
| `scripts/run-c3-build-capture.py` | `tools/build/run-build-capture.py` |
| `scripts/run-qemu.sh` | `tools/build/run-qemu.sh` |
| `scripts/setup-c3-host.sh` | `tools/build/setup-host.sh` |
| `scripts/test-c3-contracts.py` | `tools/contracts/test-c3-contracts.py` |
| `scripts/test-c3102-net-speed.py` | `tools/contracts/test-c3102-net-speed.py` |
| `scripts/test-c3106-javascript.py` | `tools/contracts/test-c3106-javascript.py` |
| `scripts/test-c3107-rede-paralela-fetch.py` | `tools/contracts/test-c3107-rede-paralela-fetch.py` |
| `scripts/test-c3108-video-leve.py` | `tools/contracts/test-c3108-video-leve.py` |
| `scripts/test-c3120-fast-boot.py` | `tools/contracts/test-c3120-fast-boot.py` |
| `scripts/test-c3121-video-plane.py` | `tools/contracts/test-c3121-video-plane.py` |
| `scripts/test-c3122-memoria-home.py` | `tools/contracts/test-c3122-memoria-home.py` |
| `scripts/test-c3123-preempcao.py` | `tools/contracts/test-c3123-preempcao.py` |
| `scripts/test-c3124-navegador.py` | `tools/contracts/test-c3124-navegador.py` |
| `scripts/test-c3125-drivers.py` | `tools/contracts/test-c3125-drivers.py` |
| `scripts/test-c3126-fermedia.py` | `tools/contracts/test-c3126-fermedia.py` |
| `scripts/test-c3127-vp9-luz.py` | `tools/contracts/test-c3127-vp9-luz.py` |
| `scripts/test-c3128-ram-toda.py` | `tools/contracts/test-c3128-ram-toda.py` |
| `scripts/test-c3129-smp.py` | `tools/contracts/test-c3129-smp.py` |
| `scripts/test-c3130-relogio-irq.py` | `tools/contracts/test-c3130-relogio-irq.py` |
| `scripts/test-c3131-prioridade.py` | `tools/contracts/test-c3131-prioridade.py` |
| `scripts/test-c3132-botao-e-picos.py` | `tools/contracts/test-c3132-botao-e-picos.py` |
| `scripts/test-c3133-tetos-relogio.py` | `tools/contracts/test-c3133-tetos-relogio.py` |
| `scripts/test-c3134-threads.py` | `tools/contracts/test-c3134-threads.py` |
| `scripts/test-c3135-travas-finas.py` | `tools/contracts/test-c3135-travas-finas.py` |
| `scripts/test-c31351-botao-acpi.py` | `tools/contracts/test-c31351-botao-acpi.py` |
| `scripts/test-c3138-architecture.py` | `tools/contracts/test-c3138-architecture.py` |
| `scripts/test-c3139-team-thread.py` | `tools/contracts/test-c3139-team-thread.py` |
| `scripts/test-c3140-beos-smp-scheduler.py` | `tools/contracts/test-c3140-beos-smp-scheduler.py` |
| `scripts/test-c3141-beos-kernel-synchronization.py` | `tools/contracts/test-c3141-beos-kernel-synchronization.py` |
| `scripts/test-c3142-beos-wait-queues.py` | `tools/contracts/test-c3142-beos-wait-queues.py` |
| `scripts/test-c3143-beos-ipc-waitqueue.py` | `tools/contracts/test-c3143-beos-ipc-waitqueue.py` |
| `scripts/test-c3144-beos-thread-join-driver-io.py` | `tools/contracts/test-c3144-beos-thread-join-driver-io.py` |
| `scripts/test-c3145-beos-async-irq-completion.py` | `tools/contracts/test-c3145-beos-async-irq-completion.py` |
| `scripts/test-c3146-ata-irq-pio.py` | `tools/contracts/test-c3146-ata-irq-pio.py` |
| `scripts/test-c3147-ata-request-queue.py` | `tools/contracts/test-c3147-ata-request-queue.py` |
| `scripts/test-c3148-ata-irq-resumable-context.py` | `tools/contracts/test-c3148-ata-irq-resumable-context.py` |
| `scripts/test-c3149-vfs-async-io.py` | `tools/contracts/test-c3149-vfs-async-io.py` |
| `scripts/test-c3150-vfs-worker.py` | `tools/contracts/test-c3150-vfs-worker.py` |
| `scripts/test-c3151-compile-fix.py` | `tools/contracts/test-c3151-compile-fix.py` |
| `scripts/test-c3151-fer-shell-brand-lock-switcher.py` | `tools/contracts/test-c3151-fer-shell-brand-lock-switcher.py` |
| `scripts/test-c3152-1-unlock-direct-resume.py` | `tools/contracts/test-c3152-1-unlock-direct-resume.py` |
| `scripts/test-c3152-desktop-session.py` | `tools/contracts/test-c3152-desktop-session.py` |
| `scripts/test-c3152-kernel-facade-visibility.py` | `tools/contracts/test-c3152-kernel-facade-visibility.py` |
| `scripts/test-c3153-1-lock-drag-live-app.py` | `tools/contracts/test-c3153-1-lock-drag-live-app.py` |
| `scripts/test-c3153-video-benchmark.py` | `tools/contracts/test-c3153-video-benchmark.py` |
| `scripts/test-c3154-window-swipe.py` | `tools/contracts/test-c3154-window-swipe.py` |
| `scripts/test-c3155-display-activity-inhibit.py` | `tools/contracts/test-c3155-display-activity-inhibit.py` |
| `scripts/test-c3156-app-media-isolation.py` | `tools/contracts/test-c3156-app-media-isolation.py` |
| `scripts/test-c3157-window-close-fer-runtime.py` | `tools/contracts/test-c3157-window-close-fer-runtime.py` |
| `scripts/test-c3158-1-kernel-userspace-lifetime.py` | `tools/contracts/test-c3158-1-kernel-userspace-lifetime.py` |
| `scripts/test-c3158-fer-vfs-loader.py` | `tools/contracts/test-c3158-fer-vfs-loader.py` |
| `scripts/test-c3159-app-manager.py` | `tools/contracts/test-c3159-app-manager.py` |
| `scripts/test-c3160-app-manager-ui.py` | `tools/contracts/test-c3160-app-manager-ui.py` |
| `scripts/test-c3161-app-ipc-broker.py` | `tools/contracts/test-c3161-app-ipc-broker.py` |
| `scripts/test-c3162-app-runtime-title.py` | `tools/contracts/test-c3162-app-runtime-title.py` |
| `scripts/test-c3163-app-surface.py` | `tools/contracts/test-c3163-app-surface.py` |
| `scripts/test-c3164-app-window.py` | `tools/contracts/test-c3164-app-window.py` |
| `scripts/test-c3165-fer-demo.py` | `tools/contracts/test-c3165-fer-demo.py` |
| `scripts/test-c31652-page-size.py` | `tools/contracts/test-c31652-page-size.py` |
| `scripts/test-c31653-boot-gui-force.py` | `tools/contracts/test-c31653-boot-gui-force.py` |
| `scripts/test-c31654-tree-capability-probe.py` | `tools/contracts/test-c31654-tree-capability-probe.py` |
| `scripts/test-c3166-multiple-app-windows.py` | `tools/contracts/test-c3166-multiple-app-windows.py` |
| `scripts/test-c3167-display-settings.py` | `tools/contracts/test-c3167-display-settings.py` |
| `scripts/test-c3168-home-layout.py` | `tools/contracts/test-c3168-home-layout.py` |
| `scripts/test-c3169-native-display-detection.py` | `tools/contracts/test-c3169-native-display-detection.py` |
| `scripts/test-c316x-shell-restore.py` | `tools/contracts/test-c316x-shell-restore.py` |
| `scripts/test-c3170-intel-edid-safe-boot.py` | `tools/contracts/test-c3170-intel-edid-safe-boot.py` |
| `scripts/test-c3171-intel-display.py` | `tools/contracts/test-c3171-intel-display.py` |
| `scripts/test-c3172-pci-display-enumeration.py` | `tools/contracts/test-c3172-pci-display-enumeration.py` |
| `scripts/test-c3173-intel-display-driver.py` | `tools/contracts/test-c3173-intel-display-driver.py` |
| `scripts/test-c3174-beos-kernel-kit.py` | `tools/contracts/test-c3174-beos-kernel-kit.py` |
| `scripts/test-c3175-mediakit-appserver.py` | `tools/contracts/test-c3175-mediakit-appserver.py` |
| `scripts/test-c3176-appserver-owner-video.py` | `tools/contracts/test-c3176-appserver-owner-video.py` |
| `scripts/test-c3177-video-failsafe.py` | `tools/contracts/test-c3177-video-failsafe.py` |
| `scripts/test-c3178-hw-overlay.py` | `tools/contracts/test-c3178-hw-overlay.py` |
| `scripts/test-c3179-av-sync.py` | `tools/contracts/test-c3179-av-sync.py` |
| `scripts/test-c3180-gpu-window-usb-slices.py` | `tools/contracts/test-c3180-gpu-window-usb-slices.py` |
| `scripts/test-c3181-video-scrub.py` | `tools/contracts/test-c3181-video-scrub.py` |
| `scripts/test-c3182-rotacao.py` | `tools/contracts/test-c3182-rotacao.py` |
| `scripts/test-c3183-trava-navegador.py` | `tools/contracts/test-c3183-trava-navegador.py` |
| `scripts/test-c3184-navegador-processo.py` | `tools/contracts/test-c3184-navegador-processo.py` |
| `scripts/test-c3185-arquivos-processo.py` | `tools/contracts/test-c3185-arquivos-processo.py` |
| `scripts/test-c3186-wifi-fora-da-interface.py` | `tools/contracts/test-c3186-wifi-fora-da-interface.py` |
| `scripts/test-c3187-imagens-videos-processo.py` | `tools/contracts/test-c3187-imagens-videos-processo.py` |
| `scripts/test-c3188-estabilidade-apps.py` | `tools/contracts/test-c3188-estabilidade-apps.py` |
| `scripts/test-c3189-desempenho-apps.py` | `tools/contracts/test-c3189-desempenho-apps.py` |
| `scripts/test-c3190-pausa-apps.py` | `tools/contracts/test-c3190-pausa-apps.py` |
| `scripts/test-c3191-kernel-apps-separados.py` | `tools/contracts/test-c3191-kernel-apps-separados.py` |
| `scripts/test-c3192-animacao-boot.py` | `tools/contracts/test-c3192-animacao-boot.py` |
| `scripts/test-c3193-carrossel-navegador-css.py` | `tools/contracts/test-c3193-carrossel-navegador-css.py` |
| `scripts/test-c3194-degrade-sem-listras.py` | `tools/contracts/test-c3194-degrade-sem-listras.py` |
| `scripts/test-c3195-css-fontes-fer.py` | `tools/contracts/test-c3195-css-fontes-fer.py` |
| `scripts/test-c3196-video-reliability.py` | `tools/contracts/test-c3196-video-reliability.py` |
| `scripts/test-c3197-async-gpu-watchdog.py` | `tools/contracts/test-c3197-async-gpu-watchdog.py` |
| `scripts/test-c3198-vdbox-state-machine.py` | `tools/contracts/test-c3198-vdbox-state-machine.py` |
| `scripts/test-c3199-async-seek.py` | `tools/contracts/test-c3199-async-seek.py` |
| `scripts/test-c3200-seek-startup-guard.py` | `tools/contracts/test-c3200-seek-startup-guard.py` |
| `scripts/test-c3201-session-lifecycle.py` | `tools/contracts/test-c3201-session-lifecycle.py` |
| `scripts/test-c372-contracts.py` | `tools/contracts/test-c372-contracts.py` |
| `scripts/test-c373-contracts.py` | `tools/contracts/test-c373-contracts.py` |
| `scripts/test-c374-contracts.py` | `tools/contracts/test-c374-contracts.py` |
| `scripts/test-c375-contracts.py` | `tools/contracts/test-c375-contracts.py` |
| `scripts/test-c376-contracts.py` | `tools/contracts/test-c376-contracts.py` |
| `scripts/test-c377-contracts.py` | `tools/contracts/test-c377-contracts.py` |
| `scripts/test-c380-touch-cadence.py` | `tools/contracts/test-c380-touch-cadence.py` |
| `scripts/test-c381-gpio-audit.py` | `tools/contracts/test-c381-gpio-audit.py` |
| `scripts/test-c382-efi-audit.py` | `tools/contracts/test-c382-efi-audit.py` |
| `scripts/test-c383-efi-export.py` | `tools/contracts/test-c383-efi-export.py` |
| `scripts/test-c384-efi-runtime-classification.py` | `tools/contracts/test-c384-efi-runtime-classification.py` |
| `scripts/test-c385-vtd-dma-audit.py` | `tools/contracts/test-c385-vtd-dma-audit.py` |
| `scripts/test-c386-pci-isolation.py` | `tools/contracts/test-c386-pci-isolation.py` |
| `scripts/test-c387-dmar-scope-classification.py` | `tools/contracts/test-c387-dmar-scope-classification.py` |
| `scripts/test-c388-dma-isolation-eligibility.py` | `tools/contracts/test-c388-dma-isolation-eligibility.py` |
| `scripts/test-c389-root-context-plan.py` | `tools/contracts/test-c389-root-context-plan.py` |
| `scripts/test-c390-pci-read-coverage.py` | `tools/contracts/test-c390-pci-read-coverage.py` |
| `scripts/test-c391-pci-command-audit.py` | `tools/contracts/test-c391-pci-command-audit.py` |
| `scripts/test-c392-dma-active-drdh-map.py` | `tools/contracts/test-c392-dma-active-drdh-map.py` |
| `scripts/test-c393-dmar-unit-registers.py` | `tools/contracts/test-c393-dmar-unit-registers.py` |
| `scripts/test-c394-dmar-capability-decode.py` | `tools/contracts/test-c394-dmar-capability-decode.py` |
| `scripts/test-c395-efi-runtime-reservation.py` | `tools/contracts/test-c395-efi-runtime-reservation.py` |
| `scripts/test-c396-pool-reservation-hardening.py` | `tools/contracts/test-c396-pool-reservation-hardening.py` |
| `scripts/test-c397-wifi-driver.py` | `tools/contracts/test-c397-wifi-driver.py` |
| `scripts/test-compare-h1.py` | `tools/bench/test-compare-h1.py` |
| `scripts/test-disk-policies.sh` | `tools/qemu/test-disk-policies.sh` |
| `scripts/test-gui.py` | `tools/qemu/test-gui.py` |
| `scripts/test-h1-contracts.py` | `tools/contracts/test-h1-contracts.py` |
| `scripts/test-net.py` | `tools/qemu/test-net.py` |
| `scripts/test-qemu.sh` | `tools/qemu/test-qemu.sh` |
| `scripts/test-tls.py` | `tools/qemu/test-tls.py` |
| `scripts/validate-c3-build-inputs.py` | `tools/build/validate-build-inputs.py` |

## Demais itens

| Legado (C3.201) | Nova árvore (C14) |
|---|---|
| `apps/shell/src/main.rs` | `tools/host-demo/src/bin/fer-shell.rs` |
| `boot/grub.cfg` | `boot/x86_64/grub/grub.cfg` |
| `boot/linker.ld` | `boot/x86_64/linker.ld` |
| `drivers/disk_driver` | `system/drivers/storage/disk-model` |
| `drivers/disk_driver/` | `system/drivers/storage/disk-model/` |
| `drivers/hdmi_audio_driver/` | `system/drivers/audio/hdmi-audio/` |
| `drivers/hdmi_audio_driver/README.md` | `system/drivers/audio/hdmi-audio/README.md` |
| `drivers/keyboard_driver` | `system/drivers/input/hid-keyboard` |
| `drivers/keyboard_driver/` | `system/drivers/input/hid-keyboard/` |
| `drivers/video_driver` | `system/drivers/display/hd615-video` |
| `drivers/video_driver/` | `system/drivers/display/hd615-video/` |
| `drivers/wifi_driver` | `system/drivers/network/mrvl-wifi` |
| `drivers/wifi_driver/` | `system/drivers/network/mrvl-wifi/` |
| `kernel/src/Ex/README.md` | `docs/legacy/kernel/Ex-README.md` |
| `kernel/src/Fs/README.md` | `docs/legacy/kernel/Fs-README.md` |
| `kernel/src/HAL/README.md` | `docs/legacy/kernel/HAL-README.md` |
| `kernel/src/Io/README.md` | `docs/legacy/kernel/Io-README.md` |
| `kernel/src/Ke/README.md` | `docs/legacy/kernel/Ke-README.md` |
| `kernel/src/Mm/README.md` | `docs/legacy/kernel/Mm-README.md` |
| `kernel/src/Ob/README.md` | `docs/legacy/kernel/Ob-README.md` |
| `kernel/src/Ps/README.md` | `docs/legacy/kernel/Ps-README.md` |
| `kernel/src/nt/README.md` | `docs/legacy/kernel/nt-README.md` |
| `services/root_manager` | `system/services/security-svc/root-manager` |
| `services/root_manager/` | `system/services/security-svc/root-manager/` |
| `services/security/` | `system/services/security-svc/` |
| `services/security/README.md` | `system/services/security-svc/README.md` |
| `target/x86_64-unknown-none/release/fer-kernel` | `target/x86_64-unknown-none/release/feros-x86_64-boot` |
| `tools/audio-vectors.sh` | `tools/vectors/audio-vectors.sh` |
| `tools/video-vectors.sh` | `tools/vectors/video-vectors.sh` |
| `tools/wmi-golden/` | `tools/golden-tests/wmi/` |
| `tools/wpa-vectors.py` | `tools/vectors/wpa-vectors.py` |

Documentação legada: `docs/` → `docs/legacy/`, `md/` → `docs/legacy/md/`,
`RELEASE-C3.*.md` → `docs/legacy/releases/`, `*.patch` → `docs/legacy/patches/`,
`evidencias/` → `docs/legacy/evidencias/`, Makefile/GRUB/manifests C3 →
`docs/legacy/build/`.

## Ajustes necessários durante a migração

- **Edição 2024.** O código legado do kernel (edição 2021) passou por
  `cargo fix --edition` antes de entrar no crate `fer-kernel` (edição 2024,
  `#![deny(unsafe_op_in_unsafe_fn)]`). Os crates Ring 3 continuam na edição 2021.
- **`no_std` nos testes do kernel.** Os testes legados rodavam num binário com
  `std`; no crate `no_std` cada `mod tests` importa `Box/String/Vec` de `std`.
- **Pilha de boot com LTO.** Com `lto = true` e `codegen-units = 1`, as fases
  pesadas da inicialização eram absorvidas por `kernel_main` (que nunca retorna)
  e prendiam ~217 KiB da pilha de boot, reprovando o autoteste de pilha.
  `diag::benchmark::run_boot_baseline`, `runtime::init_filesystems`,
  `diag::selftest::run`, `start_disk_driver` e `start_gui` ficaram
  `#[inline(never)]` (pico voltou a ~129 KiB de 256 KiB).
- **APIC depois do preflight C13.** O preflight aquieta a xAPIC (LVT
  mascaradas, TPR=0xFF), o que bloqueava o PIT via LINT0 e travava a calibração
  SMP. `arch::x86_64::local_apic::{snapshot_handoff, restore_handoff}` devolvem
  o estado do firmware antes de `kernel_main`.
- **Assembly com LTO.** Os stubs de IDT do preflight receberam o prefixo `c13_`
  para não colidir com `trap.S` quando o LTO junta o `global_asm!` dos crates.

## Correções de defeitos encontrados (pré-existentes)

- `boot/x86_64/src/boot.S` (C13): a tag de framebuffer de 20 bytes não era
  seguida de preenchimento até 8 bytes; o GRUB 2.12 rejeitava o cabeçalho
  (`unsupported tag: 0x8`). Corrigido no boot unificado.
- `arch::x86_64::irq_lock` (C13.5): o teste de host executava `cli`/`sti` em
  Ring 3 e morria com SIGSEGV, derrubando todos os testes do kernel.
- `mem::framebuffer` (C13.15): teste usava endereço acima do limite canônico de
  47 bits que o próprio código passou a recusar.
- `fer-rt` (`nxrt`): os testes de host não compilavam (funções de
  `app_protocol` usavam `crate::sys`, que só existe no runtime bare-metal).
- `make test-userland` da C3 quebrava em `wifi-diag` (binário Ring 3 com o
  panic handler do runtime): os binários Ring 3 ficam fora dos testes de host.

## Pendências conhecidas

Resolvidas na C15 (veja `docs/STATUS-C15.md`): os 14 testes de host que já
falhavam na C3.201, os contratos `c3153`, `c3175`, `c3181`, `c372` (o `c3169`,
revertido pela C3.170, foi para `tools/contracts/superseded/`), o disco ATA que
não gravava no QEMU (era um erro do protocolo PIO data-out no `disk-svc`, não
lentidão do TCG), o catálogo de syscalls em `sdk/fer-abi` e a divisão de
`runtime/mod.rs`.

Resolvido na C16 (veja `docs/STATUS-C16.md`): os tipos de modelo C3–C7 ligados
ao mecanismo em execução (escalonador, ciclo de vida e tabela de processos,
mapeamento e faltas de página, zonas e DMA do pool de frames).

Resolvido na C17 (veja `docs/STATUS-C17.md`): `tools/qemu/test-gui.py`
reescrito para a interface atual (dirigido pelo teclado, apoiado na linha
`[fer] estado: …`) e a IRQ14 do ATA que se perdia quando o FLUSH terminava antes
de o driver voltar a esperar.

Ainda pendente: teste no Surface Go real (Wi-Fi QCA6174 para atualizar sem
mídia; C19: o driver do NVMe/eMMC interno existe, mas só foi testado no QEMU).

## C18

Travamentos da multitarefa medidos e corrigidos (`docs/STATUS-C18.md`): o
trabalhador de arquivos do kernel fatia leituras/gravações grandes, prioriza a
interface e não para a fila por causa de um pedido que não pode começar; o
NextFS grava dados sem flush por setor (um flush antes de cada commit);
`/cache` na memória; a interface não espera mais o App Server nem o FerMedia.
Latências acima do limite vão para o serial e para `/downloads/latencias.txt`
(syscall nova `SYS_LAT_READ` = 88). `make atualizacao` publica versões que o
FerOS instalado baixa sozinho e só instala quando a pessoa manda
(`docs/INSTALADOR.md`).

## C19

Driver do disco interno do Surface Go (`docs/STATUS-C19.md`): SSD NVMe e eMMC
(controlador SDHCI) no `disk-svc`, com a lógica dos controladores em
`system/drivers/storage/blkcore` (testada no host com simuladores). O kernel
libera os controladores de disco pela classe PCI só para o driver de disco
(capability nova `CAP_DISKHW`, fora de `CAP_MASK`), procura a partição FerOS em
todos os discos (ATA, NVMe, eMMC) e o Instalador grava neles de verdade.

## C20

Cópia de arquivos grandes (`docs/STATUS-C20.md`): NextFS v3 (`kernel/src/fs/nextfs3.rs`; o v2 continua montando os
discos antigos), partição de dados do Instalador com o resto do disco, raiz do modo live num disco esparso em memória
(`kernel/src/io/ramdisk.rs`) do tamanho de metade da RAM livre. Arquivos: segurar marca, barra de seleção, laço,
"Colar aqui". Calculadora nova (`sdk/fer-core/src/shell/calc.rs`) e ícone novo.

## C21

Isolamento e auto-recuperação, primeira etapa (`docs/STATUS-C21.md`, análise em `docs/ISOLAMENTO.md`): o kernel
recria o driver de disco que cai e repete o pedido; bateria, botões e diagnóstico ACPI saíram da interface para o
`acpi-svc`; supervisor na interface recria `acpi-svc`, `net-svc` e `media-svc`; `SYS_PROC_STATUS` (89); o Instalador
grava e varre os discos numa thread de trabalho de prioridade baixa (`InstallerHost::start_background`/`poll_background`,
`start_scan`/`poll_scan`; sem thread — pendrive USB, testes — continua fatiado no laço); `make test-selfheal`.

## C22

Drivers em processo próprio e disco em lote (`docs/STATUS-C22.md`, análise em `docs/ISOLAMENTO.md` seção 5):
`usb-svc`, `audio-svc` e `input-svc` (programas 25, 26 e 27 do catálogo; módulos GRUB `usb`, `audio`, `input`)
com o protocolo comum `fer_rt::svc_protocol` / `fer_rt::svc` (pedidos pelo IPC do kernel + área compartilhada); a
interface mantém as mesmas APIs (`usb::Usb`, `som::Som`, `touch::Touch`) como clientes. Disco: até 16 setores por ida
ao `disk-svc` (`wire::with_count`/`count_of`, `REQ_SIZE` 8 KiB + 8), `BlockDevice::read_sectors`/`write_sectors_nf`,
`fer.disk.batch=1` volta ao um-setor-por-ida para comparar. Kernel: `platform::dmar` (mapa do VT-d, só leitura).
Correções: `fatcore` (FAT32 pequeno), `hdacore` (RINTCNT/RIRBSTS: som mudo no QEMU). Testes: `make test-selfheal`
(agora com pendrive, HD Audio e as quedas de usb/audio/input), `make test-disk-batch`, `make test-iommu`.

## C22.1

Toque: relatórios do `input-svc` por um anel na página de folga da área (`Server::tail`/`Client::tail`,
`svc_protocol::input::RING_AT/RING_N`), não mais por evento IPC (`EV_POINTER` não é enviado). Menos despertares nos
serviços (input 8/20 ms, usb 20 ms parado, audio 20 ms sem som, acpi 25 ms) e na interface (16 ms sem dedo). GRUB:
`timeout=0`/`timeout_style=hidden` no `grub.cfg` novo, na ISO e no `grubenv` (`Env::boot_direct`, chamado em
`commit` e `arm_trial`). Teste: `fer.test.crash=...,toque` liga um painel sintético no `input-svc`.

## C22.2

Toque: `input-svc` na prioridade 100 (`B_REAL_TIME_DISPLAY_PRIORITY`); o "soltou por tempo" (120 ms) é decidido
no serviço (a interface mantém só 600 ms de rede de segurança, `Touch::pending`); o registro
`/downloads/toque-eventos.txt` é gravado 0,8 s depois de soltar, não no meio do arrasto. `make test-toque` mede a
continuidade do arrasto com o painel sintético (`FER_SMP=1` para um processador). `test-selfheal.py` pode ser
importado (o `main()` só roda como programa).

## C22.3

Tela: `DisplayCfg::default()` = resolução nativa (`display::choose` automática = painel, se couber na memória) e
`smooth: Some(true)`; `/downloads/display.cfg` ganhou `v=3` (sem ela, a configuração antiga é ignorada uma vez).
Kernel: `SYS_SET_THREAD_PRIORITY` aceita em `a[2]` a máscara de processadores (`u64::MAX` pergunta os que estão no
ar); `fer_rt::kernel_kit::{set_thread_affinity, online_cpus, driver_cpu_mask}`. `input-svc` e `audio-svc` ficam presos no
último processador (a interface fica livre); `fer.afinidade=0` desliga. O kernel não escreve mais no serial a cada
`SYS_PROC_STATUS` (retorno `RAW_TREE`) nem os prazos vencidos de espera com prazo (`[LAT]`); `sys::proc_alive_cached`. Monitor: "ms de trabalho por volta" (sem o sono) e "Descanso (processador livre)".

## C22.4

Persistência das configurações no sistema instalado. Shell: módulo `prefs` (`apps/shell/src/prefs.rs`) — `save_cfg`/`load_cfg`
gravam e leem cada configuração com uma cópia `.bak` (vale a cópia quando o principal some, vem vazio ou ilegível); usados
por `wallpaper.cfg`, `display.cfg` e `sleep.cfg`. A foto do papel de parede (índice `wallpaper::COUNT`), que nunca era gravada,
vai para `/downloads/wallpaper-a.qoi` ou `-b.qoi` (alternando; `prefs::WallWriter` grava 64 KiB por volta do laço e nunca com
o dedo na tela) e `wallpaper.cfg` passa a `COUNT a|b` só depois. Brilho e volume em `/downloads/preferencias.cfg`
(`v=1 brilho= volume=`), gravados 1,5 s depois de pararem de mudar (`fer_core::prefs::{Prefs, Debounce}`) e antes de
desligar/reiniciar. `fer_core::qoi::{encode, decode}` (QOI RGB). `Shell::{wallpaper_image, restore_wallpaper_image}`.
Antes de desligar/reiniciar a interface chama `prefs::flush_disks` (`sys::blk_flush` em cada disco: `SYS_BLK_IO` op 2,
no trabalhador de E/S; dentro do `SYS_POWER` o driver de disco não roda). Kernel: `SYS_BOOT_INFO` ganhou `rootnote=` (por que a raiz ficou na memória: modo live, partição que não montou, ou nenhum disco
com a partição do FerOS e os discos vistos). `BootInfo::{root_note, persists, storage_text}`; `SysInfo::storage` aparece em
Configurações → Dispositivos → Disco; raiz na memória num boot instalado vira aviso na Central. Teste novo
`make test-persist` / `test-persist-nvme` (`fer.test.persist=1`: três boots do disco instalado pelo `test-install`).

## C22.5

Vídeo, som e biblioteca de vídeos leem arquivos do disco do sistema aos pedaços: `apps/shell/src/kfile.rs` (`KFile`:
`mp3core::Source` sobre `lseek` + `read`, blocos de 64 KiB, cache de 32 blocos; `read_direct` para os blocos do FerMedia).
`video::Data::File(KFile)` no lugar do arquivo inteiro na RAM (`open_data`); `media::Opened` ganhou `kf` (o som e as
músicas do disco); `vidlib::with_file` usa `KFile` (saiu o teto `MAX_KERNEL_PROBE`). `shared::put` saiu (ninguém mais
registra arquivos inteiros; `get` continua). O diagnóstico de MP3 (`diag::explain`) só roda em `.mp3`. Log novo
`[fer] video: primeiro quadro na tela N ms depois do clique`. Teste `make test-video-disco` (`--alvo ide|nvme`), gancho
`fer.test.video=1` (`apps/shell/src/videoteste.rs`), `Shell::vids_play_path`; ferramentas de host ignoradas por padrão:
`fer-kernel` `c225_grava_arquivo_na_imagem` (grava um arquivo no NextFS de uma imagem) e `mp3core` `--test c225_leituras`.
`tools/qemu/test-install.py`: memória do QEMU por `FER_QEMU_MEM` (padrão 768M).

## C22.6

Wi-Fi guardado entre boots: `fer_core::wifi_auto::{WifiCfg, AutoWifi, CFG_FILE}` (`/config/wifi.cfg`,
`v=1 on= ssid=<hex> pass=<hex>`, gravado por `prefs::save_cfg` com `.bak`). `Net::poll` recebe `&mut AutoWifi`: cada
`WifiRequest` da pessoa passa por `AutoWifi::on_user` (Enable/Disable gravam ligado/desligado; Connect fica pendente e
vira a rede guardada quando o estado chega a LINK/ONLINE com o mesmo SSID; Disconnect = esquecer), e
`AutoWifi::tick(estado, ssid, agora)` devolve Enable (Wi-Fi ligado na configuração e chip desligado) ou Connect (ligado,
parado em READY, sem rede, com espera crescente). `WifiInfo::saved_ssid` + `Shell::set_wifi_saved`; o cartão
`WIFI_DISCONNECT` virou "Esquecer esta rede Wi-Fi" e aparece também com o Wi-Fi desligado quando há rede guardada.
Contrato C3.120 aceita a nova assinatura de `n.poll`. Análise das regressões: `docs/ANALISE-REGRESSOES-C14-C22.md`.
Toque: `touch::retry_begin(touch_present)` manda `OP_RESCAN`/`OP_RECOVER` por `Client::post` (novo `Client::seq`) e
`touch::retry_poll()` pega a resposta pelo número do pedido (respostas de fora de um `call` ficam em `InputSvc::rsps`);
o laço da interface não espera mais a procura do painel. O caminho síncrono (`init`/`recover`) só fica para quando o
`input-svc` não está de pé.

## C22.7

Toque: `touchcore::ihid::Panel::probe` (lê só o tamanho do relatório, 2 bytes) usado pelo `input-svc` em repouso
(`hot_until`: leituras inteiras por 250 ms depois de um relatório); `input-svc` manda uma mensagem vazia na porta
`gui-acorda` quando o dedo encosta (`Wake::poke`). Interface: cria a porta `gui-acorda`, dorme nela com prazo
(`buffer_size_etc(B_RELATIVE_TIMEOUT)`) e conta sonos além do prazo (`[fer] sono:` a cada 30 s); parada com toque e sem
entrada há 2 s dorme 33 ms (antes 16); lê o anel inteiro a cada volta (até 32 relatórios, `for _ in 0..32`), sem o
intervalo de 8/20 ms (`touch::poll_interval_ms` ficou só como referência). Vídeo: `media-svc` aceita
`proto::Source::Fs` (abre o arquivo e lê os blocos com `lseek`/`read`, `Cache::fd`, `read_block_fs`); a interface manda
`Source::Fs` para arquivos do disco do sistema (`Data::File`) e `Proxy` para o pendrive. `video-diag.txt` só é gravado
com o vídeo parado; `toque-eventos.txt` espera o vídeo acabar. Contratos C3.80, C3.130 e C3.201 atualizados. Teste
`make test-video-disco-vp8` (`--codec vp8`, `fer.test.video.arq=`).

## C22.8

Configurações: `fer_rt::paths` (todas as `.cfg` em `/config`; `migrate()` move as de `/downloads` na 1ª partida, com
cópia conferida antes de apagar); interface, serviços (`audio-svc`, `media-svc`, `input-svc`) e apps usam as constantes.
Disco: `MAX_BATCH` 16 → 128 (kernel e `disk-svc`); `blkcore::nvme` com `read_run`/`write_run` (um comando por até
64 KiB, PRP2/lista de PRPs, MDTS), buffer de DMA de 22 páginas; `disk-svc` manda o lote do NVMe inteiro e o flush de
`OP_WRITE` uma vez. `io::journal::JDisk` substitui `CachedDisk` na raiz (cache 4-vias de 1024 setores, write-back,
journal de 1 MiB reservado no fim do volume e gravado no superbloco em `"JRNL" @64`); `BlockDevice::durable` e
`note_free`; `NextFs::mount_journaled`; `SYS_BLK_IO` flush grava a transação antes; o trabalhador de E/S grava a cada
1 s (`fer.disk.journal=0` desliga). Navegador: `CAP_SANDBOX` (1 << 13): sem `CAP_FS`, caminhos só em `/cache/`; Kernel
Kit só os objetos do próprio processo; `WEB_CAPS` = IPC | superfície | sandbox; opções e console do JS em `/cache`.
IOMMU: `platform::vtd` (tabelas, domínios, registradores) e `runtime::iommu` (ligado com `fer.iommu=1`), ganchos em
`dma_alloc`, `pci_busmaster` e no fim do processo; `drv_kill` agora desliga o bus-master do disco antes de devolver
os frames. `kernel_space::map_kernel_mmio_rw`. Contratos C3.152, C3.184, C3.185, C3.187 atualizados. Testes
`make test-iommu-isolamento`; `test-persist` confere a migração de `/downloads` para `/config`.

C22.8 (2ª etapa): `boot/uefi-loader` (fora do workspace; `tools/build/build-uefi-loader.sh` -> `build/FERLOAD.EFI`),
`_start64` + marca `FER64ENT` em `boot/x86_64/src/boot.S`; a ISO grava o carregador como `efiboot.img` (o arquivo
`boot` do manifesto, instalado como `BOOTX64.EFI`) e o GRUB como módulo de slot `grubefi` (`grubx64.efi`, fora do
`boot.cfg`); `Env::commit` apaga `fer_uefi_fail`; kernel loga `[BOOT] carregador: ...; linha do kernel: ...`.
Compositor: módulo de boot `display` (PROG 28), `screenmap::F_DIRECT`, `ToServer::DesktopDamageRect`,
`RowPresenter::track_cols`/`last_rect`; a interface inicia o display-svc. SDHCI: `read_run`/`write_run` (CMD18/25,
`multi_ok`). Kernel: `CAP_SANDBOX` em `CAP_MASK`; Root Manager delega 12223 (com o bit 13). Testes:
`make test-uefi-loader`, `make test-compositor`; contratos C3.163 e C3.176 e `test-gui` atualizados.
