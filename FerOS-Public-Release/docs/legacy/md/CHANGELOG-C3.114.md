# C3.114 — Pipeline de vídeo cooperativo e telemetria

## Implementado
- `VideoStream::next_frame_step`: processa no máximo uma amostra por chamada e entrega no máximo um quadro pronto.
- O player faz um passo por volta do laço gráfico; evita decodificar vários quadros de referência em uma única chamada.
- A fila interna fica limitada pelo reorder depth do codec (H.264: 4 quadros de reordenação + a amostra corrente); a GUI mantém no máximo um quadro pendente.
- Mantida a política de descarte de amostras H.264 não-referência atrasadas e o salto para quadro-chave quando muito atrasado.
- Reutilização do buffer RGB, workspace e buffer YUV do decoder mantida.
- Telemetria agora separa tempo dentro do codec, tempo total do passo (inclui leitura/demux) e conversão RGB.
- O diagnóstico da GPU informa que a HD 615 foi identificada, mas Quick Sync/MFX ainda não está integrado.

## Limitações arquiteturais
- O userland atual declara explicitamente uma única thread; `corocore` é cooperativo e não cria paralelismo de CPU.
- O passo cooperativo reduz rajadas de trabalho por ciclo, mas um único decode H.264 ainda é síncrono e pode exceder o orçamento de um quadro.
- A aceleração Intel Quick Sync exige backend MFX, buffers NV12, submissão de comandos e sincronização/gestão de superfícies; não foi ativada nem simulada.
- A conversão RGB continua na GUI, mas usa workspace e buffer persistentes; não foi adicionada cópia intermediária.

## Testes
- ZIP e estrutura do código validados.
- Não foi possível executar `cargo check/test`: este ambiente não possui `cargo` nem `rustc`.
- Exige compilação e medição no Surface Go antes de afirmar ganho de FPS.
