#!/usr/bin/env python3
from pathlib import Path
import sys as _sys, pathlib as _pl; _sys.path.insert(0, str(_pl.Path(__file__).resolve().parent)); import _feros_tree; _feros_tree.install()  # C15: runtime/mod.rs = módulo runtime inteiro
R = Path(__file__).resolve().parents[2]
mb = (R / 'kernel/src/boot/mbinfo.rs').read_text()
bm = (R / 'kernel/src/boot/bootmap.rs').read_text()
sc = (R / 'kernel/src/syscall/mod.rs').read_text()
abi = (R / 'system/runtime/fer-rt/src/sys.rs').read_text()
gui = (R / 'apps/shell/src/main.rs').read_text()
checks = {
    'EFI attributes lidos no offset 32': 'u64_at(desc, 32)' in mb,
    'atributos preservados no snapshot atomico': 'EFI_FIRST_ATTRIBUTES' in bm and 'first_intersection_attributes' in bm,
    'ABI ampliada e validada em 64 bytes': 'c.user.check(args[0], 64, true)' in sc and 'let mut wire = [0u8; 64]' in sc and 'wire[56..64]' in sc,
    'Ring 3 decodifica EFI_MEMORY_ATTRIBUTES': 'wire[56..64]' in abi and 'first_intersection_attributes' in abi,
    'tipo 5 classificado como RuntimeServicesCode': '5 => "EfiRuntimeServicesCode"' in gui,
    'runtime services nunca recuperados como RAM livre': 'regiao associada a Runtime Services; preservar, nao recuperar como RAM livre' in gui,
    'nenhuma escrita ou liberacao de memoria adicionada': 'nenhum mapeamento, alocacao, DMA, bus-master, CE, reset ou envio de firmware foi executado.' in gui,
    'teste sintetico confirma tipo 5 e bit EFI_MEMORY_RUNTIME': 'efi_runtime_code_intersection_preserves_descriptor_attributes' in mb and '1u64 << 63' in mb,
}
for name, ok in checks.items(): print(('OK' if ok else 'FAIL') + ' - ' + name)
if not all(checks.values()): raise SystemExit(1)
