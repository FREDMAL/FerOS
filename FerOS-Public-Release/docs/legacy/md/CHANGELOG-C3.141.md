# C3.141 — BeOS Kernel Synchronization

- Adiciona `TicketLock<T>` FIFO com aquisição bloqueante por spin e tentativa não bloqueante.
- Adiciona `SpinLock<T>` com guarda RAII e operações `lock`/`try_lock`.
- Expõe `KernelMutex<T>` como alias explícito da implementação spin-based.
- Adiciona semáforo contador atômico com proteção contra overflow.
- Adiciona variável de condição por geração atômica.
- Adiciona `LockTracker<N>` para hierarquia de ranks, ordem LIFO e limite de profundidade.
- Integra o módulo à arquitetura e à fachada de subsistemas.
- Adiciona sete testes unitários e contratos estáticos C3.141.
- Mantém arquivos `.txt` e `.json` da raiz organizados em `md/`.
- Limitação: espera ativa; ainda não há bloqueio/parking integrado ao scheduler SMP.
