# C3.121 — Framebuffer linear + plano de vídeo (caminho gráfico eficiente)

O framebuffer linear continua sendo a base universal: sempre há imagem. Esta etapa acrescenta um **plano de vídeo**:
o quadro YUV do decodificador vai **direto** para o retângulo dele no framebuffer, e a interface só é redesenhada
quando ela muda.

## Antes × agora, por quadro de vídeo

| Antes | Agora (plano ativo) |
|---|---|
| YUV → RGB num buffer de até 7 MB | — |
| `video_update` marcava a tela suja a cada volta: **interface inteira redesenhada** (papel de parede, janela, página) | Interface só é redesenhada quando o segundo mostrado muda (relógio/barra) |
| Quadro RGB copiado para o canvas do shell | — |
| Hash de todas as linhas do canvas + cópia das linhas do vídeo, com reordenação de cor/brilho se preciso | — |
| No modo escalonado: o framebuffer **inteiro** reescrito | — |
| | **Uma passada**: escala + BT.601 + brilho + ordem de cor do framebuffer, escrita com 128 bits só no retângulo do vídeo |

Medição no host (tela 1200×800, vídeo 1920×1080 exibido a 1061×597): **3,44 → 1,40 ms por quadro (≈2,5×)**, sem contar os
redesenhos da interface entre um quadro e outro, que deixaram de existir. No Surface Go a memória de vídeo é bem mais lenta
que a RAM do host, o que tende a ampliar a diferença. Medir com a linha `[fer] video C3.121: ...` na serial.

## Como funciona

1. **Superfície YUV** (`mp3core::yuvplane`): `YuvView` empresta os planos do decodificador sem copiar. Aceita **I420**
   (o que H.264/VP8/VP9/AV1 entregam) e **NV12** (o que os planos de exibição Intel leem), com stride próprio.
   `blit_to_fb` escreve num retângulo do framebuffer.
2. **Buraco verificado** (shell): com o plano disponível, o player (navegador e app Vídeos) pinta o retângulo do vídeo com
   uma cor-chave (`PLANE_KEY`). No fim do `render`, depois de **tudo** desenhado, o shell confere se o retângulo
   continua inteiro com a chave. Se qualquer coisa pintou por cima (configurações rápidas, menu, cursor, toast, sombra,
   animação de janela, tela de bloqueio), o plano é recusado naquele quadro.
3. **Recuo para RGB sem piscar**: plano recusado → o shell pede o quadro atual em RGB, a GUI converte o último YUV e
   chama `render` de novo **antes** de apresentar. O plano é tentado outra vez depois de 0,5 s.
4. **Apresentadores sabem do buraco**: `RowPresenter::present_hole` e `display::present_scaled_hole` não escrevem no
   retângulo do plano, então reapresentar a interface não apaga o vídeo. `display::map_rect` leva o retângulo do canvas
   para o framebuffer no modo escalonado (arredondando para dentro: o plano e o buraco batem sem fresta).
5. **Só no canvas principal 1:1**: o buraco só vale quando a janela está parada (`direct`). Em animação de janela ou
   nas miniaturas do seletor, o vídeo vai em RGB, como antes.

O caminho antigo continua intacto quando o plano não está disponível (tela girada) ou é recusado.

## Plano de hardware (Intel HD 615) — preflight, sem escrever

`gpucore::overlay_preflight` lê o plano 2 do pipe A (controle, superfície, DDB normal e NV12, watermark nível 0,
escaladores 1 e 2) e lista o que falta para um plano NV12 por hardware. O resultado vai para
`/downloads/gpu-diagnostico.txt`. **Nada é escrito**. Ligar esse plano exige redistribuir a DDB do pipe A, calcular
watermarks e talvez usar um escalador — isso é uma etapa própria, com escrita, conferência e volta, e precisa partir
dos valores reais que este diagnóstico vai mostrar no aparelho.

## Validação feita aqui

- `mp3core`: 5 testes novos. O principal mostra que a passada única é **idêntica** a RGB + cópia em 3 tamanhos, 3
  retângulos (com ampliação e redução), 2 ordens de cor e com brilho. Os outros cobrem NV12 = I420, stride largo,
  recorte e recusa de quadro incompleto. 69 passam no total.
- `fer-core`: testes do buraco no apresentador por linhas e no escalonado, `map_rect`, a máquina de estados do
  plano (ativo → coberto → RGB → volta → sem capacidade). Um teste de ponta a ponta mostra que o framebuffer do
  caminho novo é **idêntico pixel a pixel** ao do caminho antigo (2 formatos, com e sem brilho).
- As 37 telas de referência visual dão os mesmos hashes da C3.120.
- As mesmas 3 falhas antigas continuam (música/janelas/snapshot `02_lock_dragging`); nenhuma nova.
- `gpucore` 17 testes, `fer-gui` compila sem aviso novo, `scripts/test-c3121-video-plane.py` (18 contratos)
  ligado em `make test-c3-contracts`, todos os contratos anteriores passam.
- **Não validado aqui**: build bare-metal e execução no Surface Go.

## Limitações

- Tela girada: sem plano (o vídeo vai em RGB pelo canvas).
- No modo escalonado, o vídeo é escalado uma vez só, direto do quadro original para o tamanho físico, por vizinho mais
  próximo. Antes, o RGB no tamanho interno era escalado de novo junto com a interface, com bilinear se "suave". Fica mais
  nítido, mas pode serrilhar um pouco em reduções grandes.
- Antes do primeiro quadro decodificado, a área do vídeo aparece preta em vez do texto "Abrindo o vídeo…".
- Na passagem para RGB (algo cobre o vídeo), aquele quadro custa dois `render`. Depois, o recuo de 0,5 s evita repetir isso.
