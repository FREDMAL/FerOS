# FerOS C18 — travamentos da multitarefa e `make atualizacao`

Base: C17 (Instalador + atualização A/B assinada).

## 1. Travamentos: o que foi medido, o que foi achado, o que mudou

### Como foi reproduzido
`tools/qemu/test-freeze.py` faz o roteiro do relato no QEMU: abre o navegador,
digita `www.youtube.com.br`, Enter, e logo em seguida toca na barra da janela e
na barra de endereço, digita, minimiza, reabre e fecha a janela — várias
rodadas, com o YouTube (no QEMU daqui não há internet: o pedido falha no DNS) e
com uma página local pesada (600 KB de HTML com 1500 blocos flex e scripts em
laço) servida pelo host. Depois de cada passo o teste manda um **pulso**
(Scroll Lock): o laço da interface imprime `[fer] vivo em N ms` quando o lê.
Sem resposta em 3 s = interface travada.

### Medição (os 4 pontos pedidos)
O kernel agora mede e registra (linha `[LAT]` no serial e, no aparelho, em
`/downloads/latencias.txt`, que a interface grava a partir de uma syscall nova,
`SYS_LAT_READ`):

- **trabalhador de arquivos (VFS)**: espera na fila e duração de cada pedido;
  > 16 ms para a interface, > 100 ms para os outros; e quanto tempo a fila
  ficou parada esperando uma thread do dono da cabeça parar de rodar;
- **trava global do kernel**: espera > 16 ms, com quem esperava, quem segurava
  e fazendo o quê (syscall e processo);
- **semáforos e portas** (Kernel Kit): esperas > 16 ms da interface e escritas
  em porta cheia de qualquer processo;
- o laço da interface já media cada etapa; agora as etapas > 120 ms também saem
  no serial (`[fer] travada: …`).

### O que a medição mostrou (antes da correção)
Com a página pesada, a interface ficou **7,7 s parada** na etapa
`botoes.poll`. O kernel mostrou a cadeia:

```
[LAT] vfs: 'net-svc' syscall 2 (write) ... rodou 7398 ms
[LAT] vfs: 'fer' syscall 2 esperou 7398 ms na fila, rodou 2 ms
```

1. O trabalhador de arquivos do kernel é **um só** para todos os processos
   (serializado). O `net-svc` gravava a resposta da página (`/cache/r*.bin`)
   numa chamada só, e a interface — que só queria gravar 2 KB de diagnóstico —
   esperava atrás dela com a tela parada. É exatamente o caso "envio esperando
   resposta de outro servidor sob carga" no caminho da interface.
2. A gravação era lenta porque o NextFS mandava **FLUSH CACHE a cada setor de
   512 bytes** e, para crescer um arquivo, zerava o extent novo inteiro e
   depois copiava o antigo por cima.
3. Se o dono do pedido na cabeça da fila tinha outra thread rodando, a fila
   **inteira** parava.
4. As respostas da rede, lidas uma vez e apagadas, iam para o disco.

### Correções
- **Kernel, trabalhador de arquivos** (`runtime/group.rs`,
  `fs/vfs/async_io.rs`): `read`/`write` grandes vão em **fatias de 16 KB**
  (o resto volta para o fim da fila e o cliente recebe o total no fim, como uma
  chamada só); a escolha do próximo pedido dá **prioridade à interface** e
  **pula** o pedido cujo dono tem uma thread rodando, em vez de parar a fila.
- **NextFS** (`fs/nextfs.rs`, `io/storage.rs`, `runtime/disk.rs`): dados
  gravados **sem flush** setor a setor e **um flush antes de cada commit** de
  inode (a ordem dados → inode continua garantida); ao crescer, só zera o que
  não vai ser copiado. Teste novo simula um disco com cache volátil e uma
  queda depois de **cada** flush: o volume sempre monta e o arquivo tem sempre
  exatamente o começo do conteúdo.
- **`/cache` na memória** quando a raiz é o disco (o pool de 32 MiB que serviria
  de raiz sem disco estava livre nesse caso).
- **Interface sem esperas no caminho de entrada**:
  - a conversa com o **App Server** (ponteiro, teclas, dano) deixou de esperar
    até 20 ms pela porta a cada mensagem: fila local, movimentos do ponteiro
    fundidos, envio sem espera a cada volta;
  - a conversa com o **FerMedia** (vídeo) deixou de tentar 50 vezes cedendo o
    processador: fila local;
  - os diagnósticos dos botões só são regravados quando mudam (eram 2 arquivos
    a cada 2 s);
  - o console de JavaScript do navegador: no máximo a cada 5 s e só os últimos
    32 KB (eram até 256 KB a cada 2 s, e a cada resposta na interface).
