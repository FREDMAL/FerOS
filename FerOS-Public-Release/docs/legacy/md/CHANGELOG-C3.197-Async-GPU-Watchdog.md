# FerOS C3.197 — Watchdog assíncrono de GPU

## Objetivo
Remover a espera síncrona de até 500 ms pela fence do VDBox no caminho principal do `media-svc`, sem perder a capacidade de detectar travamento e migrar o vídeo para o decodificador por software.

## Alterações
- Cada `InFlight` registra `submitted_ms`, o instante em que o lote foi submetido.
- O loop consulta `Vcs::done` de forma não bloqueante e compara a idade da fence com `GPU_FENCE_TIMEOUT_MS` (500 ms).
- Ao exceder o prazo, o watchdog registra a fence e sua idade, sinaliza erro de GPU e usa o caminho existente `fall_to_cpu`, que tenta reinicializar apenas o domínio de mídia antes de continuar por software.
- O watchdog continua executando mesmo quando não há superfície de saída livre, desde que existam quadros GPU em voo.
- As estatísticas de espera passam a representar o tempo acumulado observado pelo watchdog, não uma espera bloqueante.

## Limites e riscos conhecidos
- A submissão ainda pode aguardar a reutilização de um slot interno do anel em `Vcs::prepare_slot`; esta etapa remove a espera síncrona do monitoramento do quadro em voo, mas não converte todo o driver VDBox em uma máquina de estados.
- O caminho de seek/flush ainda drena quadros com `Vcs::wait` antes de liberar as superfícies. Isso é intencional nesta etapa para não devolver à CPU uma superfície que a GPU ainda possa estar escrevendo.
- O timeout de 500 ms é um limite de recuperação, não uma prova isolada de defeito físico. Deve ser validado com vídeos H.264 e VP9 no Surface Go.
- Não afirmar estabilidade final até compilar com Rust no ambiente oficial e executar os testes no hardware real.

## Testes
- `scripts/test-c3197-async-gpu-watchdog.py` verifica os contratos estáticos do watchdog.
- O teste não substitui `cargo check`, testes Rust, boot da ISO ou reprodução prolongada no Surface Go.
