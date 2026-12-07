# C3.123 — Preempção por timer e responsividade da interface

Antes: o kernel era **cooperativo**. O PIT só contava o quantum, e um processo só largava a CPU ao dormir, bloquear ou
terminar. Se o `net-svc` passasse 300 ms num handshake TLS ou processando uma página, a GUI (e o toque) ficava
parada esses 300 ms. E dentro da GUI, que roda tudo num laço só, um passo pesado (um quadro de vídeo, refazer o layout
de uma página) atrasava a próxima leitura do toque pelo mesmo tanto.

## Kernel: preempção na fronteira de Ring 3

- A cada tick (100 Hz), com um processo do grupo em Ring 3 e o **quantum de 20 ms** vencido, a IRQ0:
  1. guarda o quadro de usuário no banco por slot que já existia (`save_user_trap_frame`). Não toca em `PROCS` nem em
     `Sched`; só atômicos e memória do kernel;
  2. sai para o laço do escalonador pelo **mesmo caminho do watchdog** (`resume_kernel(RAW_PREEMPT)`).
- O laço, fora da IRQ, converte o quadro em `UserCtx` (`UserCtx::from_trap_frame`), marca o processo como pronto e o
  round-robin escolhe o próximo. A volta é um `RunFresh` comum. **Nenhum estado de Ring 0 é suspenso ou retomado**; o
  `RunSaved` continua fechado, como pede o contrato C3.11.
- **Watchdog:** mede CPU **sem ceder a vez**, e isso atravessa as preempções (`wd_left`). Um laço infinito continua sendo
  morto no prazo, só que sem congelar os outros enquanto isso. Dormir ou bloquear devolve o prazo inteiro.
- **Driver de disco:** nunca é preemptado. Ele roda dentro de uma syscall de outro processo, com `IRQ_STATE` limpo e
  `DRV_SLOT`.
- **Livelock:** a preempção não conta como ping-pong sem progresso (zera o contador).
- **Serial:** as linhas `[BOOT-PROC]` saem só nas três primeiras entradas de cada processo (e em retornos fora do comum).
  Com preempção a cada 20 ms, elas virariam o gargalo.
- **Desligar:** `fer.preempt=0` na linha do kernel volta ao modo só cooperativo. Há uma entrada nova no GRUB, "sem
  preempção (diagnóstico)", para comparar. Na serial: `[SCHED] preempcao por timer: LIGADA (quantum 20 ms)`.
- **PerCpu:** `SchedulerIrqState` já é o estado por CPU do escalonador, só com atômicos e sem travas na IRQ (agora com
  contador de preempções). Com SMP, vira um por núcleo; a decisão (`should_preempt`) e o prazo do watchdog
  (`watchdog_deadline/left`) são funções puras.

## GUI: a interface antes do trabalho de fundo (`fer-core::pacer`)

- **Em interação** (dedo na tela ou entrada nos últimos 250 ms): uma tarefa de fundo cujo custo típico passa de 8 ms
  espera a volta seguinte, para o toque e o desenho virem antes. **Teto de 100 ms**: nada fica sem rodar mais que isso.
  Enquanto o dedo arrasta, o vídeo cai para ~10 quadros/s mas não para, e o som não é afetado.
- Passam por esse controle: a decodificação de vídeo (os comandos abrir/pular/fechar continuam imediatos), a biblioteca
  do app Vídeos e as operações de arquivo. As tarefas leves nunca esperam.
- **Navegador:** refazer o layout da página (texto + Flexbox) a cada imagem que chegava travava o toque durante o
  carregamento. Agora as imagens que chegam juntas entram num **único layout**, no máximo a cada 150 ms. Doze imagens
  custam um layout, não doze (teste).
- **Medição real da responsividade:** latência do toque/mouse/tecla até o quadro na tela, a cada 5 s, na serial
  (`[fer] responsividade C3.123: ...`) e em `/downloads/responsividade.txt`. Mostra média, pior caso, quantas
  passaram de 50 ms e quanto trabalho de fundo esperou.

## Como testar a responsividade sob carga no Surface Go

1. Boot normal (preempção ligada): abrir uma página pesada no navegador com um vídeo tocando e arrastar a página.
2. Mesmo roteiro na entrada "sem preempção (diagnóstico)".
3. Comparar as linhas de `/downloads/responsividade.txt` (média, pior caso, acima de 50 ms).

## Validação feita aqui

- `kernel/src/sched.rs` testado isolado: 25 testes, 4 novos.
  - Novos: decisão de preempção, quantum que rearma, prazo do watchdog que atravessa a preempção, round-robin
    alternando dois processos sempre prontos.
  - Corrigi `expired_quantum_stays_saturated...`: já estava errado no original, porque os testes do kernel no host
    nunca compilaram.
- `fer-core`: `pacer` (3 testes) e layout de página uma vez por rajada de imagens. Um teste antigo de imagens
  agora avança o relógio antes de conferir o layout. As 37 telas de referência dão os mesmos hashes da versão original.
- Só as mesmas falhas antigas (música/janelas/snapshot `02_lock_dragging`; `netcore css_box_model`, da C3.116).
- `fer-gui` compila sem aviso novo. `scripts/test-c3123-preempcao.py` (16 contratos) ligado em
  `make test-c3-contracts`; todos os contratos anteriores passam, inclusive o que mantém o `RunSaved` fechado.
- **Não validado aqui**: o kernel bare-metal não compila neste ambiente (sem `rust-src` nem alvo `x86_64-unknown-none`).
  A mudança na IRQ e no laço foi revisada linha a linha, mas **rode `make c3-build` e `make test-qemu` antes do
  aparelho**. Se algo der errado no Surface Go, a entrada "sem preempção" volta ao comportamento anterior sem recompilar.
