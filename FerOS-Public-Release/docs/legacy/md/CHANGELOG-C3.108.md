# C3.108 — vídeo 1080p mais leve

## O problema
- No Surface Go, um vídeo 1080p deixava a volta do laço em 42–59 ms (17–24 quadros/s). A linha "Atualização" do
  Monitor marcava 28–45 ms, quase tudo decodificação.
- Com o vídeo tocando, aparecia "O sistema está pesado: feche um app para abrir outro".

## O que pesava
- **Todo quadro era decodificado**, mesmo atrasado: B-frames que o relógio já tinha passado eram decodificados e
  jogados fora.
- **Conversão de cores** pixel a pixel, com verificação de limite em cada leitura (10,7 ms por quadro no host).
- **Três passadas extras de 7 MB por quadro:** o buffer era apagado antes de converter, copiado (`clone`) para o
  shell, e o shell ainda alocava e preenchia outra tela (`Canvas::new`) antes de trocar os pixels.
- O vídeo entrava na conta de "sistema pesado", embora ele use de propósito o tempo livre de cada volta.

## A correção
- **H.264:** quadros com `nal_ref_idc = 0` (ninguém os usa de referência) cujo tempo já passou não são
  decodificados. Num 1080p com B-frames, isso foi 87 de 180 quadros quando atrasado. Os quadros mostrados continuam
  idênticos aos do ffmpeg (teste).
- **Muito atrasado** (mais de 1 s por 4 voltas): salta para o quadro-chave que já devia estar na tela, sem parar o som.
- **Cores com SSE2**, 8 pixels por vez, com os mesmos inteiros da fórmula (teste compara com a fórmula direta):
  4,4 ms em vez de 10,7 ms no host.
- **Sem cópias:** o quadro é convertido nos pixels do quadro anterior, que o shell devolve (`Shell::video_buffer`,
  `Canvas::from_px`).
- **Monitor:** linha nova "Vídeo (decodificar + cores)", e a "Atualização" mostra só rede e animação. O vídeo não
  conta mais para "sistema pesado".
- No host, um quadro 1080p ia de ~23 ms (decodificar + cores + cópias) para ~14 ms, ou ~10 ms atrasado.

## Testes
- `mp3core`: `to_rgb_matches_the_formula`, `late_frames_nobody_references_are_skipped_without_damaging_the_rest`
  (`vid_main` e `vid_high`, CRC de cada quadro mostrado contra o ffmpeg), `far_behind_jumps_to_the_next_keyframe`
  (H.264 e AV1); benchmark `speed_1080p`.
- `fer-core`: o shell devolve os pixels do quadro anterior, e o vídeo não bloqueia abrir apps.
- `scripts/test-c3108-video-leve.py` (contratos, também no `make`).

## Para testar
Toque o mesmo vídeo 1080p e abra o Monitor:
- "Vídeo" deve ficar bem abaixo dos 45 ms de antes;
- os quadros por segundo devem subir;
- a mensagem de "sistema pesado" não deve aparecer só por causa do vídeo.

O registro mostra `[fer] video: … saltou para o quadro-chave` quando o salto acontece.


## C3.112 — Gaveta recolhe após 2 minutos
- Corrigido o temporizador de auto-recolhimento; prazo agora é 120 segundos reais.
- Contagem baseada no delta de tempo efetivo, sem depender de janelas minimizadas.


## C3.113 — Gaveta recolhe após 20 segundos
- Prazo alterado de 120 para 20 segundos.
- Teste unitário atualizado para 20 segundos reais.


## C3.114 — Pipeline de vídeo cooperativo
- Um passo de amostra por ciclo gráfico; telemetria codec/passo/RGB separada.
- Diagnóstico documenta Quick Sync ainda não integrado; decoder por software continua ativo.
