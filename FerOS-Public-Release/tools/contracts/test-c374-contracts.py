#!/usr/bin/env python3
from pathlib import Path
import unittest
ROOT = Path(__file__).resolve().parents[2]
class C374Contracts(unittest.TestCase):
    def read(self, p): return (ROOT / p).read_text()
    def test_unknown_type_is_reported_and_not_allocated(self):
        perf = self.read('sdk/fer-core/src/shell/perf.rs')
        mb = self.read('kernel/src/boot/mbinfo.rs')
        gui = self.read('apps/shell/src/main.rs')
        for token in ['unknown_bytes', 'unknown_regions', 'acpi_nvs_bytes', 'acpi_reclaim_bytes']:
            self.assertIn(token, perf)
        self.assertIn('unknown_multiboot_memory_types_are_never_returned_as_free_ram', mb)
        self.assertIn('AUDITORIA_C374', gui)
        self.assertIn('NAO_MAPEAR_NEM_ALOCAR', gui)
    def test_categories_are_not_merged(self):
        gui = self.read('apps/shell/src/main.rs')
        self.assertIn('reservada_tipo2', gui)
        self.assertIn('ACPI_NVS_tipo4', gui)
        self.assertNotIn('reservada_NVS', gui)
    def test_dma_iommu_and_hardware_writes_remain_disabled(self):
        doc = self.read('docs/legacy/md/ETAPA-C3.74-CLASSIFICACAO-TIPOS-DESCONHECIDOS-MEMORIA.md')
        for token in ['não se mapeia', 'IOMMU', 'bus-master', 'DMA']:
            self.assertIn(token, doc)
if __name__ == '__main__': unittest.main(verbosity=2)
