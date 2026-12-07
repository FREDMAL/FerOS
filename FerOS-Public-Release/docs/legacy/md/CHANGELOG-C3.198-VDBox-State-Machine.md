# FerOS C3.198 — Máquina de estados do VDBox

## Objetivo
Retirar a espera bloqueante do caminho normal de submissão de H.264/VP9 ao VCS/VDBox, preservando a ordem dos quadros e a segurança dos buffers.

## Alterações
- Introduz `SlotPoll::{Ready, Pending}` para representar explicitamente a disponibilidade dos slots do anel.
- Cada slot mantém a sequência da fence e o instante da submissão.
- `try_prepare_slot()` consulta a fence e retorna imediatamente; ao exceder o prazo, produz `HwError::Hang` com os registradores do VCS.
- `submit_prepared()` grava bitstream/lote e emite a fence sem esperar pela GPU.
- H.264 consulta o slot antes de alterar o estado da sessão, para que `NoSurface` possa ser tentado novamente sem consumir a amostra.
- VP9 usa o estado de parser em cópia, consulta o slot sem bloqueio e preserva a atualização de probabilidades pendente até a fence concluir.
- APIs bloqueantes antigas permanecem disponíveis para autotestes e compatibilidade; não são usadas no caminho normal de decodificação H.264/VP9.

## Validação
- Contratos estáticos C3.197 e C3.198 incluídos no `make test-c3-contracts`.
- A compilação Rust e os testes de host dependem de Cargo, indisponível no ambiente de edição.
- Ainda é necessário validar no Surface Go, especialmente reprodução longa, seek, pausa/retomada e fallback para CPU.

## Segurança e limitações
- Os buffers de lote/bitstream só são reutilizados após a fence correspondente concluir.
- A liberação de superfícies continua protegida pelas fences já associadas ao pool.
- A máquina de estados reduz bloqueios no caminho comum, mas não prova por si só que todos os travamentos de hardware foram eliminados.
