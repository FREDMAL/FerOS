# FerOS C3.196 — Video Pipeline Reliability

## Objetivo
Evitar que falhas transitórias de IPC/leitura deixem superfícies de saída presas e tornar a recuperação do VDBox conservadora.

## Alterações
- `media-svc::Link::send` agora retorna `bool`; ausência de cliente e falha após tentativas limitadas são reportadas ao chamador.
- `deliver` retorna o resultado da entrega. Se nem Presenter nem GUI aceitarem `K_FRAME`, o `media-svc` devolve a superfície com o mesmo índice e geração, evitando esgotar o pool.
- `ProxySrc::fetch` usa `recv_nowait` com prazo de 2 segundos, verifica mensagens de fechamento/abertura e não espera indefinidamente por `K_READ_DONE`.
- `gen9::reset_media` só solicita o reset do domínio de mídia depois de receber `READY_TO_RESET`; timeout cancela a solicitação e retorna falha.
- `HwAvc::decode` desfaz a referência recém-adicionada em erros de preparação do slot, bitstream grande ou submissão do lote.

## Limites e validação pendente
- O protocolo `K_READ/K_READ_DONE` continua identificando blocos pelo número do bloco; não foi alterado para incluir um ID de requisição, para preservar compatibilidade com a GUI da C3.195.
- O timeout de leitura é fixo em 2 segundos nesta etapa. Leituras USB muito lentas podem falhar explicitamente em vez de bloquear indefinidamente.
- A espera de fence do VDBox ainda é síncrona nesta etapa. A conversão para máquina de estados não bloqueante fica para uma etapa separada, pois exige reorganizar o loop de submissão e conclusão do decoder.
- Não foi possível executar `cargo check`/testes Rust neste ambiente porque `cargo` não está instalado. É obrigatório compilar e testar no ambiente de build do FerOS antes de instalar no Surface Go.

## Testes de contrato
- `scripts/test-c3196-video-reliability.py` verifica a presença das proteções e das rotas de rollback no código-fonte.
