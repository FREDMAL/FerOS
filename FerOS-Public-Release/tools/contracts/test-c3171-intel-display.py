#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
root=Path(__file__).resolve().parents[2]
main=(root/'kernel/src/init/mod.rs').read_text()
kernel=(root/'kernel/src/runtime/mod.rs').read_text()
drv=(root/'kernel/src/platform/intel_display.rs').read_text()
checks={
 'modulo Intel incluído somente no bare metal (e nos testes)':'#[cfg(any(target_os = "none", test))]\npub mod intel_display;' in (Path(__file__).resolve().parents[2] / "kernel/src/platform/mod.rs").read_text(),
 'sonda chamada após captura do framebuffer':'runtime::set_framebuffer(fb);' in main and 'runtime::intel_display_probe();' in main,
 'identificação PCI 8086:591E':'0x8086, 0x591E' in kernel,
 'sonda PCI sem escrita de configuração':'pub fn intel_display_probe()' in kernel and 'cfg_write' not in kernel[kernel.index('pub fn intel_display_probe()'):kernel.index('// ------------------------------------------------------- driver de disco',kernel.index('pub fn intel_display_probe()'))],
 'BARs apenas lidas':'BAR0={:#010x}' in kernel and 'cfg_read(bdf, 0x10)' in kernel,
 'parser EDID com cabeçalho':'data[..8] != [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]' in drv,
 'parser valida checksum':'EdidError::Checksum' in drv,
 'extrai DTD e taxa de atualização':'refresh_millihz' in drv and 'pixel_clock_khz' in drv,
 'nenhum modeset prematuro':'DPLL' in drv and 'AUX/eDP ainda nao inicializados' in kernel,
}
for name,ok in checks.items(): print(('PASS' if ok else 'FAIL')+' '+name)
print(f'{sum(checks.values())}/{len(checks)}')
raise SystemExit(0 if all(checks.values()) else 1)