- **Fechar janela**: a ordem já era a certa (o processo é encerrado e
  esquecido antes de a superfície dele ser devolvida, e a janela é marcada
  "fechando" antes); o teste fecha a janela com a página carregando, várias
  vezes, sem travar.

### Resultado (mesmo roteiro, mesma página pesada)
| | antes | depois |
|---|---|---|
| maior etapa do laço da interface | 7712 ms | 174 ms (o primeiro quadro do boot) |
| maior espera da interface na fila de arquivos | 7398 ms | 55 ms |
| pulsos sem resposta | 1–2 por rodada pesada | 0 em 12 rodadas (6 com disco, 6 sem) |

### O que pode ainda travar no aparelho
No QEMU sem disco (raiz na memória, como o Surface Go pelo pendrive) o roteiro
**não travou nem antes**: a causa achada aqui pesa quando a raiz é um disco. Se
o seu aparelho ainda travar, `/downloads/travadas.txt` (etapas do laço) e
`/downloads/latencias.txt` (esperas medidas pelo kernel) dizem onde: são os dois
arquivos para mandar.

Também visto: com o PS/2 do QEMU, teclas/cliques às vezes se perdem quando o
kernel demora a esvaziar o controlador 8042 (o teste tenta de novo e conta). O
Surface Go não usa PS/2 (o teclado é USB e o toque I2C).

## 2. `make atualizacao`

Detalhes em `docs/INSTALADOR.md`. Resumo:

- `make atualizacao` compila uma versão nova (número = data e hora, sempre
  maior que o da última), assina, confere a assinatura, monta o repositório e
  fica servindo na porta 8090.
- Toda versão (e todo `make iso`) grava os endereços deste computador na rede
  local; o aparelho tenta um por um.
- No aparelho instalado: procura sozinho (90 s depois do boot e a cada 6 h),
  **baixa em segundo plano** só os pedaços que mudaram, confere e avisa
  "Atualização pronta para instalar". **Não instala sozinho**: "Instalar agora
  e reiniciar" relê e confere tudo de novo, arma o boot de teste e reinicia.
- Segurança: Ed25519 + SHA-256 por pedaço (já da C17), conferência de novo
  antes de instalar, versão mais velha recusada, versão em quarentena não é
  baixada de novo sozinha, e a chave privada agora pode (e deve) ser cifrada
  com senha (`make proteger-chave`).

## 3. Não testado
- **Surface Go real**: nada desta etapa rodou no aparelho.
- O disco interno do Surface continua sem driver: "instalado" no Surface hoje
  só pode ser num pendrive.

## Resultados (QEMU 8.2, TCG; evidências em `docs/evidencias/C18`)
- `cargo test --release`: **1520 passam, 0 falham** (24 ignorados de propósito).
  Novos: fatias e fila do trabalhador de arquivos, anel de latências, NextFS
  com queda simulada depois de cada flush, download em segundo plano sem armar,
  instalar a versão baixada (e recusar slot adulterado, chave errada, versão em
  quarentena), a tela inteira da atualização automática com o laço só
  chamando o app quando ele pede, e o desligar do automático.
- Contratos: **119/119**; `make contracts` e `make validate` (18/18) sem erro.
  `c3150` continua achando a checagem de pedido velho (`candidate_matches`).
- `make test-qemu` duas vezes: todos os boots passam, sem IRQ14 perdida.
- `make test-gui`: **59/59**.
- `make test-freeze` (novo): **42/42** com disco e **42/42** sem disco
  (3 rodadas de YouTube + 3 da página pesada em cada).
- `test-install.py --update --auto` (chave **protegida por senha**, versão nova
  feita pelo próprio `make atualizacao`): **29/29** — o FerOS instalado
  procurou sozinho, achou a versão nova pelo endereço da rede local, baixou
  2 MB de 47,6 MB em segundo plano, **não armou** o boot; "Instalar agora e
  reiniciar" conferiu tudo de novo, armou e reiniciou; o slot B subiu em teste
  e foi confirmado; depois, a volta automática para o slot bom.
