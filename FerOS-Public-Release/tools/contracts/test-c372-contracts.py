#!/usr/bin/env python3
from pathlib import Path
import unittest
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
ROOT = Path(__file__).resolve().parents[2]
class C372Contracts(unittest.TestCase):
    def read(self, p): return (ROOT / p).read_text()
    def test_kernel_snapshot_is_bounded_and_atomic(self):
        s = self.read('kernel/src/boot/bootmap.rs')
        self.assertIn('MAX_ENTRIES: usize = 64', s)
        self.assertIn('AtomicUsize', s)
        self.assertIn('mmap_entries', s)
    def test_syscalls_are_read_only_and_capability_gated(self):
        s = self.read('kernel/src/syscall/mod.rs')
        self.assertIn('SYS_BOOT_MMAP_COUNT: u64 = 44', s)
        self.assertIn('SYS_BOOT_MMAP_ENTRY: u64 = 45', s)
        self.assertIn('c.caps & CAP_BOOTMAP == 0', s)
        self.assertIn('CAP_BOOTMAP: u32 = 1 << 9', s)
        self.assertIn('c.user.check(args[1], 24, true)', s)
        self.assertIn('crate::boot::bootmap::get(index)', s)
    def test_userland_abi_and_monitor_integration(self):
        abi = self.read('system/runtime/fer-rt/src/abi.rs')
        sys = self.read('system/runtime/fer-rt/src/sys.rs')
        gui = self.read('apps/shell/src/main.rs')
        perf = self.read('sdk/fer-core/src/shell/perf.rs')
        self.assertIn('SYS_BOOT_MMAP_COUNT: u64 = 44', abi)
        self.assertIn('boot_mmap_entry', sys)
        self.assertIn('mapa-memoria-boot.txt', gui)
        self.assertIn('boot_map: boot_map.clone()', gui)
        self.assertIn('Mapa de memória do boot (Multiboot2)', perf)
        # C3.72: o Root Manager grafico delega as capabilities 959 ao Fer. Desde a C3.165 ele soma
        # APP_SURFACE (1024) e passa 1983; o contrato e que nenhum bit de 959 se perca.
        import re
        user = self.read('kernel/src/syscall/user.S')
        rm = user[user.index('uprog_rm_gui:'):user.index('.global uprog_rm\n')]
        caps = int(re.search(r'mov \$(\d+), %esi', rm).group(1))
        self.assertEqual(caps & 959, 959, f'Root Manager grafico perdeu capabilities: {caps}')
    def test_no_dma_activation_added(self):
        s = self.read('docs/legacy/md/ETAPA-C3.72-MONITOR-MAPA-MEMORIA-BOOT.md')
        self.assertIn('Não publica Root/Context tables', s)
        self.assertIn('não ativa IOMMU, bus-master, CE, firmware ou DMA', s)
if __name__ == '__main__': unittest.main(verbosity=2)
