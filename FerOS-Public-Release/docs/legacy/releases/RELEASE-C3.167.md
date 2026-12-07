# FerOS C3.166 — múltiplas janelas `.fer`

Base: C3.165.4, validada pelo usuário no Fedora e no Surface.

Esta etapa evolui a janela externa única para até quatro janelas de aplicativos independentes, identificadas por PID. Inclui composição em cascata, hit-test de janela superior, foco por toque/novo quadro, captura do ponteiro até a soltura e remoção individual ao fechar um aplicativo.

## Testes executados neste pacote

- `test-c3166-multiple-app-windows.py`: 14/14
- `test-c3164-app-window.py`: 14/14
- `test-c3165-fer-demo.py`: 13/13
- `test-c31654-tree-capability-probe.py`: 7/7
- `test-c316x-shell-restore.py`: 14/14

A suíte ampla `make test-c3-contracts` foi iniciada, mas excedeu o limite de execução desta sessão durante `test-c3129-smp.py`; portanto, não é declarada como concluída.

## Validação pendente

O ambiente de preparação não possui `cargo`, `rustc` ou `rustfmt`. Esta entrega não foi compilada, não gerou ISO e não foi executada em QEMU nem em hardware nesta sessão. A compilação e o teste no Surface devem ser feitos no Fedora do usuário.

## C3.167 — Configurações de display automático

- A entrada separada **Resolução** foi removida da barra lateral.
- Brilho, resolução automática e qualidade gráfica agora ficam juntos em **Configurações → Tela**.
- A resolução permanece em **Automática** e usa o tamanho/proporção do painel físico informado pelo driver.
- Qualidade gráfica: **Baixo**, **Médio** e **Alto**.
- A página mostra a resolução física do display. A taxa de atualização aparece como não informada enquanto o driver não fornecer esse dado.
- Removidos os seletores manuais de proporção e de resoluções predefinidas da interface.

Validação estática: `python3 scripts/test-c3167-display-settings.py`.
