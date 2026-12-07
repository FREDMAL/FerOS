# FerOS C3.200 — Proteção da abertura contra seek automático precoce

## Regressão investigada
A C3.199 converteu também o salto automático de sincronização com áudio em `pending_seek`. Esse caminho pode ser acionado enquanto o primeiro quadro ainda está sendo inicializado/apresentado, porque o relógio do áudio pode avançar antes de o pipeline de vídeo entregar quadros.

## Correções
- O salto automático de sincronização só pode ocorrer depois de pelo menos três quadros entregues e com o relógio efetivamente em movimento.
- O seek manual continua assíncrono e o último destino solicitado continua substituindo o anterior.
- Um estado inconsistente em que existe `Dec::Gpu`, mas não há dispositivo GPU associado, não deixa o seek aguardando indefinidamente: aciona o caminho de fallback.
- A drenagem de fences continua incremental; superfícies só são devolvidas ao decodificador depois da conclusão da fence.

## Validação
O teste estático `scripts/test-c3200-seek-startup-guard.py` verifica os contratos desta etapa. Testes estáticos não substituem compilação Rust nem teste físico no Surface Go.
