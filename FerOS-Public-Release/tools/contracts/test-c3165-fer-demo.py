#!/usr/bin/env python3
from pathlib import Path
import tomllib
ROOT = Path(__file__).resolve().parents[2]
ws = tomllib.loads((ROOT / 'Cargo.toml').read_text())
app_toml = tomllib.loads((ROOT / 'apps/demo/Cargo.toml').read_text())
app = (ROOT / 'apps/demo/src/main.rs').read_text()
build = (ROOT / 'tools/build/build-userland.sh').read_text()
gui = (ROOT / 'apps/shell/src/main.rs').read_text()
proto = (ROOT / 'system/runtime/fer-rt/src/app_protocol.rs').read_text()
doc = (ROOT / 'docs/legacy/C3.165-APP-DEMO.md').read_text()
checks = [
    ('crate fer-demo no workspace userland', 'apps/demo' in ws['workspace']['members'] and app_toml['package']['name'] == 'fer-demo'),
    ('binario Ring 3 usa fer-rt (legado nxrt) rt', 'fer-rt = { path = "../../system/runtime/fer-rt", features = ["rt"] }' in (ROOT/'apps/demo/Cargo.toml').read_text() and 'fer_rt::entry!(main)' in app),
    ('reserva superficie 640x400', 'app_surface_alloc(W, H)' in app and 'const W: u32 = 640' in app and 'const H: u32 = 400' in app),
    ('envia HELLO e titulo via IPC', 'KIND_HELLO' in app and 'KIND_TITLE' in app and 'FerOS - App Demo' in app),
    ('publica superficie e apresenta quadro', 'publish_surface(pixels as u64, W, H)' in app and 'present_surface()' in app),
    ('desenha pixels diretamente no buffer', 'write_volatile(color)' in app and 'fn draw(' in app),
    ('botao de contador recebe toque', 'AppInput::Pointer' in app and 'clicks = clicks.saturating_add(1)' in app),
    ('teclado Enter incrementa contador', 'code == 0x1C || code == 0x39' in app and 'keyboard_count = keyboard_count.saturating_add(1)' in app),
    ('Escape e botao pedem fechamento ao pai sem corrida de saida', 'code == 0x01' in app and 'KIND_CLOSE_REQUEST' in app and 'fn request_close() -> !' in app and 'loop { sys::sleep_ms(1000); }' in app),
    ('launcher autoriza envio ao endpoint do shell', 'fer_rt::app_protocol::TO_PARENT' in gui),
    ('build compila e empacota .fer demo', '-p fer-demo' in build and 'build/apps/fer-demo.fer' in build),
    ('gera manifesto para catalogo', 'build/apps/fer-demo.fer.manifest' in build and 'name=FerOS App Demo' in build),
    ('documenta instalacao e teste', 'copie' in doc.lower() and '/apps' in doc and 'esc' in doc.lower()),
]
for name, ok in checks:
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(ok for _, ok in checks)}/{len(checks)} contratos')
raise SystemExit(0 if all(ok for _, ok in checks) else 1)
