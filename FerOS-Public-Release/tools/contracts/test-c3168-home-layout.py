#!/usr/bin/env python3
from pathlib import Path
root = Path(__file__).resolve().parents[2]
shell = (root / 'sdk/fer-core/src/shell.rs').read_text()
win = (root / 'sdk/fer-core/src/shell/win.rs').read_text()
checks = [
    ('grade da Home usa nove colunas em paisagem', 'if self.w > self.h { 9 }' in shell),
    ('grade mantém adaptação em retrato', 'clamp(3, 6)' in shell),
    ('ícones redimensionados para nove colunas', 'let s = (cw * 0.56).min(80.0 * self.u);' in shell),
    ('widget usa painel central com largura limitada', 'let panel_w = (w - 40.0 * u).min(640.0 * u);' in win),
    ('cabeçalho tem data dinâmica e previsão lateral', 'self.civil.date_long()' in win and '"Porto Velho"' in win and '"29°"' in win),
    ('seção de notificações tem ação Limpar', '"NOTIFICAÇÕES"' in win and '"Limpar"' in win),
    ('notificações reais são renderizadas', 'self.notices.iter().take(4)' in win and 'notice.title' in win and 'notice.body' in win),
    ('feed com ação Atualizar', '"FEED"' in win and '"Atualizar"' in win),
    ('feed contém cartão de imagem panorâmica', 'let photo = Rect::new' in win and 'Paint::VGrad' in win),
    ('indicador inferior do painel', 'let home = Rect::new(ox + w * 0.5 - 58.0 * u' in win),
    ('painel antigo de blocos widgets removido', 'Relógios mundiais' not in win and 'Pomodoro compacto' not in win),
]
for name, ok in checks:
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{sum(ok for _, ok in checks)}/{len(checks)} contratos')
raise SystemExit(0 if all(ok for _, ok in checks) else 1)
