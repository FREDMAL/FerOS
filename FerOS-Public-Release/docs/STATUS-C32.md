# C32 — estilo FerStyle

Configurações ganhou a página **Estilo** (logo depois de Papel de parede) com duas prévias lado a lado, cada uma
desenhada no próprio estilo: **Fer (padrão)**, o visual de sempre, e **FerStyle**, do espécime de design "FERSTYLE".
Tocar numa prévia (ou Esquerda/Direita pelo teclado) troca o sistema inteiro na hora; a escolha fica nas
preferências e volta no próximo boot. O Fer continua o padrão: com ele, cada quadro sai idêntico ao da C31 (os
quadros de referência só mudaram nas Configurações, que têm a página nova na lista).

## O que o FerStyle muda

| | Fer (padrão) | FerStyle |
|---|---|---|
| Paleta | cinza-azulado, azul #2F8CFF | preto e cinzas neutros (#000, #4A4A4A, #8A8A8A, #CFCFCF, #FFF) e cores vivas: azul #007AFF, vermelho #FF3B30, rosa #FF2D55, roxo #9C27B0, amarelo #FFCC00 (+ verde #34C759 e laranja #FF9500) |
| Fonte | FerUi (Open Sans) | FerStyle Sans (Ubuntu ajustada: 4 % mais estreita, espaçamento mais justo), Light/Regular/Medium/Bold |
| Cantos | os de sempre | 35 % mais redondos (botões viram pílulas, ícones quase "squircle", raio ~R20 nos ícones grandes) |
| Ícones | gradiente MeeGo | ladrilhos com gradiente vivo por app, brilho no topo e borda clara (Terminal escuro com borda violeta, Arquivos amarelo, Navegador azul, Config. cinza, Música vermelho, Monitor roxo, Câmera arco-íris) |
| Chaves | azul ligada / contorno desligada | azul ligada e **vermelha desligada**, com brilho |
| Controles deslizantes | trilho azul, botão branco | trilho em gradiente e botão branco **com brilho** (azul no brilho, vermelho-alaranjado no volume, roxo no vídeo) |
| Janela | seta e X | botões redondos (cinza volta, vermelho fecha) e **faixa de arco-íris** embaixo do cabeçalho |
| Busca | contorno azul | contorno azul com brilho |

Páginas da web, fotos, vídeos e capas **não** mudam: são conteúdo.

## Como funciona

- `fer-core::theme`: o estilo do processo (`get`/`set`), a paleta `theme::fs`, o mapa de cores `theme::map`
  (cinzas viram neutros e mais perto do preto; cores vivas vão ao tom mais próximo da paleta, mantendo o brilho, então
  gradientes e sombras continuam) e o raio dos cantos.
- `gfx::Canvas`: com o FerStyle ativo, toda primitiva (retângulo, círculo, linha, arco, polígono, brilho, texto,
  preenchimento) passa a cor pelo mapa e o raio pela regra do estilo. `Canvas::raw` desliga isso para conteúdo.
- `gfx::Fonts`: `Light/Regular/Semi/Bold` vão para os arquivos da FerStyle Sans; `Fonts::raw` mantém a FerUi.
  A linha de base continua a da FerUi, então o texto fica no mesmo lugar nos dois estilos.
- `shell/stylekit.rs`: os controles próprios (chave, controle deslizante, botões da janela, arco-íris).
  `icons::draw_icon` desenha os ladrilhos do FerStyle; a barra lateral das Configurações também.
- O navegador desenha a página com `raw` (cores, cantos e fontes do site intactos).
- Persistência: `/config/preferencias.cfg` ganhou `estilo=fer|ferstyle` (arquivo antigo sem a chave = Fer).
- Apps em processo próprio (Navegador, Arquivos, Imagens, Vídeos): a interface manda `webproto::EV_STYLE` ao abrir o
  app e sempre que o estilo muda (`AppRemote::tick`); o app troca o estilo e redesenha tudo.

## Fonte

A Segoe UI não pode ser distribuída. A FerStyle Sans é a Ubuntu (licença UFL 1.0, renomeada como a licença pede)
com proporções puxadas para perto da Segoe UI. Não há glifos da Open Sans misturados (as licenças não combinam).
Gerador: `tools/generators/make-ferstyle-font.py`; licença em `sdk/fer-core/assets/LICENSE-FerStyleSans-UFL.txt`.

## Testes

- `fer-core`: `theme::tests::c32_mapa_de_cores`, `prefs` (ida e volta com `estilo`),
  `settings::tests::c32_pagina_estilo_troca_pelo_toque_e_pelo_teclado`, `tests/ferstyle.rs` (16 quadros em
  1024×768 com o FerStyle; voltar ao Fer devolve o quadro idêntico), `tests/snapshots.rs` (quadro novo
  `14e_settings_estilo`; o resto do Fer igual).
- QEMU: `tools/qemu/test-ferstyle.py` — página Estilo, Direita escolhe o FerStyle, a tela muda (arco-íris embaixo
  do cabeçalho, fundos neutros), gravação nas preferências, o Arquivos (processo próprio) recebe e desenha no estilo,
  Esquerda volta ao Fer e grava.
- Contrato: `tools/contracts/test-c32-ferstyle.py`.

## Limites

- Não testado no Surface Go (só QEMU e no host).
- O mapa de cores cobre tudo o que é desenhado pelo `Canvas`; algum detalhe de um app pode ficar num tom próximo,
  e não no tom exato do espécime, quando a cor original está entre dois tons da paleta.
- A tela de boot (antes da interface ler as preferências) continua no visual do Fer.
