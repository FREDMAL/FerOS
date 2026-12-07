# FerOS C3.187 — Imagens e Vídeos em processos próprios

Base: C3.186.

## Imagens (`photos-app`, módulo `photos`, programa 22)
- **Tudo do app sai da interface:** ler o arquivo e decodificar o JPEG ou o PNG (até 48 MB, fotos de dezenas de
  megapixels) rodam no processo novo. Uma foto estragada ou gigante que derrube o decodificador derruba só ele: a
  janela avisa e um toque reabre.
- **Quem lê o quê:** as pastas do sistema, o processo lê sozinho. Os pendrives, pela caixa de correio da interface
  (C3.185).
- **Abrir uma imagem continua igual:** pelo Arquivos, com anterior/próxima entre as imagens da pasta, deslizar e zoom.
  A interface só guarda o caminho e as irmãs, e o processo pede esses dados.
- **"Papel de parede":** o processo reduz a foto para o tamanho da tela e manda em pedaços. A interface confere a ordem
  e o tamanho e troca o papel de parede.

## Vídeos (`vids-app`, módulo `vids`, programa 23)
- **A biblioteca inteira sai da interface:**
  - varrer `/videos`, `/downloads` e os pendrives;
  - ler a duração, a resolução e o codec de cada MP4, WebM ou MKV;
  - **fazer as capas decodificando um quadro de cada vídeo**;
  - favoritos e vistos recentemente, com o processo gravando `/downloads/videos.cfg`.

  Até a C3.186 isso tudo rodava dentro da interface. Um arquivo estragado derrubava a tela, e cada arquivo do sistema
  era lido inteiro (até 256 MB) para a memória dela.
- **O player continua na interface**, do jeito que já estava funcionando: o som e a tela são dela, e quem decodifica
  para tocar já era o FerMedia, em processo próprio.
- **Como os dois conversam:**
  - Tocar num cartão vira um pedido para a interface, e o player dela abre.
  - **Anterior, próximo e a estrela do player** viram mensagem para o processo, que decide qual vídeo vem e guarda o
    favorito. A estrela responde na hora: a interface tem um espelho da lista de favoritos, e o processo manda a lista
    certa de volta.
  - O botão de som da biblioteca pede o mudo à interface.
- **Enquanto o player está à vista,** o processo não varre nem faz capas, para não disputar o processador com o vídeo.
- **Pendrive:** é lido aos pedaços pela caixa de correio, com uma leitura nova que aceita deslocamento (`ReadAt`).
  Arquivo do sistema de até 160 MB é lido inteiro, como antes, só que agora na memória do processo, porque o kernel
  não tem leitura com deslocamento.

## Como ficou por dentro
- `fer-core`:
  - `shell/mediaremote.rs`: o lado da interface dos dois apps, com uma API genérica `remote_*` e os pedidos de
    controle;
  - `shell/photosapp.rs` e `shell/vidsapp.rs`: o lado dos apps;
  - `filesproto`: `Op::ReadAt` e `Op::Ctl`, este com os códigos `CTL_*` (argumentos da imagem, papel de parede,
    tocar, vídeo atual, favoritos, mudo);
  - `webproto`: `ToApp::Event` (há imagem para abrir; anterior/próximo; estrela; um vídeo começou).
- `userland/appshared/remote.rs`: o código comum dos dois processos (partida, superfície, caixa de correio, ler pastas
  e arquivos).
- `fer-gui`:
  - o atendente da caixa (`fileshost`) serve o Arquivos, o Imagens e o Vídeos;
  - a tarefa de USB lembra quem pediu;
  - lançar, encerrar e repassar as mensagens dos dois.
- Permissões dos dois processos: arquivos, IPC e a superfície de app. **Sem tela, toque, PCI ou DMA.**
- Lançamento:
  - primeiro o módulo do GRUB;
  - senão o pacote `/apps/photos-app.fer` ou `/apps/vids-app.fer`;
  - se nenhum dos dois existir, o app de dentro da interface, como antes.
- Para voltar ao app de dentro da interface: `processo=0` em `/downloads/imagens.cfg` ou em
  `/downloads/videos-processo.cfg`.
- Kernel: os programas 22 e 23 e os módulos opcionais `photos` e `vids`.
- GRUB: as duas linhas novas em todas as entradas.
- `build-userland.sh` e `build-iso.sh`: compilam e levam os dois (256 MiB de heap cada). A versão é `0.24.0-C3.187`.

## Testes
- `fer-core`: 306 testes passam, entre eles dois de ponta a ponta:
  - **Imagens:** a interface não decodifica nada; o processo abre a imagem e as irmãs; o papel de parede volta em
    pedaços; pedaço fora de ordem e tamanho absurdo são recusados.
  - **Vídeos:** a interface não varre; o processo varre e faz as capas; tocar no cartão abre o player da interface;
    "próximo" no player é decidido pelo processo; os favoritos sincronizam; a interface não grava o `videos.cfg`; um
    caminho estranho para tocar é recusado.
- Contrato `test-c3187-imagens-videos-processo.py`: 16/16. O contrato da C3.185 foi ajustado para a tarefa de USB nova.
- Falhas que já existiam antes desta versão e continuam iguais: os 12 testes de interface da base, um do kernel e os
  contratos antigos (c3169, c372–c376, c381, c392, mais os três que precisam do QEMU).

## Limites (honesto)
- **Nada disso foi testado no Surface Go.** O código do kernel (catálogo, módulos) não compila aqui, sem `rust-src`:
  foi revisado à mão. A construção nova do `main.rs` foi conferida num programa de teste.
- Decodificar uma foto muito grande pode levar alguns segundos. Nesse tempo o processo não responde ao pulso, e a
  janela pode mostrar "não está respondendo" até ele terminar (volta sozinho).
- Um vídeo do sistema maior que 160 MB fica sem duração e sem capa na biblioteca (antes o limite era 256 MB). Pelo
  pendrive não há limite, porque ele é lido aos pedaços.
- Os vistos recentemente de um vídeo aberto pelo Arquivos ou pelo navegador chegam à biblioteca pelo aviso
  "começou a tocar". Se o processo da biblioteca não estiver rodando nessa hora, o vídeo não entra na lista.
