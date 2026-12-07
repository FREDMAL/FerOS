#!/usr/bin/env python3
"""Contrato estático: restauração dos métodos-base do Shell após integração de superfícies."""
from pathlib import Path
p = Path(__file__).resolve().parents[2] / "sdk/fer-core/src/shell.rs"
s = p.read_text(encoding="utf-8")
required = [
    "fn say(", "fn sound(", "fn set_volume(", "fn volume_tick(",
    "fn key(", "fn draw_wall(", "fn draw_vol_hud(", "fn filtered(",
    "fn cell(", "fn icon_rect(", "fn icon_sprite(", "fn request_display(",
    "fn set_wallpaper(", "fn draw_external_app_surface(",
]
missing = [name for name in required if name not in s]
assert not missing, f"métodos ausentes: {missing}"
assert s.count("fn draw_external_app_surface(") == 1
assert "self.draw_external_app_surface();" in s
print(f"PASS {len(required)}/{len(required)} métodos-base e compositor presentes")
