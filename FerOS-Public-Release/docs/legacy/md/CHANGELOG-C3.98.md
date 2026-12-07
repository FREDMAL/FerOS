# C3.98 — teclado na tela pela barra da janela

- Resultado da C3.97.2 no Surface Go: **Wi-Fi conectado** (handshake WPA2 completo, DHCP).
- Ícone de teclado no cabeçalho de toda janela, à esquerda do X. Tocar abre um teclado acoplado na parte de baixo
  (as mesmas fileiras do teclado da senha do Wi-Fi: letras, números, ?123 com símbolos, Maiúsc, espaço, Apagar, Enter, Ocultar).
  Tocar de novo, ou em "Ocultar", fecha.
- Cada tecla vira o mesmo evento do teclado físico, então digita em tudo que já aceitava teclado: endereço/busca do
  navegador, busca da home, janela de senha do Wi-Fi etc.
- A faixa de baixo (gesto de minimizar a janela) continua livre; o teclado some quando nenhum app está em primeiro plano e
  não aparece por cima da janela de senha do Wi-Fi (que tem o próprio teclado).
- Teste novo `osk::tests::header_icon_opens_a_docked_keyboard_that_types_into_the_browser`; quadro `18b_navegador_teclado`
  no teste visual (os demais quadros com janela mudaram por causa do ícone).
