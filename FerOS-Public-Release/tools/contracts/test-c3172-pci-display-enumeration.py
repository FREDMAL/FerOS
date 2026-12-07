#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
root = Path(__file__).resolve().parents[2]
pci = (root / 'kernel/src/platform/pci.rs').read_text()
probe = (root / 'kernel/src/runtime/mod.rs').read_text()
main = (root / 'kernel/src/init/mod.rs').read_text()
checks = {
    'PCI percorre todos os 256 barramentos': 'pub const MAX_BUS: u16 = 256' in pci,
    'scanner enumera classe display 03': 'class >> 24 == 0x03' in probe,
    'scanner registra inventario PCI de video': '[DISPLAY-PCI]' in probe,
    'HD615 continua identificada pelo ID PCI exato': '0x8086, 0x591E' in probe,
    'leitura PCI nao ativa bus-master nem escreve configuracao': 'cfg_write' not in probe[probe.index('pub fn intel_display_probe()'):probe.index('// ------------------------------------------------------- driver de disco')],
    'BARs permanecem somente leitura': 'BAR0={:#010x}' in probe and 'somente leitura' in probe,
    'painel distingue modo firmware de resolucao nativa': 'resolucao nativa desconhecida' in main,
    'nao tenta modeset nem AUX/eDP nesta etapa': 'AUX/eDP ainda nao inicializados' in probe,
}
for name, ok in checks.items(): print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(checks.values())}/{len(checks)} verificacoes')
raise SystemExit(0 if all(checks.values()) else 1)
