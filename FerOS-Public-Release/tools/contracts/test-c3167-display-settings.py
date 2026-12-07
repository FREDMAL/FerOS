#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
settings = (root / 'sdk/fer-core/src/shell/settings.rs').read_text()
feel = (root / 'sdk/fer-core/src/shell/feel.rs').read_text()
checks = [
    # C16: menu reorganizado (Tela ao lado de Papel de parede; Bluetooth em Dispositivos); continua sem página Resolução
    ('menu separado Resolução removido', '"Rede e Internet", "Tela", "Papel de parede", "Som"' in settings and '"Resolução", "Som"' not in settings),
    ('submenu Tela concentra brilho/resolução/qualidade', 'Item { kind: Kind::Brightness' in settings and 'Item { kind: Kind::Resolution' in settings and 'Item { kind: Kind::Quality, title: "Qualidade gráfica"' in settings),
    ('resolução automática usa a configuração padrão do display', 'Hit::Res => { self.request_display(DisplayCfg::default()); }' in settings),  # C19.1: Hit::Res sem campo (nunca lido)
    ('proporção é derivada do painel físico', 'panel_ratio(lv.env.panel)' in settings and 'fn panel_ratio(panel: (usize, usize))' in settings),
    ('qualidade tem somente Baixo/Médio/Alto', '["Baixo", "Médio", "Alto"][i]' in settings and '[Some(false), None, Some(true)][i]' in settings),
    ('sem seletor de proporção manual', 'Kind::Aspect' not in settings and 'Hit::Asp' not in settings),
    # C15: painel físico (DisplayEnv::panel), não a resolução interna do shell
    ('resolução física é mostrada', 'Resolução do display:' in settings and 'lv.env.panel.0, lv.env.panel.1' in settings),
    ('taxa de atualização não é inventada quando driver não informa', 'Taxa de atualização: não informada pelo firmware' in settings),
    ('índice da página Som vem da constante', 's.settings.page = settings::SOUND_PAGE;' in feel and 'SOUND_PAGE: usize = 3' in settings),
    ('páginas de privacidade e papel de parede atualizadas', 'PRIVACY_PAGE: usize = 5' in settings and 'WALL_PAGE: usize = 2' in settings),
    # C16: os cartões ocultos da C3.167 saíram de vez (sem ação órfã nem encanamento na GUI)
    ('cartões ocultos removidos', all(x not in settings for x in ['VIDEO_HW', 'NATIVE_RES', 'LOCK_GOTO', 'settings_card_action'])),
]
for name, ok in checks:
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(ok for _, ok in checks)}/{len(checks)} contratos')
raise SystemExit(0 if all(ok for _, ok in checks) else 1)
