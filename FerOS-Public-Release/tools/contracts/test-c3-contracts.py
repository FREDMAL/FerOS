#!/usr/bin/env python3
"""Verificações estáticas dos contratos Rust/Assembly da etapa C3.

Não substitui cargo test nem boot QEMU. Confere que a ordem dos campos Rust
continua sincronizada com as operações de push/mov/pop dos stubs Assembly.
"""
from pathlib import Path
import re
import sys
import unittest

import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
PROCESS = (ROOT / "kernel/src/proc/task.rs").read_text()
ARCH = (ROOT / "kernel/src/arch/x86_64/cpu.rs").read_text()
TRAP = (ROOT / "kernel/src/arch/x86_64/trap.S").read_text()
KERNEL = (ROOT / "kernel/src/runtime/mod.rs").read_text()


def struct_fields(source: str, name: str) -> list[str]:
    match = re.search(rf"pub\s+struct\s+{name}\s*\{{(.*?)\n\}}", source, re.S)
    if not match:
        raise AssertionError(f"struct {name} não encontrada")
    return re.findall(r"pub\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*u64", match.group(1))


def pushes(block: str) -> list[str]:
    return re.findall(r"^\s*pushq\s+%([a-z0-9]+)", block, re.M)


class C3ContractTests(unittest.TestCase):
    def test_trap_frame_matches_isr_register_push_order(self):
        block = TRAP.split("isr_common:", 1)[1].split(".Lbad_trap_return:", 1)[0]
        pushed = pushes(block)
        self.assertEqual(len(pushed), 15, f"esperados 15 registradores, obtidos {pushed}")
        self.assertEqual(struct_fields(ARCH, "TrapFrame")[:15], list(reversed(pushed)))
        self.assertIn("assert!(core::mem::size_of::<TrapFrame>() == 22 * 8);", ARCH)

    def test_syscall_frame_matches_syscall_push_order(self):
        block = TRAP.split("syscall_entry:", 1)[1].split(".size syscall_entry", 1)[0]
        pushed = pushes(block)
        self.assertEqual(len(pushed), 15, f"esperados 15 registradores, obtidos {pushed}")
        self.assertEqual(struct_fields(PROCESS, "SyscallFrame"), list(reversed(pushed)))
        self.assertIn("assert!(core::mem::size_of::<SyscallFrame>() == 15 * 8);", PROCESS)

    def test_user_context_offsets_match_iret_setup(self):
        fields = struct_fields(PROCESS, "UserCtx")
        self.assertEqual(len(fields), 18)
        self.assertEqual(fields[15:], ["rip", "rsp", "rflags"])
        self.assertIn("assert!(core::mem::offset_of!(UserCtx, rip) == 120);", PROCESS)
        self.assertIn("assert!(core::mem::offset_of!(UserCtx, rsp) == 128);", PROCESS)
        self.assertIn("assert!(core::mem::offset_of!(UserCtx, rflags) == 136);", PROCESS)
        for index, reg in enumerate(fields[:15]):
            self.assertRegex(TRAP, rf"movq\s+{index * 8}\(%r15\),\s*%{reg}\b")
        self.assertIn("pushq 128(%r15)", TRAP)
        self.assertIn("pushq 136(%r15)", TRAP)
        self.assertIn("pushq 120(%r15)", TRAP)
        self.assertIn("iretq", TRAP)

    def test_user_entry_audit_rejects_non_user_addresses_and_flags(self):
        self.assertIn("pub const fn audit_user_entry(&self) -> UserEntryAudit", PROCESS)
        self.assertIn("self.rip != 0 && self.rip < USER_LIMIT", PROCESS)
        self.assertIn("self.rsp != 0 && self.rsp < USER_LIMIT", PROCESS)
        self.assertIn("self.rflags & USER_RFLAGS == USER_RFLAGS", PROCESS)
        self.assertIn("self.rflags & !USER_FLAG_MASK == 0", PROCESS)

    def test_c335_fer_window_limit_preserves_existing_apps(self):
        win = (ROOT / "sdk/fer-core/src/shell/win.rs").read_text()
        self.assertIn("pub fn window_capacity_remaining(&self) -> usize", win)
        self.assertIn("pub fn window_limit_reached(&self) -> bool", win)
        self.assertIn("let already_open = self.win.wins.iter().any", win)
        # C3.103: o limite deixou de ser fixo; vale a carga medida (memória/processador) e um teto de segurança
        self.assertIn("if !already_open && room != WinRoom::Ok", win)
        self.assertIn("pub fn win_room(&self) -> WinRoom", win)
        self.assertIn("window_capacity_follows_the_real_load_and_never_discards_existing_app_state", win)
        self.assertNotIn("descarta o app aberto mais antigo", win)

    def test_c3571_pci_config_read_allows_only_known_devices_or_pci_bridges(self):
        syscall = (ROOT / "kernel/src/syscall/mod.rs").read_text()
        helper = syscall.split("fn pci_read_target", 1)[1].split("fn sys_dma", 1)[0]
        self.assertIn("allowed(vendor, device).is_some()", helper)
        self.assertIn("c.dev.cfg_read(bdf, 0x08)", helper)
        self.assertIn("base == 0x06 && subclass == 0x04", helper)
        self.assertIn("SYS_PCI_CFG =>", syscall)
        pci_cfg = syscall.split("SYS_PCI_CFG =>", 1)[1].split("SYS_ACPI_LIST =>", 1)[0]
        self.assertIn("pci_read_target(c, a[0])", pci_cfg)
        self.assertNotIn("cfg_write", helper)
        self.assertNotIn("set_busmaster", helper)

    def test_c338_qca6174_bmi_codec_is_present_and_transport_only_used_by_the_driver(self):
        bmi = (ROOT / "system/drivers/network/athcore/src/bmi.rs").read_text()
        lib = (ROOT / "system/drivers/network/athcore/src/lib.rs").read_text()
        self.assertIn("pub mod bmi;", lib)
        for token in ("CMD_GET_TARGET_INFO: u32 = 8", "MAX_DATA: usize = 256",
                      "pub fn get_target_info()", "pub fn parse_target_info(data: &[u8])",
                      "if data.len() < 12", "pub fn write_memory(addr: u32, data: &[u8])"):
            self.assertIn(token, bmi)
        # C3.97: o transporte BMI passou a existir, mas so e usado pela subida do driver (`fwload`/`driver::start`),
        # que so roda quando o usuario liga o Wi-Fi (OP_ENABLE no net-svc); a GUI nao chama o transporte.
        self.assertIn("pub fn exchange<H: Hw + ?Sized>", bmi)
        self.assertIn("TIMEOUT_MS: u64 = 3000", bmi)
        gui = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        for fn in ("bmi::exchange", "bmi::fast_download", "bmi::done", "bmi::write_mem"):
            self.assertNotIn(fn, gui)
        self.assertIn("write_memory_is_bounded_and_little_endian", bmi)

    def test_c341_stages_ce01_descriptors_in_host_ram_only(self):
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        self.assertIn("C3.41 staging CPU-only", ath)
        self.assertIn("ce0_count == 16 && ce1_count == 32", ath)
        self.assertIn("core::sync::atomic::fence", ath)
        self.assertIn("sem escrita MMIO, sem bus-master, sem reset e sem firmware", ath)
        self.assertIn("core::ptr::read_volatile(d.cast::<u32>())", ath)

    def test_c341_keeps_ce_activation_disabled(self):
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        block = ath.split("C3.41: monta SOMENTE EM RAM", 1)[1].split("pub fn", 1)[0]
        self.assertNotIn("pci_busmaster", block)
        self.assertNotIn("write32", block)
        self.assertNotIn("init_pipes", block)

    def test_preemption_is_still_explicitly_fenced(self):
        self.assertIn("RunSaved ainda nao habilitado", KERNEL)
        self.assertIn("ContextPick::RunSaved(_) => unreachable!", KERNEL)
        self.assertIn("take_reschedule_pending()", KERNEL)
        self.assertIn("nunca dentro do handler", KERNEL.lower())

    def test_qemu_suite_has_ring3_and_failure_assertions(self):
        qemu = (ROOT / "tools/qemu/test-qemu.sh").read_text()
        self.assertIn("TODOS OS TESTES PASSARAM", qemu)
        self.assertIn("Root Manager e Shell (Ring 3)", qemu)
        self.assertIn("FALHOU\\|PANIC", qemu)
        self.assertIn("run_boot boot1 qemu64", qemu)
        self.assertIn("run_boot boot3 max", qemu)

    def test_preflight_checks_toolchain_qemu_and_python_dependencies(self):
        preflight = (ROOT / "tools/build/check-environment.py").read_text()
        for token in ("rust-src", "x86_64-unknown-none", "qemu64", "PIL",
                      "cryptography", "--json"):
            self.assertIn(token, preflight)
        self.assertIn("return 1 if failures else 0", preflight)

    def test_preflight_runs_before_full_check(self):
        makefile = (ROOT / "Makefile").read_text()
        self.assertIn("c3-preflight:", makefile)
        self.assertRegex(makefile, r"full-check:\s+c3-preflight\s+validate\s+test")  # C14: full-check

    def test_host_setup_is_opt_in_and_has_safe_modes(self):
        setup = (ROOT / "tools/build/setup-host.sh").read_text()
        self.assertIn('MODE="${1:---help}"', setup)
        self.assertIn("--print-commands", setup)
        self.assertIn("--install-system-deps", setup)
        self.assertIn("--install-rust", setup)
        self.assertIn("--all", setup)
        self.assertIn("--proto '=https' --tlsv1.2", setup)
        self.assertIn("x86_64-unknown-none", setup)

    def test_host_setup_print_mode_is_wired_to_make(self):
        makefile = (ROOT / "Makefile").read_text()
        self.assertIn("c3-setup-help:", makefile)
        self.assertIn("setup-host.sh --print-commands", makefile)

    def test_c318_build_input_validator_covers_workspaces_and_iso_modules(self):
        validator = (ROOT / "tools/build/validate-build-inputs.py").read_text()
        for token in ("Cargo.toml", "system/runtime/fer-rt/x86_64-fer-user.json", "disk.nximg",
                      "gui.nximg", "net.nximg", "multiboot2 /boot/feros-x86_64.elf"):
            self.assertIn(token, validator)
        makefile = (ROOT / "Makefile").read_text()
        self.assertIn("c3-build-inputs:", makefile)
        self.assertRegex(makefile, r"full-check:\s+c3-preflight validate test")  # C14: alvo full-check

    def test_c343_rom_observation_is_non_destructive_and_wired_to_settings(self):
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        gui = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        shell = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
        settings = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
        block = ath.split("pub fn rom_observe()", 1)[1].split("/// C3.45", 1)[0]
        self.assertIn("FW_INDICATOR", block)
        self.assertIn("SOC_WAKE, 1", block)
        self.assertIn("SOC_WAKE, 0", block)
        self.assertNotIn("SOC_GLOBAL_RESET,", block)
        self.assertNotIn("dma_alloc", block)
        self.assertNotIn("SOC_RESET_CONTROL,", block)
        self.assertIn("take_wifi_rom_diag", shell)
        self.assertIn("WIFI_ROM_DIAG", settings)
        self.assertIn("ath::rom_observe()", gui)

    def test_grub_menu_uses_current_workspace_version(self):
        grub = (ROOT / "boot/x86_64/grub/grub.cfg").read_text()
        self.assertIn("FerOS v0.25.0", grub)
        self.assertNotIn("v0.15.0", grub)

    def test_host_setup_does_not_install_in_default_mode(self):
        setup = (ROOT / "tools/build/setup-host.sh").read_text()
        self.assertIn('MODE="${1:---help}"', setup)
        self.assertIn('  --help|-h)', setup)
        self.assertIn('  --install-system-deps)', setup)

    def test_c319_preflight_separates_build_and_full_profiles(self):
        preflight = (ROOT / "tools/build/check-environment.py").read_text()
        self.assertIn('choices=("build", "full")', preflight)
        self.assertIn('args.profile == "full"', preflight)
        self.assertIn('"stage": "C3.20"', preflight)

    def test_c319_build_target_is_sequential_and_fail_fast(self):
        makefile = (ROOT / "Makefile").read_text()
        block = makefile.split("c3-build:\n", 1)[1].split("\n#", 1)[0]
        # C14: validate = c3-build-inputs, contracts = test-c3-contracts, test inclui test-userland
        expected = ["c3-preflight-build", "validate", "contracts", "test", "iso"]
        positions = [block.index(f"$(MAKE) {name}") for name in expected]
        self.assertEqual(positions, sorted(positions))

    def test_c319_full_check_still_requires_qemu(self):
        makefile = (ROOT / "Makefile").read_text()
        self.assertIn("python3 tools/build/check-environment.py --profile full", makefile)
        self.assertIn("full-check: c3-preflight validate test", makefile)

    def test_c320_host_setup_has_build_only_and_prepare_modes(self):
        setup = (ROOT / "tools/build/setup-host.sh").read_text()
        self.assertIn("run_build_system_install()", setup)
        self.assertIn("--install-build-deps", setup)
        self.assertIn("--print-build-commands", setup)
        self.assertIn("--prepare-build", setup)
        self.assertIn("--profile build", setup)
        self.assertIn("export PATH=\"${CARGO_HOME:-$HOME/.cargo}/bin:$PATH\"", setup)

    def test_c320_build_dependencies_do_not_require_qemu(self):
        setup = (ROOT / "tools/build/setup-host.sh").read_text()
        block = setup.split("run_build_system_install() {", 1)[1].split("\nrun_system_install()", 1)[0]
        self.assertNotIn("qemu-system-x86", block)
        self.assertIn("xorriso", block)
        self.assertIn("grub", block)

    def test_c320_prepare_mode_is_explicit_not_default(self):
        setup = (ROOT / "tools/build/setup-host.sh").read_text()
        self.assertIn('MODE="${1:---help}"', setup)
        self.assertIn('  --prepare-build)', setup)
        self.assertIn('  --help|-h)', setup)

    def test_c321_build_capture_preserves_exit_code_and_evidence(self):
        capture = (ROOT / "tools/build/run-build-capture.py").read_text()
        for token in ("make, \"c3-build\"", "c3-build-capture.log",
                      "c3-build-capture.json", '"exit_code": proc.returncode',
                      "return proc.returncode", "Não instala dependências"):
            self.assertIn(token, capture)
        makefile = (ROOT / "Makefile").read_text()
        self.assertIn("c3-build-capture:", makefile)
        self.assertIn("run-build-capture.py", makefile)

    def test_c322_only_slow_storage_io_triggers_usb_recovery(self):
        usb = (ROOT / "system/services/usb-svc/src/driver.rs").read_text()  # C22: o driver USB saiu da interface
        self.assertIn('matches!(&raw_result, Err(FsError::Io(_))) && took >= 1500', usb)
        self.assertIn("Erros de nome, diretório, espaço ou metadados não devem derrubar o USB", usb)

    def test_c322_reset_discards_stale_mount_and_open_handles(self):
        usb = (ROOT / "system/services/usb-svc/src/driver.rs").read_text()  # C22: o driver USB saiu da interface
        block = usb.split("let reset = x.reset_device(dev, slot);", 1)[1].split("\\n            }", 1)[0]
        self.assertIn("self.drives.retain(|d| d.slot != slot)", block)
        self.assertIn("self.files.iter_mut()", block)
        self.assertIn("o.slot == slot", block)
        self.assertIn("aguardando nova enumeração e montagem", block)

    def test_c322_diagnostics_identify_slot_and_elapsed_time(self):
        usb = (ROOT / "system/services/usb-svc/src/driver.rs").read_text()  # C22: o driver USB saiu da interface
        self.assertIn("erro de arquivo no slot {} após {} ms", usb)
        self.assertIn("slot {}: erro de I/O após {} ms", usb)
        self.assertNotIn("falhou depois de {} ms; recusando pedidos por 15 s", usb)

    def test_c323_iso9660_live_media_is_marked_boot_protected(self):
        usb = (ROOT / "system/services/usb-svc/src/driver.rs").read_text()  # C22: o driver USB saiu da interface
        self.assertIn("pub boot_protected: bool", usb)
        self.assertIn('v.kind == "ISO9660"', usb)
        self.assertIn('v.name.eq_ignore_ascii_case("ISOIMAGE")', usb)
        self.assertIn("mídia Live/ISO9660; reset automático desabilitado", usb)

    def test_c323_boot_protected_media_never_uses_automatic_reset(self):
        usb = (ROOT / "system/services/usb-svc/src/driver.rs").read_text()  # C22: o driver USB saiu da interface
        block = usb.split("if slow_io {", 1)[1].split("\\n        }\\n        result", 1)[0]
        self.assertIn("if protected", block)
        protected = block.split("if protected {", 1)[1].split("} else {", 1)[0]
        self.assertNotIn("reset_device", protected)
        self.assertIn("LIVE USB protegido, reset automático bloqueado", protected)
        self.assertIn("x.reset_device(dev, slot)", block)

    def test_c323_usb_diagnostics_expose_live_protection_state(self):
        usb = (ROOT / "system/services/usb-svc/src/driver.rs").read_text()  # C22: o driver USB saiu da interface
        self.assertIn("LIVE USB PROTEGIDO", usb)
        self.assertIn("d.boot_protected", usb)

    def test_c324_hub_get_status_uses_per_port_backoff(self):
        driver = (ROOT / "system/drivers/bus/xhcicore/src/driver.rs").read_text()
        self.assertIn("hub_status_retry: Vec<(u8, u8, u64)>", driver)
        self.assertIn("now.saturating_add(1500)", driver)
        self.assertIn("nova tentativa em 1500 ms", driver)
        self.assertIn("self.hub_status_retry.retain", driver)

    def test_c324_usb_log_reports_full_hub_topology(self):
        usb = (ROOT / "system/services/usb-svc/src/driver.rs").read_text()  # C22: o driver USB saiu da interface
        self.assertIn("rota {:#x} profundidade {}", usb)
        self.assertIn("pai slot {} porta {}", usb)
        self.assertIn("ligado direto à raiz", usb)

    def test_c324_mass_storage_log_reports_bulk_endpoints(self):
        msc = (ROOT / "system/drivers/bus/xhcicore/src/msc.rs").read_text()
        self.assertIn("endpoint bulk: endereco {:#04x}, max_packet {} bytes", msc)
        self.assertIn("direcao {}", msc)

    def test_c325_command_ring_abort_preserves_valid_64bit_dequeue(self):
        driver = (ROOT / "system/drivers/bus/xhcicore/src/driver.rs").read_text()
        abort = driver.split("fn abort_command_ring", 1)[1].split("fn wait_xfer", 1)[0]
        self.assertIn("wr64(h, op + CRCR, abort)", abort)
        self.assertIn("self.cmd.enq_phys(h) & !0xF", abort)
        self.assertIn("saturating_sub(t0) < 5000", abort)
        self.assertIn("self.fatal = Some(msg.clone())", abort)
        self.assertNotIn("wr32(h, op + CRCR, 1 << 2)", abort)

    def test_c325_transfer_events_must_belong_to_submitted_td(self):
        driver = (ROOT / "system/drivers/bus/xhcicore/src/driver.rs").read_text()
        wait = driver.split("fn wait_xfer", 1)[1].split("// ───────────────────────── contextos", 1)[0]
        self.assertIn("td_ptrs: &[u64]", wait)
        self.assertIn("td_ptrs.iter().any(|ptr| *ptr == e.2)", wait)
        self.assertNotIn("e.3 != CC_SUCCESS && e.3 != CC_SHORT", wait)

    def test_c325_endpoint_halt_recovery_clears_device_feature_in_order(self):
        driver = (ROOT / "system/drivers/bus/xhcicore/src/driver.rs").read_text()
        reset = driver.split("pub fn reset_endpoint", 1)[1].split("pub fn recover_endpoint", 1)[0]
        self.assertLess(reset.index("C_RESET_EP"), reset.index("self.control(h, slot, 0x02, 1"))
        self.assertLess(reset.index("self.control(h, slot, 0x02, 1"), reset.index("C_SET_TR_DEQ"))
        msc = (ROOT / "system/drivers/bus/xhcicore/src/msc.rs").read_text()
        self.assertIn("sequencia xHCI completa", msc)

    def test_c3251_fatal_message_uses_alloc_string_without_tostring_trait(self):
        driver = (ROOT / "system/drivers/bus/xhcicore/src/driver.rs").read_text()
        self.assertIn('String::from("Command Ring Abort nao parou o controlador em 5 s")', driver)
        self.assertNotIn('"Command Ring Abort nao parou o controlador em 5 s".to_string()', driver)

    def test_c326_file_copy_contract_and_gui_integration_are_preserved(self):
        fsjobs = (ROOT / "sdk/fer-core/src/fsjobs.rs").read_text()
        gui = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        self.assertIn("nunca sobrescreve", fsjobs)
        self.assertIn("mover = copiar tudo + só então apagar a origem", fsjobs)
        self.assertIn("fn copies_a_file_byte_for_byte_and_keeps_the_original()", fsjobs)
        self.assertIn("fn copies_folders_recursively_with_empty_ones_too()", fsjobs)
        files = (ROOT / "sdk/fer-core/src/shell/files.rs").read_text()
        self.assertIn("fn a_failing_copy_to_the_ram_disk_says_why_and_leaves_no_partial_file()", files)
        self.assertIn("fsjobs::", gui)
        self.assertIn("fs_pending", gui)

    def test_c326_mp3_playback_contract_and_gui_integration_are_preserved(self):
        media = (ROOT / "apps/shell/src/media.rs").read_text()
        gui = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        som = (ROOT / "apps/shell/src/som.rs").read_text() + (ROOT / "system/services/audio-svc/src/main.rs").read_text()  # C22
        self.assertIn('l.ends_with(".mp3")', media)
        self.assertIn('mp3core::open_audio(s)', media)
        self.assertIn("pub struct Playback", media)
        self.assertIn("som.set_stream", media)
        self.assertIn("playback.pump(", gui)
        self.assertIn("media::read_chunk", gui)
        self.assertIn("pub fn set_stream", som)

    def test_c325_dma_publication_and_consumption_barriers(self):
        hw = (ROOT / "system/drivers/bus/xhcicore/src/hw.rs").read_text()
        ring = (ROOT / "system/drivers/bus/xhcicore/src/ring.rs").read_text()
        driver = (ROOT / "system/drivers/bus/xhcicore/src/driver.rs").read_text()
        self.assertIn("pub fn dma_wmb()", hw)
        self.assertIn("pub fn dma_rmb()", hw)
        self.assertIn("dma_wmb();", ring)
        self.assertIn("dma_rmb();", ring)
        self.assertIn("dma_wmb();", driver)


    def test_c329_focus_history_cycles_and_restores_without_new_shell_chrome(self):
        win = (ROOT / "sdk/fer-core/src/shell/win.rs").read_text()
        for token in ("pub fn cycle_window(&mut self, direction: i8) -> bool",
                      "pub fn restore_last_window(&mut self) -> bool",
                      "focus_order: u64",
                      "focus_order_cycles_and_restores_recent_minimized_window"):
            self.assertIn(token, win)
        self.assertIn("sort_by_key(|w| core::cmp::Reverse(w.focus_order))", win)
        self.assertNotIn("Taskbar", win)
        self.assertNotIn("Windows 11", win)

    def test_c328_window_management_api_preserves_the_original_shell_layout(self):
        win = (ROOT / "sdk/fer-core/src/shell/win.rs").read_text()
        for token in ("pub fn open_windows(&self) -> Vec<AppId>",
                      "pub fn activate_window(&mut self, app: AppId) -> bool",
                      "pub fn minimize_window(&mut self, app: AppId) -> bool",
                      "pub fn close_window(&mut self, app: AppId) -> bool",
                      "window_management_api_lists_activates_minimizes_and_closes_without_layout_changes",
                      "opening_an_existing_app_reuses_its_window_instead_of_duplicating_it"):
            self.assertIn(token, win)
        self.assertIn("self.activate_window(app)", win)
        self.assertIn("draw_home_panes", win, "mantém a navegação original do shell")
        self.assertNotIn("Taskbar", win)
        self.assertNotIn("Windows 11", win)

    def test_c327_background_music_is_independent_from_window_visibility(self):
        win = (ROOT / "sdk/fer-core/src/shell/win.rs").read_text()
        music = (ROOT / "sdk/fer-core/src/shell/music.rs").read_text()
        self.assertIn("Minimizar o player preserva a reproducao em segundo plano", win)
        self.assertNotIn("music_hidden", win)
        self.assertIn("background_music_survives_minimize_and_app_switch_but_stops_on_close", music)
        self.assertIn("trocar para outro app mantém o áudio em segundo plano", music)
        self.assertIn("fechar todas pausa", music)

    def test_c336_ipc_authorization_is_rechecked_inside_broker(self):
        ipc = (ROOT / "kernel/src/ipc/messages.rs").read_text()
        syscall = (ROOT / "kernel/src/syscall/mod.rs").read_text()
        self.assertIn("pub fn send_authorized(&self, msg: Message, send_mask: u32)", ipc)
        self.assertIn("if !may_send(send_mask, msg.to)", ipc)
        self.assertIn("fn send(&self, msg: Message)", ipc)
        self.assertIn("broker_rechecks_destination_authorization", ipc)
        # C3.135: o mesmo envio autorizado, agora numa funcao comum ao caminho completo e ao caminho sem a trava global
        self.assertTrue("c.ipc.send_authorized(msg, c.send_mask)" in syscall or "ipc.send_authorized(msg, send_mask)" in syscall)

    def test_c3341_boot_diagnostics_mark_gui_and_ring3_boundaries(self):
        main = (ROOT / "kernel/src/init/mod.rs").read_text()
        kernel = (ROOT / "kernel/src/runtime/mod.rs").read_text()
        self.assertIn("[BOOT-GUI] iniciando grupo do Root Manager", main)
        self.assertIn("[BOOT-GUI] grupo grafico retornou ao kernel", main)
        self.assertIn("[BOOT-PROC] entrando Ring 3", kernel)
        self.assertIn("[BOOT-PROC] retorno Ring 3", kernel)


    def test_c340_dma_ce_preflight_is_opt_in_and_non_destructive(self):
        pre = (ROOT / "system/drivers/network/athcore/src/preflight.rs").read_text()
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        main = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        stage = ath[ath.find("pub fn ce_dma_preflight"):]
        self.assertIn("AddressAbove32Bit", pre)
        self.assertIn("UnalignedPhysical", pre)
        self.assertIn("Ce::layout(len)", pre)
        self.assertIn("/downloads/wifi-ce-preflight.cfg", stage)
        self.assertNotIn("pci_busmaster", stage)
        self.assertNotIn("write32", stage)
        self.assertIn("ath::ce_dma_preflight()", main)
        shell = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
        settings = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
        self.assertIn("take_wifi_ce_preflight", shell)
        self.assertIn("Wi-Fi · preparar teste CE/DMA", settings)
        self.assertIn('touch::save_text("/downloads/wifi-ce-preflight.cfg"', main)
        self.assertTrue("if shell.take_wifi_ce_preflight()" in main or "shell.take_wifi_ce_preflight()," in main)  # C3.186: vira item da lista do wifi-diag


    def test_c342_qca6174_reset_is_explicit_and_gated(self):
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        main = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        shell = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
        settings = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
        body = ath[ath.find("pub fn rom_reset_controlled"):ath.find("/// C3.44", ath.find("pub fn rom_reset_controlled"))]
        self.assertIn("reset::run(&mut bar", body)
        self.assertIn("if cold != Outcome::Ok", body)
        self.assertIn("reset::warm_cpu", body)
        self.assertIn("wifi-rom-reset-diagnostico.txt", body)
        self.assertIn("take_wifi_rom_reset", shell)
        self.assertIn("Wi-Fi · reset controlado da ROM (experimental)", settings)
        self.assertIn("ath::rom_reset_controlled()", main)
        self.assertNotIn("pci_busmaster", body)
        self.assertNotIn("dma_alloc", body)

    def test_c342_reset_does_not_enable_dma_or_program_copy_engines(self):
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        body = ath[ath.find("pub fn rom_reset_controlled"):ath.find("/// C3.44", ath.find("pub fn rom_reset_controlled"))]
        self.assertNotIn("CE0_BASE", body)
        self.assertNotIn("CE_CTRL", body)
        self.assertNotIn("pci_busmaster", body)
        self.assertIn("sem bus-master", body)

    def test_c344_audits_all_copy_engines_without_programming_them(self):
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        block = ath.split("pub fn rom_observe()", 1)[1].split("/// C3.45", 1)[0]
        block = block.split("\n}\n", 1)[0]
        self.assertIn("C3.44 preflight warm reset QCA6174", block)
        self.assertIn("for ce in 0..8usize", block)
        for token in ("SR_BA", "SR_SIZE", "DR_BA", "DR_SIZE", "CTRL1", "HOST_IE", "MISC_IE", "SRC_WR", "DST_WR", "SRC_RI", "DST_RI"):
            self.assertIn(token, block)
        self.assertIn("/downloads/wifi-rom-preflight-c344.txt", block)
        self.assertIn("bar.wr(SOC_WAKE, 1)", block)
        self.assertIn("bar.wr(SOC_WAKE, 0)", block)
        self.assertNotIn("bar.wr(base", block)
        self.assertNotIn("pci_busmaster", block)
        self.assertNotIn("warm_cpu(", block)
        self.assertNotIn("reset::run(", block)

    def test_c344_ui_explains_read_only_ce_audit(self):
        settings = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
        main = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        self.assertIn("Wi-Fi · auditoria ROM/CE (C3.44)", settings)
        self.assertIn("wifi-rom-preflight-c344.txt", main)


    def test_c346_qca6174_profile_matches_ath10k_and_is_non_destructive(self):
        root = Path(__file__).resolve().parents[2]
        profile = (root / "system/drivers/network/athcore/src/qca6174.rs").read_text()
        settings = (root / "sdk/fer-core/src/shell/settings.rs").read_text()
        shell = (root / "sdk/fer-core/src/shell.rs").read_text()
        gui = (root / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        main = (root / "apps/shell/src/main.rs").read_text() + (root / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        self.assertIn("src_entries: 8192", profile)
        self.assertIn("dst_entries: 512", profile)
        self.assertIn("QCA6174 override", profile)
        self.assertIn("HOST_ONLY", profile)
        self.assertIn("256 * 1024", profile)
        self.assertIn("WIFI_C346_PROFILE", settings)
        self.assertIn("take_wifi_c346_profile", shell)
        self.assertIn("qca6174_ce_profile", gui)
        self.assertIn("take_wifi_c346_profile", main)
        body = gui[gui.index("pub fn qca6174_ce_profile") :].split("\npub fn ", 1)[0]
        self.assertNotIn("mmio_map", body)
        self.assertNotIn("bus_master", body)
        self.assertIn("wifi-qca6174-ce-profile-c346.txt", body)


    def test_c352_bmi_preflight_is_gated_and_cpu_only(self):
        root = Path(__file__).resolve().parents[2]
        bmi = (root / "system/drivers/network/athcore/src/bmi_transport.rs").read_text()
        gui = (root / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        settings = (root / "sdk/fer-core/src/shell/settings.rs").read_text()
        shell = (root / "sdk/fer-core/src/shell.rs").read_text()
        main = (root / "apps/shell/src/main.rs").read_text() + (root / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        self.assertIn("CMD_GET_TARGET_INFO", (root / "system/drivers/network/athcore/src/bmi.rs").read_text())
        self.assertIn("DEFAULT_TIMEOUT_MS: u32 = 250", bmi)
        self.assertIn("DmaAddressSpaceNotIsolated", bmi)
        self.assertIn("DmaCoherencyNotProven", bmi)
        self.assertIn("pub fn qca6174_bmi_preflight_c352", gui)
        self.assertIn("wifi-qca6174-bmi-preflight-c352.txt", gui)
        self.assertIn("WIFI_C352_BMI_PREFLIGHT", settings)
        self.assertIn("take_wifi_c352_bmi_preflight", shell)
        self.assertIn("take_wifi_c352_bmi_preflight", main)
        block = gui.split("pub fn qca6174_bmi_preflight_c352", 1)[1]
        self.assertNotIn("pci_busmaster", block)
        self.assertNotIn("write32", block)
        self.assertIn("BLOQUEADO com seguranca", block)

    def test_c345_pcie_bmi_audit_is_read_only_and_wired_to_settings(self):
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        main = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        shell = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
        settings = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
        block = ath.split("pub fn bmi_transport_audit()", 1)[1]
        self.assertIn("PCIe capability", block)
        self.assertIn("Link Status", block)
        self.assertIn("MSI capability", block)
        self.assertIn("for ce in 0..8usize", block)
        self.assertIn("/downloads/wifi-pcie-bmi-c345.txt", block)
        self.assertIn("bar.wr(SOC_WAKE, 1)", block)
        self.assertIn("bar.wr(SOC_WAKE,0)", block)
        self.assertNotIn("pci_busmaster", block)
        self.assertNotIn("bar.wr(b", block)
        self.assertIn("take_wifi_c345_diag", shell)
        self.assertIn("Wi-Fi · auditoria PCIe/BMI (C3.45)", settings)
        self.assertIn("ath::bmi_transport_audit()", main)


    def test_c347_dma_arena_plan_accounts_for_tx_rx_and_is_cpu_only(self):
        root = Path(__file__).resolve().parents[2]
        profile = (root / "system/drivers/network/athcore/src/qca6174.rs").read_text()
        settings = (root / "sdk/fer-core/src/shell/settings.rs").read_text()
        shell = (root / "sdk/fer-core/src/shell.rs").read_text()
        gui = (root / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        main = (root / "apps/shell/src/main.rs").read_text() + (root / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        self.assertIn("pub fn dma_plan()", profile)
        self.assertIn("tx_buffers", profile)
        self.assertIn("rx_buffers", profile)
        self.assertIn("DMA_ALIGN: usize = 4096", profile)
        self.assertIn("recommended_bytes", profile)
        self.assertIn("WIFI_C347_DMA_PLAN", settings)
        self.assertIn("take_wifi_c347_dma_plan", shell)
        self.assertIn("qca6174_dma_plan", gui)
        body = gui.split("pub fn qca6174_dma_plan()", 1)[1]
        self.assertIn("wifi-qca6174-dma-plan-c347.txt", body)
        self.assertNotIn("mmio_map", body)
        self.assertNotIn("pci_busmaster", body)
        self.assertIn("ath::qca6174_dma_plan()", main)

    def test_c349_prepares_ce7_descriptors_cpu_only_and_is_wired_to_settings(self):
        root = Path(__file__).resolve().parents[2]
        sync = (root / "system/drivers/network/athcore/src/dma_sync.rs").read_text()
        gui = (root / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        settings = (root / "sdk/fer-core/src/shell/settings.rs").read_text()
        main = (root / "apps/shell/src/main.rs").read_text() + (root / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        self.assertIn("prepare_pair", sync)
        self.assertIn("encode_desc", sync)
        self.assertIn("_mm_sfence", gui)
        self.assertIn("wifi-qca6174-dma-prep-c349.txt", gui)
        self.assertIn("WIFI_C349_DMA_PREPARE", settings)
        self.assertIn("take_wifi_c349_dma_prepare", main)
        self.assertIn("nenhum registrador CE foi escrito", gui)

    def test_c348_dma_arena_allocation_is_bounded_and_never_publishes_ce(self):
        pci = (ROOT / "kernel/src/platform/pci.rs").read_text()
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        settings = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
        self.assertIn("pages > 2048", pci)
        self.assertIn("pub fn qca6174_dma_alloc_test()", ath)
        self.assertIn("end <= 0x1_0000_0000", ath)
        self.assertIn("sem BAR/MMIO, sem reset, sem bus-master, sem filas", ath)
        self.assertIn("wifi-qca6174-dma-alloc-c348.txt", ath)
        self.assertIn("WIFI_C348_DMA_ALLOC", settings)


    def test_settings_network_page_has_touch_scrolling_and_visible_scrollbar(self):
        settings = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
        shell = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
        win = (ROOT / "sdk/fer-core/src/shell/win.rs").read_text()
        self.assertIn("content_scroll", settings)
        self.assertIn("content_dragging", settings)
        self.assertIn("deslize para rolar", settings)
        self.assertIn("clip_intersect(content_view)", settings)
        self.assertIn("AppSettingsScroll", shell)
        self.assertIn("settings_scroll_end(x, y)", win)
        self.assertIn("WIFI_C348_DMA_ALLOC", settings)


    def test_c350_cache_maintenance_is_feature_gated_and_non_destructive(self):
        dma = (ROOT / "system/drivers/network/athcore/src/dma_sync.rs").read_text()
        ath = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
        settings = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
        main = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
        self.assertIn("r.edx & (1 << 19)", dma)
        self.assertIn('"clflush [{addr}]"', dma)
        self.assertIn('"mfence"', dma)
        self.assertIn("flush_invalidate_range", ath)
        self.assertIn("bus-master desligado", ath)
        self.assertIn("WIFI_C350_CACHE_TEST", settings)
        self.assertIn("take_wifi_c350_cache_test", main)
        self.assertIn("wifi-qca6174-cache-c350.txt", ath)


# C3.53: auditoria ACPI DMAR somente leitura integrada ao menu Rede.
ath53 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings53 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell53 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main53 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
assert "qca6174_dmar_audit_c353" in ath53
assert "SYS_ACPI_LIST" in (ROOT / "system/runtime/fer-rt/src/abi.rs").read_text() or "acpi_list(i)" in ath53
assert "acpi_list(i)" in ath53 and "acpi_read(i" in ath53
assert "WIFI_C353_DMAR_AUDIT" in settings53 and "Auditar IOMMU/DMAR" in settings53
assert "take_wifi_c353_dmar_audit" in shell53 and "take_wifi_c353_dmar_audit" in main53
assert "pci_busmaster" not in ath53[ath53.index("pub fn qca6174_dmar_audit_c353"): ]
assert "C3.53 concluida" in ath53
print("C3.53: auditoria DMAR integrada e somente leitura")

# C3.54: bateria integrada segura de diagnóstico QCA6174 acionável em um toque.
ath54 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings54 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell54 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main54 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
suite54 = ath54[ath54.index("pub fn qca6174_full_safe_suite_c354"):]
assert "qca6174_full_safe_suite_c354" in ath54
assert "WIFI_C354_FULL_SAFE_SUITE" in settings54 and "diagnóstico completo seguro (C3.54)" in settings54
assert "take_wifi_c354_full_safe_suite" in shell54 and "take_wifi_c354_full_safe_suite" in main54
for required in ["rom_observe()", "bmi_transport_audit()", "qca6174_ce_profile()", "qca6174_dma_plan()", "qca6174_dma_alloc_test()", "qca6174_dma_prepare_c349()", "qca6174_dma_cache_test_c350()", "qca6174_dma_sync_test_c351()", "qca6174_bmi_preflight_c352()", "qca6174_dmar_audit_c353()"]:
    assert required in suite54, required
for forbidden in ["pci_busmaster", "pci_cfg_write", "reset_cold", "publish_ring", "bmi_send"]:
    assert forbidden not in suite54, forbidden
assert "/downloads/wifi-qca6174-suite-c354.txt" in suite54
print("C3.54: bateria integrada segura QCA6174 acionavel em um toque")

# C3.55: uma arena contigua compartilhada evita esgotar a quota por alocacoes repetidas.
ath55 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
helper55 = ath55[ath55.index("fn qca6174_dma_arena"):ath55.index("/// `None` se o QCA6174")]
assert "static mut ARENA" in helper55
assert "sys::dma_alloc(pages as u32)" in helper55
assert "old_pages != pages" in helper55
for fn in ["qca6174_dma_alloc_test", "qca6174_dma_prepare_c349", "qca6174_dma_cache_test_c350", "qca6174_dma_sync_test_c351"]:
    body = ath55[ath55.index("pub fn " + fn):]
    body = body[:body.find("\npub fn ", 1)] if "\npub fn " in body[1:] else body
    assert "qca6174_dma_arena(pages)" in body, fn
    assert "sys::dma_alloc(pages as u32)" not in body, fn
print("C3.55: arena DMA compartilhada entre C3.48–C3.51; evita alocacoes duplicadas")

# C3.56: parser de escopos DMAR para o QCA6174, estritamente ACPI read-only.
ath56 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings56 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell56 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main56 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
fn56 = ath56[ath56.index("pub fn qca6174_dmar_scopes_c356"):ath56.index("/// C3.54")]
assert "dmar_scope_matches_qca6174" in ath56
for token in ["DRHD", "RMRR", "start_bus", "device/function", "alvo QCA6174", "estruturas_malformadas"]:
    assert token in fn56 or token in ath56, token
assert "WIFI_C356_DMAR_SCOPES" in settings56 and "escopos DMAR do QCA6174 (C3.56)" in settings56
assert "take_wifi_c356_dmar_scopes" in shell56 and "take_wifi_c356_dmar_scopes" in main56
for forbidden in ["pci_busmaster", "pci_cfg_write", "reset_cold", "publish_ring", "bmi_send"]:
    assert forbidden not in fn56, forbidden
assert "/downloads/wifi-qca6174-dmar-scopes-c356.txt" in fn56
print("C3.56: auditoria de escopos DMAR somente leitura integrada ao menu Rede")


# C3.57: topologia PCI somente leitura para reconstruir pontes até o QCA6174.
ath57 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings57 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell57 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main57 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
fn57 = ath57[ath57.index("pub fn qca6174_pci_topology_c357"):ath57.index("pub fn qca6174_full_safe_suite_c354")]
for token in ["sys::pci_find", "sys::pci_cfg", "0x18", "secondary", "subordinate", "alvo QCA6174", "wifi-qca6174-pci-topology-c357.txt"]:
    assert token in fn57, token
assert "WIFI_C357_PCI_TOPOLOGY" in settings57
assert "take_wifi_c357_pci_topology" in shell57 and "take_wifi_c357_pci_topology" in main57
for forbidden in ["pci_busmaster", "pci_cfg_write", "reset_cold", "publish_ring", "bmi_send", "dma_alloc"]:
    assert forbidden not in fn57, forbidden
print("C3.57: topologia PCI/bridges QCA6174 somente leitura integrada ao menu Rede")


# C3.59: correlacao de caminho PCI com scopes DMAR, sem ativar DMA.
ath59 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings59 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell59 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main59 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
fn59 = ath59[ath59.index("pub fn qca6174_dmar_path_c359"): ]
for token in ["ESCOPO EXATO", "include_all=true", "DRHD", "RMRR", "wifi-qca6174-dmar-path-c359.txt"]:
    assert token in fn59, token
assert "WIFI_C359_DMAR_PATH" in settings59
assert "take_wifi_c359_dmar_path" in shell59 and "take_wifi_c359_dmar_path" in main59
for forbidden in ["pci_cfg_write", "pci_busmaster", "reset_cold", "publish_ring", "bmi_send"]:
    assert forbidden not in fn59, forbidden
print("C3.59: correlacao PCI/DMAR somente leitura integrada ao menu Rede")

# C3.60: auditoria DRHD/include_all somente leitura.
ath60 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings60 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell60 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main60 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
fn60 = ath60[ath60.index("pub fn qca6174_dmar_units_c360"): ]
for token in ["DRHD#", "include_all", "SELECAO DECLARADA", "CANDIDATO PADRAO", "wifi-qca6174-dmar-units-c360.txt"]:
    assert token in fn60, token
assert "WIFI_C360_DMAR_UNITS" in settings60
assert "take_wifi_c360_dmar_units" in shell60 and "take_wifi_c360_dmar_units" in main60
for forbidden in ["pci_cfg_write", "pci_busmaster", "reset_cold", "publish_ring", "bmi_send"]:
    assert forbidden not in fn60, forbidden
print("C3.60: auditoria DRHD/include_all somente leitura integrada ao menu Rede")


# C3.61: preflight seguro VT-d sem acesso MMIO arbitrario.
ath61 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings61 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell61 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main61 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
start61 = ath61.index("pub fn qca6174_iommu_preflight_c361")
fn61 = ath61[start61:ath61.index("\n}", start61) + 2]
for token in ["reg_base", "include_all", "CAP=0x008", "ECAP=0x010", "GCMD=0x018", "GSTS=0x01c", "RTADDR=0x020", "FSTS=0x034", "wifi-qca6174-iommu-preflight-c361.txt", "LEITURA MMIO NÃO EXECUTADA"]:
    assert token in fn61, token
assert "WIFI_C361_IOMMU_PREFLIGHT" in settings61
assert "take_wifi_c361_iommu_preflight" in shell61 and "take_wifi_c361_iommu_preflight" in main61
for forbidden in ["pci_cfg_write", "pci_busmaster", "reset_cold", "publish_ring", "bmi_send", "sys::mmio_map(", "dma_alloc"]:
    assert forbidden not in fn61, forbidden
print("C3.61: preflight VT-d sem MMIO arbitrario integrado ao menu Rede")




# C3.62: leitura VT-d exclusivamente RO mediada pelo kernel e DMAR validada.
syscall62 = (ROOT / "kernel/src/syscall/mod.rs").read_text()
kernel62 = (ROOT / "kernel/src/runtime/mod.rs").read_text()
abi62 = (ROOT / "system/runtime/fer-rt/src/abi.rs").read_text()
sys62 = (ROOT / "system/runtime/fer-rt/src/sys.rs").read_text()
ath62 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
assert "SYS_VTD_READ" in syscall62 and "vtd_register_read" in syscall62
assert "bytes[..t.len as usize].iter().fold" in kernel62 and "map_kernel_ro_2m" in kernel62
vtd_fn62 = kernel62.split("fn vtd_register_read", 1)[1].split("fn wall_time", 1)[0]
assert "core::ptr::read_volatile" in vtd_fn62 and "write_volatile" not in vtd_fn62
assert "SYS_VTD_READ" in abi62 and "vtd_register_read" in sys62
assert "qca6174_iommu_registers_c362" in ath62
print("C3.62: leitura RO VT-d validada por DMAR integrada; sem escrita/ativacao DMA")


# C3.63: construção CPU-only de tabelas VT-d preliminares, sem publicar/ativar.
ath63 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings63 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell63 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main63 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
start63 = ath63.index("pub fn qca6174_iommu_tables_c363")
fn63 = ath63[start63:ath63.index("\n}", start63) + 2]
for token in ["SAGAW", "AW_48", "sys::dma_alloc(7)", "6 tabelas + prova", "root.add(BUS * 2)", "ctx.add(DEVFN * 2)", "pml4", "pdpt", "pt.add(1)", "RTADDR continua 0"]:
    assert token in fn63, token
for forbidden in ["pci_busmaster", "SYS_PCI_BUSMASTER", "GCMD.TE=1"]:
    assert forbidden not in fn63, forbidden
assert "WIFI_C363_IOMMU_TABLES" in settings63
assert "take_wifi_c363_iommu_tables" in shell63 and "take_wifi_c363_iommu_tables" in main63
print("C3.63: Root/Context e second-level tables preparadas em RAM; sem publicação ou ativação")



# C3.64: auditoria declarativa RMRR/scopes e sobreposicao com C3.63.
ath64 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings64 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell64 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main64 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
start64 = ath64.index("pub fn qca6174_iommu_audit_c364")
fn64 = ath64[start64:ath64.index("\n}", start64) + 2]
for token in ["scope_matches_target", "scope[0] == 2", "b.subordinate", "HOST_ADDRESS_WIDTH", "checksum", "RMRR_QCA6174", "RMRR_sobrepoe_C3.63", "QCA6174_C363_ALLOCATION", "GATE: BLOQUEADO"]:
    assert token in fn64, token
for forbidden in ["vtd_register_write", "pci_cfg_write", "pci_busmaster", "GCMD.TE=1", "SYS_VTD_WRITE"]:
    assert forbidden not in fn64, forbidden
assert "WIFI_C364_IOMMU_AUDIT" in settings64
assert "take_wifi_c364_iommu_audit" in shell64 and "take_wifi_c364_iommu_audit" in main64
print("C3.64: auditoria RMRR/scopes e sobreposicao com alocacao C3.63; somente leitura")


# C3.66: LIMIT RMRR inclusivo; sem alterar a politica de ativacao.
ath65 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings65 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell65 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main65 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
start65 = ath65.index("pub fn qca6174_iommu_rmrr_detail_c366")
fn65 = ath65[start65:ath65.index("\n}", start65) + 2]
for token in ["BASE={:#018x}", "LIMIT={:#018x}", "HOST_ADDRESS_WIDTH", "base_4K_inicio", "limit_4K_fim_inclusivo", "span_4K", "limit & 0xfff == 0xfff", "SCOPE#", "enum_id", "start_bus", "wifi-qca6174-iommu-rmrr-detail-c366.txt", "GATE: BLOQUEADO"]:
    assert token in fn65, token
assert "WIFI_C366_RMRR_DETAIL" in settings65
assert "take_wifi_c366_rmrr_detail" in shell65 and "take_wifi_c366_rmrr_detail" in main65
for forbidden in ["vtd_register_write", "pci_cfg_write", "pci_busmaster", "GCMD.TE=1", "SYS_VTD_WRITE", "dma_alloc", "publish_ring"]:
    assert forbidden not in fn65, forbidden
print("C3.66: LIMIT inclusivo e alinhamento por página RMRR integrado; somente leitura")

# C3.67: correlação de device-scopes RMRR com PCI, mantendo leitura estritamente RO.
ath67 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings67 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell67 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main67 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
start67 = ath67.index("pub fn qca6174_iommu_scope_correlation_c367")
fn67 = ath67[start67:ath67.index("\n}", start67) + 2]
for token in ["RMRR#", "PCI_ENDPOINT", "PCI_SUBHIERARCHY", "sys::pci_cfg", "NEGADO pela política PCI read-only", "scope_denied", "scopes_que_incluem_QCA6174", "wifi-qca6174-iommu-scope-correlation-c367.txt", "GATE: BLOQUEADO"]:
    assert token in fn67, token
assert "WIFI_C367_SCOPE_CORRELATION" in settings67
assert "take_wifi_c367_scope_correlation" in shell67 and "take_wifi_c367_scope_correlation" in main67
for forbidden in ["vtd_register_write", "pci_cfg_write", "pci_busmaster", "GCMD.TE=1", "SYS_VTD_WRITE", "dma_alloc", "publish_ring"]:
    assert forbidden not in fn67, forbidden
print("C3.67: correlação RMRR/PCI somente leitura integrada ao menu Rede")

# C3.68: auditoria de política RMRR/DMA, sem publicar ou ativar hardware.
ath68 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings68 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell68 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main68 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
start68 = ath68.index("pub fn qca6174_dma_policy_audit_c368")
fn68 = ath68[start68:ath68.index("\n}", start68) + 2]
for token in ["RMRR#", "LIMIT_inclusivo", "sys::pci_cfg", "QCA6174_C363_ALLOCATION", "rmrr_overlap", "reserved_contexts", "DRHD_include_all_segmento0", "contextos e mapeamentos de identidade", "wifi-qca6174-dma-policy-c368.txt", "GATE: BLOQUEADO"]:
    assert token in fn68, token
assert "WIFI_C368_DMA_POLICY" in settings68
assert "take_wifi_c368_dma_policy" in shell68 and "take_wifi_c368_dma_policy" in main68
for forbidden in ["vtd_register_write", "pci_cfg_write", "pci_busmaster", "GCMD.TE=1", "SYS_VTD_WRITE", "dma_alloc", "publish_ring"]:
    assert forbidden not in fn68, forbidden
print("C3.68: política RMRR/DMA somente leitura integrada ao menu Rede")

# C3.69: inventário PCI/plano de contextos IOMMU, estritamente somente leitura.
ath69 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings69 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell69 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main69 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
start69 = ath69.index("pub fn qca6174_iommu_context_plan_c369")
fn69 = ath69[start69:ath69.index("\n}", start69) + 2]
for token in ["sys::pci_enum", "sys::pci_cfg", "RMRR#", "include_all=true", "endpoints_RMRR", "wifi-qca6174-iommu-context-plan-c369.txt", "GATE: BLOQUEADO"]:
    assert token in fn69, token
assert "WIFI_C369_CONTEXT_PLAN" in settings69
assert "take_wifi_c369_context_plan" in shell69 and "take_wifi_c369_context_plan" in main69
for forbidden in ["vtd_register_write", "pci_cfg_write", "pci_busmaster", "GCMD.TE=1", "SYS_VTD_WRITE", "dma_alloc", "publish_ring"]:
    assert forbidden not in fn69, forbidden
print("C3.69: inventário PCI/plano de contextos IOMMU somente leitura integrado ao menu Rede")


# C3.70: classificar recusas de leitura PCI sem ampliar permissões.
ath70 = (ROOT / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
settings70 = (ROOT / "sdk/fer-core/src/shell/settings.rs").read_text()
shell70 = (ROOT / "sdk/fer-core/src/shell.rs").read_text()
main70 = (ROOT / "apps/shell/src/main.rs").read_text() + (ROOT / "system/drivers/network/wifi-diag/src/main.rs").read_text()
start70 = ath70.index("pub fn qca6174_pci_read_policy_audit_c370")
fn70 = ath70[start70:ath70.index("\n}", start70) + 2]
for token in ["sys::pci_enum", "sys::pci_cfg", "cmd == -13", "cmd == -19", "EACCES", "wifi-qca6174-pci-policy-audit-c370.txt", "GATE: BLOQUEADO"]:
    assert token in fn70, token
assert "WIFI_C370_PCI_POLICY_AUDIT" in settings70
assert "take_wifi_c370_pci_policy_audit" in shell70 and "take_wifi_c370_pci_policy_audit" in main70
for forbidden in ["pci_cfg_write", "pci_busmaster", "GCMD.TE=1", "SYS_VTD_WRITE", "dma_alloc", "publish_ring"]:
    assert forbidden not in fn70, forbidden
print("C3.70: recusas EACCES PCI classificadas como política; auditoria somente leitura integrada ao menu Rede")



# C3.71: inventário PCI global e auditoria de mapa Multiboot2, sem tocar no hardware.
root371 = Path(__file__).resolve().parents[2]
ath371 = (root371 / "system/drivers/network/wifi-diag/src/ath.rs").read_text()
shell371 = (root371 / "sdk/fer-core/src/shell.rs").read_text()
settings371 = (root371 / "sdk/fer-core/src/shell/settings.rs").read_text()
main371 = (root371 / "apps/shell/src/main.rs").read_text()
kmain371 = (root371 / "kernel/src/init/mod.rs").read_text()
start371 = ath371.index("pub fn qca6174_global_pci_audit_c371")
block371 = ath371[start371:]
for token in ["sys::pci_enum", "sys::pci_cfg", "EACCES_POLICY", "wifi-qca6174-global-pci-audit-c371.txt", "GATE: BLOQUEADO"]:
    assert token in block371, token
for forbidden in ["sys::pci_busmaster", "sys::mmio_map", "vtd_register_write", "firmware_load"]:
    assert forbidden not in block371, forbidden
assert "take_wifi_c371_global_pci_audit" in shell371 and "take_wifi_c371_global_pci_audit" in main371
assert "WIFI_C371_GLOBAL_PCI_AUDIT" in settings371 and "C3.71" in settings371
assert "[MMAP-C371]" in kmain371 and "mbinfo::mmap_entries" in kmain371
print("C3.71: inventário PCI global e auditoria Multiboot2 RO integrados; DMA permanece bloqueado")


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(C3ContractTests)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    sys.exit(0 if result.wasSuccessful() else 1)

