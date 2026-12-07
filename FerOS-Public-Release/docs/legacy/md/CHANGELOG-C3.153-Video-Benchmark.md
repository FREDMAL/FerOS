# FerOS C3.153 — Video Benchmark

## Objetivo
Instrumentar o FerMedia para localizar gargalos reais na reprodução, sem alterar a seleção de codec nem a política de fallback.

## Métricas coletadas por vídeo
- Tempo acumulado e quantidade de chamadas de decodificação por software, incluindo leitura de origem via proxy.
- Tempo acumulado e quantidade de quadros empacotados de I420.
- Tempo acumulado de leitura/submissão de amostras ao decodificador Intel por hardware.
- Tempo acumulado de flush de cache + detile/conversão NV12 da superfície da GPU para a saída linear.
- Tempo bloqueado esperando fence da GPU.
- Quadros ocultos ou descartados por estarem atrasados, contados quando a superfície é efetivamente retirada da fila.
- FPS efetivo total do vídeo.

## Saída
Ao final de cada vídeo, o `media-svc` imprime linhas `[fermedia-bench]` no log serial/console. Os tempos usam `sys::time_ms()` e são aproximados em resolução de milissegundos. As janelas de CPU incluem I/O proxy; as janelas de GPU submit também incluem leitura da amostra. Portanto, são métricas de estágio, não uma decomposição perfeita de CPU versus armazenamento.

## Interpretação
- CPU decode+leitura alto: gargalo no decodificador de software ou na entrega de dados.
- CPU pack I420 alto: gargalo de conversão/cópia na saída de software.
- GPU submit+leitura alto: custo de preparar/submeter amostras ou ler dados; comparar com GPU wait.
- GPU detile/copia alto: custo de mover a imagem tiled para o buffer linear.
- GPU fence wait alto: GPU não está concluindo trabalho rápido o suficiente ou o polling está bloqueando.
- FPS efetivo abaixo de 30/60: comparar as médias com os orçamentos aproximados de 33/16 ms por quadro.

## Limitações desta etapa
- Não mede ainda o tempo de apresentação final da GUI/compositor nem a sincronização do áudio.
- Relógio de milissegundos não captura bem operações muito curtas; várias amostras podem aparecer como 0 ms.
- A conclusão das métricas só é impressa quando o vídeo chega ao fim.
- Não altera nem promete aceleração de hardware adicional.

## Próxima etapa
Usar logs reais do Surface Go para escolher o gargalo dominante antes da C3.154 (aceleração Intel / pipeline de hardware).


## C3.153.2 — correção de compilação do relatório
- `StreamInfo` não contém FPS nominal; removida a leitura inválida de `v.info.fps`.
- O cabeçalho do benchmark agora informa `nominal_fps=unknown` em vez de inventar um valor.
- O FPS efetivo medido continua sendo calculado e impresso por `BenchStats::report`.
- Removida a atribuição final não utilizada na macro de medição `lap!` do `fer-gui`, eliminando o warning `unused_assignments` mostrado no build.
