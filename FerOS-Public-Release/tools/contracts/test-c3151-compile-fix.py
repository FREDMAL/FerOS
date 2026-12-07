#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
win = (root / 'sdk/fer-core/src/shell/win.rs').read_text()
shell = (root / 'sdk/fer-core/src/shell.rs').read_text()
settings = (root / 'sdk/fer-core/src/shell/settings.rs').read_text()
checks = {
    'Live inicializado sem campos inexistentes w/h': 'settings::Live { brightness: self.qs.brightness, cfg: self.disp_cfg,' in win and 'w: self.w, h: self.h' not in win,  # C19.1: sem `rot`/`phys` (nunca lidos)
    'Live declara o conjunto de campos usado pela GUI': all(x in settings for x in ['brightness:', 'cfg:', 'env:', 'wall:', 'lock:', 'notices:', 'volume:']) and 'video_hw:' not in settings,  # C16: sem o cartão de vídeo
    'pointer_cancel trata todas as variantes Drag': all(x in shell[shell.index('pub fn pointer_cancel'):shell.index('pub fn button_state')] for x in ['Drag::Lock', 'Drag::Top', 'Drag::Qs', 'Drag::Grid', 'Drag::Pane', 'Drag::Cards', 'Drag::AppEdge', 'Drag::Slider', 'Drag::VolSlider', 'Drag::PowerTap', 'Drag::AppBtn', 'Drag::AppBody', 'Drag::AppSlider', 'Drag::AppSettingsScroll', 'Drag::AppVol']),
    'cancelamento da grade restaura a rolagem inicial': 'Drag::Grid { s0, .. } => { self.scroll_to(s0); }' in shell,
    'cancelamento do seletor restaura a rolagem inicial': 'self.win.sw_scroll = s0.clamp(0.0, self.win.sw_max);' in shell,
    'cancelamento do gesto de app evita minimizar acidentalmente': 'if let Some(i) = self.win_fg_index() { self.win.wins[i].t.target = 1.0; }' in shell,
}
for name, ok in checks.items():
    print(f"[{'OK' if ok else 'ERRO'}] {name}")
print(f"Resultado: {sum(checks.values())}/{len(checks)}")
raise SystemExit(0 if all(checks.values()) else 1)
