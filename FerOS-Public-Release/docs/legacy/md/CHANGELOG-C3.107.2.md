# C3.107.2 — a interface carregava, mas o Root Manager saía com código 1

## O problema
- Com a C3.107.1, o módulo `gui` passou a ser aceito (`[GUI] modulo 'gui' 25676954 bytes`) e o pool de memória
  cresceu (`kernel_frame_pool capacity=37176`).
- Logo depois, o registro terminava com `[GUI] 'root_manager' terminou: Exited(1)`.
- **Causa:** o Root Manager lança a GUI com `spawn`; o código 1 significa que esse `spawn` falhou. O kernel tem um
  **segundo** teto, além do teto do módulo: o de páginas **carregadas** da imagem (`image::MAX_IMAGE_PAGES`), que
  continuava em 6144 páginas (24 MiB). A GUI carrega 6288 páginas, então `image::parse` a recusava (`TooLarge`).
  - O kernel não registrava nada; só o código 1 do Root Manager mostrava a falha.
  - O contrato da C3.107.1 conferia o tamanho do **arquivo** contra o teto do **módulo**, e não as páginas carregadas
    contra o teto da **imagem**.

## Um problema escondido, achado no caminho
- A C3.107 deixou o heap pedir até 512 MiB, mas o heap começava em +256 MiB da janela do usuário.
- No caminho dele estavam o framebuffer (+512 MiB), as BARs mapeadas (+640 MiB) e a pilha (+768 MiB).
- No QEMU com pouca RAM o kernel corta o heap para 96 MiB e nada colide. Num aparelho com RAM sobrando (o Surface
  Go), o heap passaria por cima do framebuffer, e a criação da GUI falharia.

## A correção
- **Teto de páginas carregadas:** de 24 MiB para **96 MiB** (24576 páginas), igual ao teto do módulo. A janela de
  código vai até +112 MiB. O `pack-image.py` usa os mesmos valores e recusa na hora de compilar uma imagem que passe
  deles.
- **Heap em +2 GiB** (`HEAP_BASE`, no kernel e no `nxrt`), depois do framebuffer, das BARs, da pilha e do DMA (+1 GiB,
  16 MiB). Framebuffer, BARs, pilha e DMA não mudaram de lugar.
- **Verificação em tempo de compilação** (`const assert` em `kernel/src/image.rs`): código antes do framebuffer,
  pilha antes do DMA, DMA antes do heap, e o heap de 512 MiB dentro do espaço do usuário. O kernel não compila se
  alguém juntar duas regiões de novo.
- **O registro agora explica:**
  - antes de iniciar, `[GUI] imagem valida: N paginas carregadas (teto 24576), heap pedido … paginas; frames livres …`;
  - se recusada, `[GUI] imagem 'gui' recusada pelo kernel: <motivo>`;
  - no `spawn`, `[TREE] imagem de '…' recusada: …` ou `[TREE] sem memoria para '…' (frames livres: …)`.
- **`scripts/run-qemu.sh`:** o QEMU sobe com **1 GiB** de RAM (antes 256 MiB). `FER_MEM=512M make run` troca o
  valor. Com 256 MiB a GUI ainda cabe, mas sobra pouco para rede e vídeo.
- **Contratos** (`scripts/test-c3107-rede-paralela-fetch.py`): o teto de páginas é igual no kernel e no
  `pack-image.py`, a GUI compilada cabe nele, e o heap está depois das outras regiões.

## Para testar
O registro deve mostrar, nesta ordem:

    [GUI] modulo 'gui' 25… bytes; tela …
    [GUI] imagem valida: 6288 paginas carregadas (teto 24576), heap pedido 131072 paginas; frames livres …
    [BOOT-PROC] entrando Ring 3: pid … 'root_manager'
    [TREE] pid … criou pid … 'fer' …

Se aparecer `[TREE] sem memoria para 'fer'`, a máquina virtual tem pouca RAM: suba o `-m` do QEMU.
