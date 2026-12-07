# C3.124 — Navegador leve: layout em fatias e vídeo desacoplado da interface

Antes, o layout da página (texto + Flexbox) era refeito **inteiro dentro de um quadro**: uma página de 1,4 MB levava
62 ms no host, e muito mais no Surface Go, sem ler o toque. E o vídeo tinha um único "próximo quadro": se a decodificação
atrasasse ou fosse adiada, a imagem parava na hora.

## Layout da página em fatias

- O layout anda **bloco a bloco**, com orçamento de 2500 palavras medidas por quadro (`LAYOUT_SLICE_WORK`). Entre uma
  fatia e outra a GUI lê o toque, toca o som e desenha.
- **Só linhas finais aparecem**: um contêiner flex que continua no próximo bloco espera na `tail` e só vai para a tela
  com o Flexbox já aplicado ao contêiner inteiro. Nada "pula" na tela.
- **Página nova** aparece de cima para baixo conforme o layout cresce.
- **Layout refeito** (largura nova, imagens que chegaram): o novo é feito **por trás**, enquanto o antigo, completo,
  continua na tela, e troca quando termina. A tela nunca mostra layout pela metade.
- **Mesmo resultado**: o layout em fatias é idêntico ao de uma vez. O teste usa orçamentos de 1, 7, 60 e 100 000 numa
  página com contêineres flex, e confere também que cada linha mostrada já é final.
- Páginas comuns cabem numa fatia: aparecem no mesmo quadro de antes (as 37 telas de referência não mudaram).
- **Página de 1,4 MB / 20 mil linhas**: o layout leva 68 quadros e o mais lento custa **2 ms** no host. Antes era tudo
  num quadro só.
- Junto com a C3.123: imagens que chegam juntas pedem um único layout, no máximo a cada 150 ms. A **pintura** já
  desenhava só as linhas visíveis (busca binária na primeira e para ao passar do fim).

## Vídeo desacoplado: a interface só compõe o que está pronto

- **Fila de quadros prontos** (`mp3core::video::ReadyQueue`, teto fixo `READY_MAX = 3`). A decodificação adianta um
  quadro por volta quando há espaço na fila. A exibição só escolhe, entre os prontos, o do instante atual; os que
  passaram da hora voltam ao decodificador (pool fixo da C3.122).
- **Quando a decodificação é adiada** (o pacer da C3.123 enquanto o dedo arrasta), o quadro da hora **continua saindo da
  fila**: até ~100 ms de folga a 30 q/s, o mesmo teto do adiamento. O vídeo não para durante gestos curtos.
- **Caminho do vídeo:** decodificador → fila de prontos → plano de vídeo direto no framebuffer (C3.121). O navegador e o
  shell só desenham o buraco do plano ou, se algo cobre o vídeo, o último quadro já pronto. Nenhum deles espera
  decodificação.
- **Memória:** a fila e o último quadro mostrado entram na checagem de memória ao abrir o vídeo, com teto fixo.
- **Serial:** `[fer] video C3.124: fila de prontos com N quadro(s) adiantado(s) em media`. Fila perto de 0 com o
  dedo parado = o processador não acompanha aquele vídeo.

## O que ainda roda de uma vez (próximo passo)

- O **parse do HTML** (`netcore::html::parse`) ainda roda inteiro na chegada da página. Na de 1,4 MB é o grosso do
  primeiro quadro (~40 ms no host). O caminho natural é levar o parse para o `net-svc`, que é outro processo e desde a
  C3.123 é preemptado. Para isso o `Doc` precisa de um formato de transporte entre processos.

## Validação feita aqui

- `fer-core`: layout em fatias idêntico ao de uma vez; página grande aparecendo de cima para baixo em vários
  quadros; layout novo por trás do antigo. O teste antigo da página enorme agora desenha até o layout terminar, e mede o
  quadro mais lento. As 37 telas de referência dão os mesmos hashes da versão original.
- `mp3core`: fila de prontos (mostra o mais novo vencido, devolve os atrasados, ordena quadros B, teto fixo).
- Só as mesmas falhas antigas (música/janelas/snapshot `02_lock_dragging`; `netcore css_box_model`, da C3.116).
- `fer-gui` compila sem aviso novo. `scripts/test-c3124-navegador.py` (11 contratos) ligado em
  `make test-c3-contracts`; todos os anteriores passam.
- **Para medir no Surface Go:** abrir uma página longa com Flexbox e, em seguida, um vídeo 1080p. Comparar
  `/downloads/responsividade.txt` (C3.123) e as linhas `video C3.114/C3.121/C3.124` da serial: latência do toque,
  quadros pulados, folga da fila.
