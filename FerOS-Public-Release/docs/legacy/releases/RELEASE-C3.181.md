# FerOS C3.181 — controle completo no player de vídeo

Base: C3.180 (vídeo 1080p pela GPU, sem travadas e em sincronia no Surface Go).

## O que muda no app Vídeos
- **Arrastar a barra de progresso**: encoste o dedo na barra e arraste para trás ou para frente. Som e imagem pausam
  enquanto o dedo anda, a barra segue o dedo na hora e um balão acima dela mostra o tempo do ponto. A imagem acompanha:
  primeiro aparece o quadro-chave mais próximo e, com o dedo parado, ela chega ao quadro exato. Ao soltar, o vídeo pula
  para o ponto exato e volta a tocar se estava tocando (pausado continua pausado). Soltar no fim conta como fim (tocar
  recomeça do início). Um toque simples na barra continua pulando para o ponto.
- **Botões de voltar 10 s e avançar 10 s** ao lado do botão de tocar: anterior · −10 · tocar · +10 · próximo.
- **Teclado**: ← e → pulam 10 s, espaço (ou Enter) pausa e toca, Esc volta para a biblioteca.
- **Pausado, a imagem acompanha os pulos**: antes, pular com o vídeo pausado (vídeo pela GPU) deixava o quadro antigo na
  tela até tocar de novo.

## Como funciona
- `K_SEEK` ganhou um byte de modo: **prévia** (motor recomeça no quadro-chave antes do ponto e entrega a partir dele) ou
  **exato** (só a partir do ponto, como antes). Motor antigo lê só o instante e faz o pulo exato.
- O shell manda no máximo uma prévia a cada 0,12 s, e só quando o dedo andou um quadro ou mais; quando o dedo para, a
  última posição sai sozinha.
- Com o vídeo parado (pausa, arraste, fim), a GUI usa `video_still()`: mostra o quadro do instante parado e manda esse
  relógio parado ao motor, que entrega na hora. Parado, o vídeo não declara fim nem salta para alcançar o som.
- O primeiro quadro depois de um pulo nunca é descartado como atrasado no motor da GPU. Quadros que já estavam a
  caminho antes do pulo, mais de 1,5 s à frente do novo ponto, são devolvidos sem aparecer (contados em
  `video-diag.txt`). `fermedia-diag.txt` mostra quantos pulos e prévias o motor recebeu.

## Validação
- Testes de host novos: arraste tocando e pausado, soltar no fim, pulos de 10 s (inclusive depois de o som acabar),
  arraste de verdade pela barra do app com os botões e as teclas, prévia no quadro-chave do decodificador por software
  (H.264, VP9, AV1, quadro a quadro conferido) e o formato do `K_SEEK`.
- fermedia, gpucore, mediakit, mp3core e o teste de ponta a ponta do vídeo passam; fer-core com as mesmas 12 falhas
  antigas; `cargo check` da GUI e do media-svc; contrato C3.181 11/11 (C3.124 ajustado à nova assinatura de `show_next`).
- Não validado no Surface Go. O ponto a observar é a prévia pela GPU: se a imagem demorar a acompanhar o dedo, o
  `fermedia-diag.txt` mostra os pulos.
- O player do navegador continua só com toque na barra (o arraste é do app Vídeos).
