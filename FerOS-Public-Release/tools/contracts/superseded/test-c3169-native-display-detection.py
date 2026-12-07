#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
grub = (root / 'boot/x86_64/grub/grub.cfg').read_text()
boot = (root / 'boot/x86_64/src/boot.S').read_text()
main = (root / 'kernel/src/init/mod.rs').read_text()
gui = (root / 'apps/shell/src/main.rs').read_text()
settings = (root / 'sdk/fer-core/src/shell/settings.rs').read_text()
checks = [
    ('GRUB tenta primeiro o modo preferido do firmware', 'set gfxmode=auto,1800x1200x32,1920x1280x32,1024x768x32' in grub),
    ('GRUB preserva o modo escolhido ate o kernel', 'set gfxpayload=keep' in grub),
    ('cabecalho Multiboot2 nao força 1024x768', '.long 0                       /* largura 0 = sem preferencia */' in boot and '.long 0                       /* altura 0 = sem preferencia */' in boot),
    ('kernel registra dimensoes reais recebidas no framebuffer', '[FB] {}x{}x{} pitch=' in main),
    ('GUI usa dimensoes recebidas do framebuffer como painel fisico', 'DisplayEnv { panel: (w, h)' in gui),
    ('Configuracoes exibem dimensoes recebidas, sem inventar EDID', 'lv.phys.0, lv.phys.1' in settings),
    ('fallback explicito continua disponivel se o firmware nao oferecer nativo', '1024x768x32' in grub),
]
for name, ok in checks:
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(ok for _, ok in checks)}/{len(checks)} contratos')
raise SystemExit(0 if all(ok for _, ok in checks) else 1)
