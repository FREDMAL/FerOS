# Arquitetura BeOS-inspired do FerOS — C3.138

## Objetivo

Definir a arquitetura-alvo de multitarefa e multimídia do FerOS sem confundir
namespaces arquiteturais com recursos já implementados. A referência é o modelo
de Team/Thread, Ports, Semaphores e Areas do BeOS/Haiku.

## Estado real da base de origem

- O scheduler existente é round-robin, quantum padrão de 20 ticks e tabela
  compartilhada; há estado IRQ por CPU e preempção por timer na fronteira de
  retorno ao kernel.
- O código de processo já contém suporte a threads (C3.134), com entradas
  próprias no scheduler e recursos/contextos por thread.
- O IPC existente é uma fila limitada por endpoint, com mensagens de payload
  limitado; `receive` retorna `None` quando vazia. Não é ainda uma API completa
  de Ports bloqueantes/Semaphores.
- Existe memória compartilhada (`Ke/shm.rs`), mas o conceito completo de Area,
  clone/map/protect e ciclo de vida multi-Team não foi estabelecido nesta etapa.
- `userland/fermedia` e `userland/media-svc` fornecem infraestrutura de vídeo,
  superfícies e decodificação. A árvore de origem não comprova um serviço de
  áudio de baixa latência nem sincronização A/V completa.

## Regras de desempenho

1. Thread é a unidade escalonável; Team é o contêiner de recursos.
2. Filas por CPU e balanceamento devem reduzir contenção global, mas só após
   definir ownership, migração e sincronização de estado.
3. Áudio com deadlines curtos recebe política temporal controlada; não se deve
   simplesmente elevar todos os decoders a prioridade máxima.
4. GUI/input precisam de latência previsível, sem starvation de áudio ou I/O.
5. Decodificação e codecs ficam em Ring 3; Ring 0 fornece memória, DMA,
   sincronização, relógios e interfaces de dispositivos.
6. A/V usa timestamps monotônicos e clock mestre explícito; áudio normalmente
   governa a apresentação de vídeo, com descarte limitado de frames atrasados.
7. Zero-copy é uma otimização condicionada a ownership, alinhamento, cache
   coherency, pinning e fencing; não é promessa universal.

## Fora do escopo C3.138

Não implementa novo scheduler, nova ABI de syscall, novos Ports/Semaphores,
Areas completas, driver de áudio, pipeline de sincronização A/V ou codecs.
Esta etapa estabelece namespaces, contratos, documentação e verificações
estáticas para preparar essas mudanças sem duplicar subsistemas.
