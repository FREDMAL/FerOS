#!/usr/bin/env python3
"""C27.4 — contratos estaticos do boot no Surface Go (nao substituem o aparelho nem `make test-surface`)."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
init, smp, exc, ser, tela, st = (rd("kernel/src/" + p) for p in ("init/mod.rs", "arch/x86_64/smp_hw.rs", "runtime/exceptions.rs", "platform/serial.rs", "platform/tela.rs", "diag/selftest.rs"))
cpu, run, grp, grub, load = rd("kernel/src/arch/x86_64/cpu.rs"), rd("kernel/src/runtime/mod.rs"), rd("kernel/src/runtime/group.rs"), rd("boot/x86_64/grub/grub.cfg"), rd("boot/uefi-loader/src/efi.rs")
checks = {
    "so uma falha critica nos autotestes segura a interface": "if ok == total || force_gui || (critical == 0 && !strict)" in init and 'name.starts_with("paging:")' in st,
    "nenhum grupo de autoteste fica sem prazo": "GROUP_LIMIT_MS.store(5_000," in st and "GROUP_LIMIT_MS.store(0," in st and "if now_ms() >= limit_at {" in grp,
    "a ISO sobe pela entrada sem autotestes": "\nset default=1\n" in grub and grub.index("autotestes + interface grafica") < grub.index("boot rapido, sem autotestes"),
    "o relogio e medido pelo timer do ACPI antes do PIT": smp.index("calibrate_pm(port, mask))") < smp.index("got = calibrate_pit()"),
    "PIT mudo: o TSC assume mesmo sem se dizer invariante": "let force = force || !pit_alive();" in smp and 'has("fer.tickless=0") && pit {' in run,
    "o disparo unico e conferido antes de o boot depender dele": "smp_hw::verify_tickless()" in run,
    "o que o firmware deixou ligado na APIC e nos IOAPICs e limpo": smp.count("clear_firmware_state()") >= 3 and "quiet_ioapics(&tbl[..n])" in rd("kernel/src/runtime/platform.rs"),
    "todo vetor tem porta na IDT; sem dono nao derruba o kernel": "for v in 33..256usize" in cpu and "{ stray(v); return f as *mut TrapFrame; }" in exc,
    "serial ausente ou presa nao segura o kernel": "if !present() { return; }" in ser and "let mut left = 20_000u32;" in ser,
    "parada do kernel aparece na tela": all(t in init for t in ('tela::fatal("PANICO NO KERNEL")', 'tela::fatal("AUTOTESTE CRITICO FALHOU")')) and 'tela::fatal("EXCECAO NO KERNEL")' in exc,
    "cada etapa do boot e escrita na tela": all(f"tela::stage({n}, " in init for n in (1, 2, 3, 4, 5, 7)) and "stage_detail(6, " in st and "pub const STAGES: u32 = 7;" in tela,
    "modulos acima de 1 GiB valem": "kernel_space::map_modules(info)" in init and "(1 << 30)" not in init and "Some((4u64 << 30) - 1)" in load,
    "trampolim do carregador em pagina de codigo": "let stub = code_page()?;" in load,
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
