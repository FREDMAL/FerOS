# FerOS C20 — cópia de arquivos grandes, seleção múltipla e Calculadora nova

Base: C19.1. Pedido: "vamos corrigir a cópia de arquivos grandes para a pasta local e vamos implementar a opção de
segurar e ir selecionando vários e selecionar tudo da pasta para copiar e vamos criar um novo ícone da calculadora e
deixe a calculadora como a da foto".

## 1. Cópia de arquivos grandes

### A causa

O app Arquivos copiava certo; o que não cabia era o **destino**:

| Onde | Antes (C19) | Por quê |
|---|---|---|
| Sistema instalado (NextFS v2) | volume de **16 MiB** e **4 MiB por arquivo**; o resto do disco ficava sem uso | bitmap fixo de 8 setores; um extent contíguo por arquivo (crescer = realocar o arquivo inteiro) |
| Modo live (raiz em memória) | **32 MiB** no total, fixos no `.bss` do kernel | `PoolFs` de tamanho fixo |

Copiar um vídeo do pendrive dava "arquivo grande demais para esta unidade" ou "sem espaço".

### O que mudou

- **NextFS v3** (`kernel/src/fs/nextfs3.rs`, novo): blocos de 4 KiB, endereços de 32 bits (volumes de até 16 TiB;
  o protocolo de disco do kernel limita a 2 TiB). O bitmap e a tabela de inodes têm o tamanho do volume e são lidos
  setor a setor pelo cache (não ficam inteiros na memória do kernel). Cada arquivo tem até 524 extents (12 no inode e
  512 num bloco indireto); crescer tenta primeiro emendar o último extent, então uma cópia sequencial fica com 1
  extent. Pastas sem o limite antigo de 128 entradas. Mesma disciplina do v2: CRC nos inodes e no superbloco, e a
  ordem bitmap/dados → flush → inode → liberar o que saiu (uma queda pode vazar blocos, nunca mostra lixo; testado
  com uma queda em cada flush).
- O **v2 continua montando**: `NextFs` escolhe a versão pela assinatura do superbloco. Um FerOS instalado antes
  continua funcionando, mas com os limites antigos até ser reinstalado. **A atualização pela rede não converte a
  partição de dados.**
- **Instalador**: formata v3 e a partição de dados fica com **o resto do disco** (no Surface Go de 128 GB, ~127 GB;
  metadados de ~12 MiB). O formatador do Instalador e o do kernel fazem a mesma conta, e um teste do kernel monta o
  volume que o Instalador grava.
- **Modo live**: a raiz agora é um NextFS v3 num **disco esparso em memória** (`kernel/src/io/ramdisk.rs`) do
  tamanho de metade da RAM livre no boot (no Surface Go de 8 GB, ~3,5 GB). Só gasta memória quando grava (4 KiB por
  vez); o que nunca foi gravado lê como zero. Apagar um arquivo não devolve a memória ao sistema, mas o espaço é
  reaproveitado no próximo arquivo. O `PoolFs` de 32 MiB ficou só para o `/cache`.
- **Autoteste no boot**: grava, confere e apaga um arquivo de 6 MiB no disco v3 e de 48 MiB na raiz em memória
  (acima dos dois tetos antigos).

## 2. Seleção múltipla no Arquivos

- **Segurar um item** (~0,45 s) e soltar: o item fica **marcado** e aparece a **barra de seleção** no lugar da barra
  de ferramentas: **✕**, "N selecionados", **Selecionar tudo** (vira "Desmarcar tudo"), **Copiar**, **Recortar**,
  **Excluir** e **Mais** (Abrir, Colar dentro da pasta…).
- Depois disso, **cada toque** (ou um novo "segurar") marca ou desmarca mais um item.
- **Segurar no espaço vazio e arrastar** desenha um **laço** que marca tudo o que tocar (a lista rola sozinha
  quando o dedo chega na borda). Segurar no vazio sem arrastar continua abrindo o menu da pasta, que agora sempre tem
  **Selecionar tudo**.
