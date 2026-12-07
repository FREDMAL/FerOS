#!/usr/bin/env python3
from pathlib import Path
import unittest
ROOT = Path(__file__).resolve().parents[2]
class C373Contracts(unittest.TestCase):
    def read(self, p): return (ROOT / p).read_text()
    def test_audit_checks_half_open_intervals_and_bad_records(self):
        s = self.read('sdk/fer-core/src/shell/perf.rs')
        for token in ['checked_add', 'zero_length', 'address_overflow', 'unknown_type', 'unsorted', 'overlaps', 'a.base < b_end && b.base < a_end', 'is_clean']:
            self.assertIn(token, s)
    def test_audit_is_exported_and_reported(self):
        shell = self.read('sdk/fer-core/src/shell.rs')
        gui = self.read('apps/shell/src/main.rs')
        self.assertIn('BootMapAudit', shell)
        self.assertIn('BootMapAudit::analyze(&boot_map)', gui)
        self.assertTrue('AUDITORIA_C373' in gui or 'AUDITORIA_C374' in gui)
        self.assertIn('SOBREPOSICAO', gui)
    def test_dma_and_iommu_stay_disabled_by_this_stage(self):
        doc = self.read('docs/legacy/md/ETAPA-C3.73-AUDITORIA-MAPA-MEMORIA.md')
        for token in ['somente leitura', 'não ativa IOMMU', 'não habilita bus-master', 'não inicia DMA']:
            self.assertIn(token, doc)
if __name__ == '__main__': unittest.main(verbosity=2)
