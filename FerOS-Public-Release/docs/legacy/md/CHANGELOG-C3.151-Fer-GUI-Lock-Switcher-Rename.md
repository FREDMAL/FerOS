# C3.151 — Fer GUI: retomada após bloqueio, seletor persistente e renomeação

## Comportamento da tela de bloqueio

- Ao bloquear com uma janela ativa, o shell guarda o ID da janela e a aba de origem.
- As janelas são recolhidas sob a tela de bloqueio, mas não são fechadas nem recriadas.
- Ao desbloquear, a janela que estava em primeiro plano é restaurada e recebe novamente o foco.
- O estado interno do aplicativo permanece no objeto `Shell`; a retomada não reinicializa o estado do app.
- O caminho de tela apagada também preserva o identificador de retomada, mesmo quando as animações das janelas são recolhidas imediatamente.

## Seletor de aplicativos abertos

- Ativar um cartão do seletor não força mais a aba central de aplicativos.
- A janela escolhida aparece em primeiro plano, enquanto a aba de aplicativos abertos permanece como contexto por trás dela.
- Ao minimizar a janela escolhida, o usuário retorna diretamente ao seletor de aplicativos abertos.
- O deslocamento vertical do seletor é preservado.

## Renomeação

- A pasta antiga do núcleo gráfico foi renomeada para `userland/fer-core`.
- A pasta antiga do executável gráfico foi renomeada para `userland/fer-gui`.
- Os nomes dos pacotes Cargo agora são `fer-core` e `fer-gui`; a crate Rust é `fer_core`.
- Workspace, `Cargo.lock`, scripts de build, testes, mensagens de diagnóstico e documentação ativa foram atualizados.
- Não restam diretórios ou referências textuais ao nome anterior no projeto.

## Testes estáticos

- `scripts/test-c3151-fer-shell-brand-lock-switcher.py`: 11/11.
- `scripts/test-c3150-vfs-worker.py`: 21/21.
- `scripts/test-c3-contracts.py`: 60/60.
- `scripts/validate-c3-build-inputs.py`: 15/15.

A compilação Rust, a geração da ISO e o boot QEMU não foram executados neste ambiente, pois `cargo` e `rustc` não estão disponíveis. A confirmação final dos novos nomes de pacote e dos testes Rust de retomada depende de executar `make iso` e `make test-userland` no ambiente Fedora do projeto.