- **Segurar e arrastar** um item marcado leva todos os marcados para a pasta onde soltar (como antes).
- Depois de **Copiar/Recortar**, abra a pasta de destino e toque no botão **"Colar aqui"** (ou "Mover para cá"),
  que aparece na barra de ferramentas enquanto há algo copiado.

## 3. Calculadora

- App novo (`sdk/fer-core/src/shell/calc.rs`) com o visual da foto: painel escuro com cantos arredondados, visor com a
  conta pequena em cima ("1.250 + 349") e o resultado grande ("1.599"), teclas **MC MR M+ M− C** (C em vermelho),
  **% √ x² 1/x**, operadores em roxo (÷ × − +), **0** e **=** largos, **=** em roxo cheio.
- Números no formato brasileiro (1.234,5), conta na hora como numa calculadora de mesa (2 + 3 × já mostra 5),
  porcentagem no estilo de calculadora (200 + 10% = 220), memória, mensagens de erro ("Não dá para dividir por zero",
  "Raiz de número negativo"), resultado sem o erro de ponto flutuante na tela (0,1 + 0,2 = 0,3).
- Teclado físico: dígitos, `,`/`.`, `+ - * x /`, `%`, Enter ou `=`, Backspace, `c` limpa.
- **Ícone novo**: fundo escuro com quatro teclas (+ − × =), o "=" em roxo, como o ícone da foto.

## Testes

| Teste | Resultado |
|---|---|
| NextFS v3 (kernel) | 9 testes: geometria até 128 GB, arquivo de 40 MiB em pedaços de 16 KiB (1 extent, remonta, apagar devolve tudo), escritores alternados → extents no bloco indireto, buracos e sobrescrita, pasta com 600 arquivos, falta de espaço sem vazar, corrupção e escolha v2/v3, queda em cada flush, volume do Instalador montado no kernel |
| Disco em memória | 2 testes: esparso (zeros não alocam), arquivo de 40 MiB numa raiz em memória, memória acabando sem pânico |
| Arquivos | 3 testes novos (segurar marca e mostra a barra; selecionar tudo + copiar + "Colar aqui" copia a pasta inteira; laço) e os antigos adaptados ao gesto novo |
| Calculadora | 5 testes (o exemplo da foto, formato brasileiro, contas encadeadas, funções/memória/erros, posição das teclas) |
| Capturas | `cargo test -p fer-core calc_screenshot -- --ignored` e `files_selection_screenshot` (em `evidencias/C20/`) |
| Regressões | `make test` (1561 testes, 0 avisos), contratos, `validate`, `test-qemu` (disco formatado como v3, arquivo de 6 MiB), `test-gui`, `test-install` (dados com o resto do disco de 2 GiB, v3), `test-install-nvme`, `test-install-sd` (o boot live sem disco usa a raiz em memória), `test-freeze`: todos ok (`evidencias/C20/regressoes.txt`) |

Um problema achado nos testes e corrigido antes da entrega: com a raiz em memória, o autoteste do boot contava as
páginas guardadas pelo disco em memória (os arquivos que os próprios testes gravam) como "vazamento" e, com falha no
autoteste, **a interface não abria no modo live sem disco**. A conta agora desconta essas páginas (76/76 no boot live
sem disco).

## Limites e o que não foi testado

- **Nada disto rodou no Surface Go real.** A cópia de arquivo grande do pendrive para o disco foi testada pelo
  autoteste do kernel e pelos testes de host; no QEMU não há teste de pendrive USB.
- Quem já instalou o FerOS (partição de dados v2 de 16 MiB) precisa **reinstalar** para ter o disco inteiro.
- Atalhos de teclado (Ctrl+A, Ctrl+C, Ctrl+V) no Arquivos não foram feitos: o mapa de teclas do Fer ainda não tem
  Ctrl.
