from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
pci = (ROOT / 'kernel/src/platform/pci.rs').read_text()
syscall = (ROOT / 'kernel/src/syscall/mod.rs').read_text()
nxrt = (ROOT / 'system/runtime/fer-rt/src/sys.rs').read_text()
ath = (ROOT / 'system/drivers/network/wifi-diag/src/ath.rs').read_text()
settings = (ROOT / 'sdk/fer-core/src/shell/settings.rs').read_text()
main = (ROOT / 'apps/shell/src/main.rs').read_text() + (ROOT / 'system/drivers/network/wifi-diag/src/main.rs').read_text()  # C3.186: os diagnosticos rodam no wifi-diag
start = ath.index('pub fn qca6174_pci_command_audit_c391')
fn = ath[start:ath.index('/// C3.89 — planejamento seco', start)]
checks = {
    'kernel audit helper confirms BDF presence': 'if id_of(c, bdf).is_none() { return Err(ENODEV); }' in pci,
    'kernel audit helper reads fixed COMMAND offset only': 'c.cfg_read(bdf, 0x04) as u16' in pci,
    'dedicated syscall number is registered in kernel and Ring 3 ABI': 'SYS_PCI_COMMAND_AUDIT: u64 = 49' in syscall and 'SYS_PCI_COMMAND_AUDIT: u64 = 49' in (ROOT / 'system/runtime/fer-rt/src/abi.rs').read_text(),
    'dedicated syscall requires CAP_PCI through sys_pci gate': 'if c.caps & CAP_PCI == 0' in syscall,
    'syscall is dispatched through CAP_PCI path and has no caller-supplied offset': 'SYS_PCI_COMMAND_AUDIT | SYS_ACPI_LIST' in syscall and 'SYS_PCI_COMMAND_AUDIT => {' in syscall and 'audit_command(c.dev, bdf)' in syscall,
    'nxrt exposes narrow audit wrapper': 'pci_command_audit(bdf: u16)' in nxrt and 'SYS_PCI_COMMAND_AUDIT' in nxrt,
    'GUI enumerates PCI identities and reads dedicated COMMAND': 'sys::pci_enum(i)' in fn and 'sys::pci_command_audit(b)' in fn,
    'GUI reports bus-master active/off/unknown': 'bm_on' in fn and 'bm_off' in fn and 'bm_unknown' in fn,
    'GUI preserves devices already bus-master active': 'BUS_MASTER_ATIVO_PRESERVAR:' in fn,
    'QCA6174 must remain bus-master off for read gate': 'qca_found && qca_off' in fn,
    'no PCI writes, allocation, CE, firmware, or DMA in audit': 'sem BAR/MMIO, escrita PCI' in fn and 'dma_alloc' not in fn and 'write_volatile' not in fn,
    'report path is stable': '/downloads/wifi-qca6174-pci-command-audit-c391.txt' in fn,
    'settings action now exposes C3.94 capability decoder': 'decodificar capacidades VT-d (C3.94)' in settings,
    'main dispatches C3.94 decoder': 'qca6174_dmar_capability_decode_c394' in main,
    'kernel test covers allowed and unlisted devices': 'pci_command_audit_reads_only_fixed_command_for_unlisted_present_devices' in syscall,
}
for label, ok in checks.items():
    print(('OK' if ok else 'FAIL') + ' - ' + label)
assert all(checks.values())
print(f'RESULT: {len(checks)}/{len(checks)} checks passed')
