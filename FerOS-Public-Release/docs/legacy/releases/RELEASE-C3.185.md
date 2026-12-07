# FerOS C3.185 — o app Arquivos sai de dentro da interface e vira um processo próprio

Base: C3.184.

## O que mudou
O Arquivos é o segundo app a sair da interface, depois do navegador (C3.184). Ele roda no processo `files-app`
(Ring 3, espaço de endereços próprio). Lá dentro rodam:
- as abas e a barra lateral;
- a leitura das pastas;
- copiar, recortar, colar, excluir e arrastar;
- criar pastas e arquivos;
- as miniaturas das imagens (JPEG e PNG).

Se uma pasta enorme, uma imagem estragada ou um erro derrubar o processo, só o Arquivos para. A interface, as outras
janelas e o teclado seguem funcionando.

- **A janela continua sendo da interface**, como no navegador. O corpo dela mostra o quadro do processo, e o toque,
  as teclas e o X vão para ele.
- **Permissões do processo:** arquivos, IPC e a superfície de app. **Sem tela, sem toque, sem PCI e sem DMA.**
- **Pastas do sistema:** o processo lê e grava sozinho, sem passar pela interface.
- **Pendrives:** o driver USB continua na interface. Para um pendrive, o processo escreve o pedido numa **caixa de
  correio** no fim da superfície compartilhada (1 MiB) e avisa a interface. A interface:
  - copia o pedido antes de ler, porque o processo pode mexer na caixa ao mesmo tempo;
  - confere o pedido: só caminhos `/usb/...`, sem `..`, tamanhos dentro da caixa;
  - executa como **tarefa de USB**, como as listagens de antes. A tela não para se o pendrive demorar, e o supervisor
    de drivers conta o tempo.
- **Limites do processo no pendrive:** ele só lê, grava ou fecha os arquivos de pendrive que ele mesmo abriu, no
  máximo 16 ao mesmo tempo. Se ele morrer, a interface fecha o que ficou aberto.
- **Abrir um arquivo** pede o app certo da interface: Texto, Imagens (com as outras imagens da pasta), Música ou o
  player de vídeo. O atalho das Configurações também. É o mesmo comportamento de antes.
- **O ⏏ do pendrive** é feito pela interface, que mostra o resultado. Ela recusa ejetar enquanto o processo tem uma
  cópia aberta no pendrive.
- **O X durante uma cópia** espera a operação terminar ("Fecho o Arquivos assim que a operação terminar").
- **Pulso a cada segundo.** Se o processo ficar 4 s sem responder, aparece "O app Arquivos não está respondendo". Se
  ele morrer, aparece "O app Arquivos parou". **Um toque abre de novo.** Enquanto espera a interface atender um pedido
  de pendrive, o processo continua respondendo ao pulso, então um pendrive lento não vira "não está respondendo".
- **Como ele é lançado:**
  - primeiro pelo módulo `files` do GRUB (programa 20 do catálogo do kernel);
  - se o módulo não existir, pelo pacote `/apps/files-app.fer`;
  - se nenhum dos dois existir, a interface volta sozinha ao Arquivos de dentro, com a janela que já estava aberta.
- **Para desligar:** coloque `processo=0` em `/downloads/arquivos.cfg`.

## Mudanças por parte
- `fer-core`:
  - `filesproto.rs`: a caixa de correio, com testes de pedidos hostis;
  - `webproto.rs`: `FsCall`, `FsDone` e `DrivesChanged`;
  - `shell/webremote.rs`: a parte comum dos apps separados virou `AppRemote` (lançar, encerrar, pulso, quadro e
    avisos), usada pelo navegador e pelo Arquivos;
  - `shell/filesremote.rs`: o lado da interface;
  - `shell/filesapp.rs`: o lado do app;
  - `shell/files.rs`: abrir um arquivo virou `files_open_path`.
- `userland/files-app`: o binário novo, com as miniaturas (mesmos limites da interface: até 8 MB, PNG até 3 MB). Heap
  de 128 MiB.
- `fer-gui`:
  - `fileshost.rs`: o atendente dos pedidos de pendrive;
  - `jobs::Tag::FilesFs`, a tarefa de USB nova;
  - lançar e encerrar o processo, repassar as mensagens e copiar os quadros.
- Kernel: `PROG_FILES = 20` e o módulo opcional `files`.
- `boot/grub.cfg`: `module2 /boot/files.nximg files` em todas as entradas.
- `build-userland.sh` e `build-iso.sh`: compilam e levam `files.nximg` e `apps/files-app.fer`. A versão do userland é
  `0.24.0-C3.185`.

## Testes
- `fer-core`: 304 testes passam (5 novos).
  - O teste de ponta a ponta liga a interface e o app só pelo protocolo e pela caixa de correio, com um pendrive de
    mentira: a lista de pendrives chega, o pendrive é listado, o texto abre no Texto da interface e a imagem no Imagens
    com as irmãs.
  - A caixa recusa pedidos hostis: pasta do sistema, `..`, caminho relativo, número errado, tamanho maior que a caixa.
- Contrato `scripts/test-c3185-arquivos-processo.py`: 18/18. O contrato da C3.184 foi ajustado para a faixa nova de
  mensagens.
- Falhas que já existiam antes desta versão e continuam iguais:
  - os 12 testes de interface da base;
  - `tree::tests::revoke_validates_the_mask`, no kernel;
  - os contratos c3169, c372–c376, c381 e c392.

## Limites (honesto)
- **Nada disso foi testado no Surface Go.** O código do kernel (catálogo e módulo) não compila aqui, sem `rust-src`:
  foi revisado à mão. Os binários de usuário passam no `cargo check`.
- Copiar de ou para um pendrive agora passa pela caixa: cada bloco de até 64 KiB é um pedido, e cada pedido espera
  uma volta da interface. Deve ficar um pouco mais lento que antes.
- Enquanto espera um pedido de pendrive, o Arquivos não redesenha. Num pendrive muito lento, a janela dele pode
  parecer parada por instantes, mas o resto do sistema não para.
- Fechar o Arquivos pelos apps abertos ("fechar todos" ou arrastar o cartão) encerra o processo na hora, mesmo no meio
  de uma cópia. Só o X espera.
- `files-app.fer` (e `web-app.fer`, desde a C3.184) aparecem na lista do Instalador. Abertos por ali, eles esperam a
  interface por 10 s e saem sem fazer nada.
- Se nada aparecer na janela, coloque `processo=0` em `/downloads/arquivos.cfg` para voltar ao Arquivos de antes e
  mande as linhas do log que começam com `[arquivos]`.
