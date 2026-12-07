# FerOS C3.184 — o navegador sai de dentro da interface e vira um processo próprio

Base: C3.183.

## Por que
Até a C3.183 o navegador (páginas, CSS, JavaScript, imagens) rodava **dentro** do processo da interface (`fer-gui`).
Já era Ring 3, mas um erro ou uma página pesada no navegador ainda podia segurar ou derrubar a interface inteira:
tela, toque, barra e as outras janelas.

A decisão foi manter a interface em Ring 3, pequena e com prioridade, e tirar os apps de dentro dela, começando pelo
navegador. Colocar a interface no Ring 0 faria o contrário do pedido: um erro dela derrubaria o kernel junto.

## Como ficou
- **Processo `web-app`** (novo, Ring 3). Leva as abas, a barra de endereço, o histórico, os downloads, o JavaScript e
  a decodificação de imagens. Tem a própria conexão com o `net-svc`, que agora monta os pedidos separados por
  cliente (até 8).
  - Permissões: arquivos, IPC e superfície de app. **Sem tela, sem toque, sem PCI e sem DMA.**
  - Heap de 256 MiB, como o FerMedia.
- **A janela continua sendo da interface.** O navegador desenha numa superfície compartilhada (quadrada, até
  2048×2048, para servir em retrato e em paisagem) e avisa quais linhas mudaram. A interface só copia essas linhas
  para dentro da janela. Toque, arrasto, teclas e o X da janela vão para o processo por mensagens (`webproto`, até
  64 bytes cada, e mensagens fora do formato são recusadas).
- **Teclado de toque e mídia ficam com a interface.** O navegador pede o teclado e a interface o mostra. Um vídeo ou
  uma música aberta numa página vai para os apps Vídeos/Música.
- **Pulso a cada segundo.** Se o navegador não responder por 4 s, a janela mostra "o navegador não está
  respondendo". Se o processo morrer, mostra "o navegador parou". **Um toque abre de novo.** A interface, as outras
  janelas e o teclado seguem funcionando nos dois casos.
- **Como ele é lançado.** A interface lança o navegador depois que a rede sobe:
  - primeiro pelo módulo `web` do GRUB (programa 19 do catálogo do kernel);
  - se esse módulo não existir, pelo pacote `/apps/web-app.fer`;
  - se nenhum dos dois existir, ela volta sozinha ao navegador de dentro da interface, que é o de antes.
- **Para desligar:** coloque `processo=0` em `/downloads/navegador.cfg` e o navegador volta a rodar dentro da
  interface.

## Mudanças por parte
- `fer-core`:
  - `webproto.rs`: o protocolo;
  - `shell/webremote.rs`: o lado da interface;
  - `shell/webapp.rs`: o lado do app;
  - `Shell::for_app`: o modo app, sem papel de parede, bloqueio ou teclado próprio.
- `userland/web-app`: o binário novo.
- `fer-gui`: lança e encerra o processo, repassa as mensagens e copia os quadros. A fila de mensagens de apps passou
  de 64 para 128.
- `net-svc`: um montador de pedidos por cliente.
- Kernel:
  - `PROG_WEB = 19` e o módulo opcional `web`;
  - a superfície de app vai até 2048² / 16 MiB (era menor).
- `boot/grub.cfg`: `module2 /boot/web.nximg web` em todas as entradas.
- `build-userland.sh` e `build-iso.sh`: compilam e levam `web.nximg` e `apps/web-app.fer`. A versão do userland é
  `0.24.0-C3.184`.

## Testes
- `fer-core`: 299 testes passam, entre eles o de ponta a ponta. Esse teste liga a interface ao app só pelo
  protocolo: abre, desenha, toca, digita, pede o teclado e fecha.
- `webproto`: inclui mensagens hostis, que são recusadas.
- Contrato `scripts/test-c3184-navegador-processo.py`: 15/15. O contrato C3.161 foi ajustado para a fila de 128.
- Falhas que já existiam antes desta versão e continuam iguais:
  - os mesmos 12 testes de interface da base;
  - `tree::tests::revoke_validates_the_mask`, no kernel;
  - os testes de biblioteca do `nxrt`, que não compilam;
  - os contratos antigos c3169, c372–c376, c381 e c392.

## Limites (honesto)
- **Nada disso foi testado no Surface Go.** O código do kernel (catálogo, módulo, limite da superfície) não compila
  aqui, sem `rust-src`: foi revisado à mão. Os binários de usuário passam no `cargo check`.
- Cada quadro é copiado duas vezes: navegador → superfície → janela. Só as linhas que mudaram, mas uma rolagem da
  página inteira custa mais que antes.
- Se nada aparecer na janela, coloque `processo=0` em `/downloads/navegador.cfg` para voltar ao navegador de antes
  e mande o log `[navegador]`.
