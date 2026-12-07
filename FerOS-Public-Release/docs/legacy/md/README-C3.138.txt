FerOS C3.138 — Reorganização arquitetural BeOS-inspired

Filosofia: BeOS/Haiku como referência conceitual, implementação própria em Rust.
Foco: multitarefa SMP e multimídia com áudio/vídeo sincronizados.
Migração: reorganização de namespaces com compatibilidade dos caminhos antigos.

Nova árvore: kernel/src/architecture/
- platform/ - scheduler/ - team/ - ipc/ - memory/ - io/ - filesystem/
- drivers/ - diagnostics/ - media/ - object/

Esta etapa não implementa ainda Team independente, Ports bloqueantes, Semaphores,
WaitQueues, Areas completas, áudio de baixa latência ou sincronização A/V.
Ela define fronteiras e preserva os módulos existentes.
