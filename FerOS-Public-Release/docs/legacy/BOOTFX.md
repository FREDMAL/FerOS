# Animação de boot do kernel (v0.10.0)

O **kernel** desenha a animação direto no framebuffer, antes dos autotestes e da GUI (`kernel/src/bootfx.rs`).

* **Cena**: a mesma da animação enviada (núcleo pulsante, dois cometas com rastro de 35 pontos, barra 320x16 e "NN%").
* **Progresso REAL**: 8% paginação → 14% GDT → 20% IDT → 26% syscall → 32% timer → 44% driver de disco → 56% sistema de arquivos →
  56–96% a cada autoteste (~70) → 100% ao terminar. A barra nunca recua. Os cometas andam a cada quadro desenhado.
* **Sem relógio**: nesta fase as interrupções ficam mascaradas e o timer só conta em Ring 3. Por isso o ritmo é o do trabalho, não do tempo
  (o QEMU mostra ~260 quadros no total; em hardware rápido pode passar rápido). Esta é a diferença para a animação da GUI, que usa relógio.
* **Sem `f32`/SSE**: seno por parábola corrigida (erro < 0,4%), raiz inteira, mistura em tons de cinza (cena toda é branco com alfa).
  Um buffer estático de 260 KiB (500x520, 8 bpp) é copiado para o framebuffer a cada quadro.
* **Mapeamento**: `mm::init_kernel_paging(fb)` mapeia o framebuffer (acima de 1 GiB) com páginas de 2 MiB, sem cache, W+NX, só supervisor.
  Só desenha com 32 bpp e tela ≥ 500x520 e se o framebuffer cabe num único GiB; senão registra `[BOOTFX] sem animacao` e segue.
* **Repetição**: o kernel marca `FbDesc.flags` bit 0; se ligado, o `fer-gui` pula a animação própria (que continua existindo como reserva).
* **Logs**: `[BOOTFX] animacao de boot do kernel iniciada (...)` e `[BOOTFX] animacao terminou: 100% em N quadros`.
* **Limites**: tela de bloqueio só aparece depois (a GUI sobe após os autotestes); em hardware real o framebuffer sem cache pode deixar cada quadro lento (não medido).
