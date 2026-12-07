# C3.103 — sem monitor no bloqueio, apps limitados pela carga, papéis de parede enxutos e vídeo H.264

## Tela de bloqueio sem o monitor do sistema
- O painel "MONITOR DO SISTEMA" (memória, toque, rede, eventos…) não aparece mais na tela de bloqueio, e a GUI não monta
  mais essas linhas a cada quadro.
- Os diagnósticos continuam nos arquivos de `/downloads` e no app Monitor.

## Apps abertos: limite pela carga do sistema, não fixo
- O teto fixo de 6 janelas (o "7º app" não abria) saiu.
- **Quando um app novo pode abrir:** o sistema decide pelo que o laço principal mede a cada 500 ms (`Shell::win_room`):
  - **memória:** precisa sobrar no heap a reserva de 8 MiB para o app novo, mais uma folga de 1/16 do total;
  - **processador:** se cada volta já gasta mais de 45 ms de trabalho (abaixo de ~22 quadros/s) com 2 ou mais apps,
    recusa;
  - **teto de segurança:** 24 janelas, o que o seletor mostra.
- **Quando recusa:** reabrir um app que já está aberto continua sempre permitido. Um app novo recusado mostra o motivo
  ("Pouca memória livre…", "O sistema está pesado…"), e nenhum app existente é fechado.
- **Seletor "Aplicativos abertos":** mostra a carga ("memória 41% · processador ok · cabem mais 6") e uma faixa de aviso
  quando está no limite. Com muitos apps, os cartões encolhem para caber.

## Papéis de parede: só os predefinidos
- As 30 fotos embutidas (2 MB de JPEG em `assets/wp` e `assets/tn`, e `wallpaper_data.rs`) foram **excluídas do
  sistema**; o binário da GUI ficou menor.
- A página Papel de parede tem os 10 predefinidos e o cartão **"Escolher uma foto"**, que abre o Arquivos. Lá, abra uma
  imagem e toque em "Usar como papel de parede" no app Imagens.
- Uma escolha antiga salva com uma das fotos removidas volta ao padrão.

## Vídeo decodificado sem a placa de vídeo — primeira etapa: H.264 em MP4
- **Decodificador:** crate `rusty_h264-decoder` 0.17.2 (BSD-2-Clause, Rust puro, sem `std`). Cobre Baseline, Main e
  quase todo o High: CAVLC e CABAC, B-frames, transformada 8×8, deblocking e múltiplas referências. Ela é declarada
  bit-exata contra o decodificador da Cisco e pixel-exata contra o ffmpeg.
- **Leitor de MP4, do Fer (`mp3core/src/mp4.rs`, `video.rs`):**
  - faixa `avc1`/`avc3` com `avcC` (SPS/PPS), tempos de decodificação e de exibição (`stts`/`ctts`), quadros-chave
    (`stss`) e lista de edição;
  - MP4 fragmentado;
  - montagem Annex-B, reordenação dos B-frames pelo tempo de exibição, seek pelo quadro-chave anterior;
  - conversão BT.601 já no tamanho da tela.
- **Player no navegador:**
  - um link ou endereço `.mp4`/`.m4v`/`.mov` abre o player na aba: imagem ajustada à página, tocar/pausar (botão ou toque
    na imagem), barra para pular e tempo;
  - o **som** (AAC do mesmo arquivo) toca pelo player de música, e o relógio do vídeo segue o dele: imagem e som
    juntos;
  - sair da página, trocar de aba ou fechar o navegador fecha o vídeo e para o som;
  - `<video>` com MP4 vira "[Vídeo: nome — assistir]".
- **Arquivos:** abrir um `.mp4` (também do pendrive) abre esse player.
- **Decodificação na GUI (`fer-gui/src/video.rs`):** no máximo ~30 ms por volta, para a tela continuar
  respondendo. Se atrasar, converte só o último quadro. Vídeos de até 32 MiB, porque o som abre uma segunda cópia.
- **Downloads maiores:** o teto passou de 4 para **24 MiB**. Com o NextFS em disco a gravação ainda para nos 4 MiB dele, e
  disco cheio também marca o arquivo como cortado em vez de falhar.
- **Verificação:**
  - quatro vídeos gerados pelo libx264 (Main com B-frames e áudio, com o `moov` no fim; High com CABAC, 8×8 e recorte
    352×200; Baseline; fragmentado): **todos os quadros têm o mesmo CRC-32 dos quadros que o ffmpeg decodifica**;
  - seek no quadro certo;
  - teste de ponta a ponta (`tests/video_e2e.rs`): link no navegador → pedido → decodificação real → relógio do som →
    quadros na tela. O relógio gravado no próprio vídeo bate com o do som.
- **Velocidade** nesta máquina de testes (Xeon de 2,1 GHz), decodificação mais conversão para 640×480:

  | Resolução | Quadros por segundo |
  |---|---|
  | 240p | ~507 |
  | 360p | ~356 |
  | 720p | ~195 |

  No Surface Go, deve ficar de 3 a 4 vezes abaixo.
- **Limites:**
  - ainda não tocam: WebM/VP8/VP9, AV1 e HEVC (próximas etapas);
  - a escala da imagem é por vizinho mais próximo;
  - o vídeo é lido inteiro para a RAM (não é streaming).

## Testes
- **Contagens:**

  | Pacote | Resultado |
  |---|---|
  | `mp3core` | 55 testes passam |
  | `netcore` | 38 passam |
  | `fer-core` | as 2 falhas antigas continuam as mesmas; teste de ponta a ponta do vídeo passa |
  | `athcore` | 78 passam |
  | `hdacore` | 27 passam |
  | Contratos C3 | OK (o do limite de janelas foi atualizado para a regra nova) |

- **Testes novos:**
  - limite de apps por memória e processador;
  - página de papéis de parede;
  - player de vídeo: abrir, pausar, pular, sair da página, abrir pelo Arquivos, relógio próprio sem áudio;
  - vídeo H.264 exato contra o ffmpeg.
- `fer-gui` e `net-svc` compilam para o alvo do Fer.
- Testado só no host, ainda não no Surface Go.
