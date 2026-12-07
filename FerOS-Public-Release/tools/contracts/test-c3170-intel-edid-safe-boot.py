#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
grub = (root / 'boot/x86_64/grub/grub.cfg').read_text()
boot = (root / 'boot/x86_64/src/boot.S').read_text()
panel = (root / 'system/drivers/display/gpucore/src/panel.rs').read_text()
gpu = (root / 'apps/shell/src/gpu.rs').read_text()
checks = [
    ('GRUB restaura modo explicito conhecido, sem gfxmode auto', 'set gfxmode=1800x1200x32,1920x1280x32,1024x768x32' in grub and 'gfxmode=auto' not in grub),
    ('GRUB preserva modo de framebuffer', 'set gfxpayload=keep' in grub),
    ('cabecalho Multiboot2 restaura fallback estavel 1024x768x32', '.long 1024                    /* fallback seguro' in boot and '.long 768' in boot),
    ('EDID valida cabecalho e checksum', 'EDID: cabecalho invalido' in panel and 'EDID: checksum invalido' in panel),
    ('EDID extrai DTD preferido, pixel clock e refresh', 'pub fn parse_edid_base' in panel and 'refresh_millihz' in panel),
    ('EDID e lido por I2C-over-AUX em oito blocos', 'pub fn read_edid' in panel and 'for chunk in 0..8usize' in panel and 'let cmd = if chunk == 7 { 0x10 } else { 0x50 }' in panel),
    ('driver Intel registra EDID e nao troca modo', 'gpucore::panel::read_edid' in gpu and 'mantendo modo GOP/GRUB sem alteracoes' in gpu and 'native_apply' not in gpu[gpu.find('pub fn probe'):]),
    ('teste EDID Surface Go 1800x1200 incluido', 'edid_parser_reads_surface_go_1800x1200' in panel),
]
for name, ok in checks:
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(ok for _, ok in checks)}/{len(checks)} contratos')
raise SystemExit(0 if all(ok for _, ok in checks) else 1)
