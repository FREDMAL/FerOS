# FerOS C22.7 — toque por anel e quadro, sinal leve, repouso sem consulta pesada; vídeo sem disco no fio da tela

Pedido: voltar os vídeos a ficarem super estáveis e o toque melhor, seguindo três regras:
1. memória compartilhada + anel em vez de mensagem por evento, com um sinal leve;
2. coalescência por quadro (a interface lê o lote a cada quadro, guardando o estado mais novo);
3. sem consulta ocupada em repouso: sem toque, o driver dorme até a interrupção.

## Onde cada regra estava, e o que mudou

**1. Anel em memória compartilhada + sinal leve.** O anel já existia desde a C22.1: o `input-svc` escreve cada
relatório (dedo, x, y) numa página compartilhada, sem mensagem nem cópia por relatório. Faltava o sinal: a interface
acordava a cada 16 ms para olhar o anel, mesmo sem ninguém tocando. Agora:
- a interface cria a porta `gui-acorda` e dorme nela (com prazo), em vez de um sono simples;
- o `input-svc` manda uma mensagem vazia **só quando o dedo encosta** (não por relatório: esses continuam pelo anel);
- parada e sem ninguém digitando há 2 s, a interface dorme 33 ms em vez de 16 (metade das voltas em repouso) — e o
  primeiro toque não espera o fim do sono, porque o sinal a acorda na hora.
- A tentativa da C22.3 de dormir numa porta foi retirada por "dormir além do prazo e perder o teclado". A C22.6 achou
  a causa verdadeira daquilo (a procura do toque parava a interface). Agora o serial conta os sonos que passam do prazo:
  no teste do toque, **0 em 30 s**, com 6 a 10 acordadas pelo toque.

**2. Coalescência por quadro.** Antes a interface pegava **um** relatório por consulta, uma consulta a cada 8–20 ms:
um toque rápido (toca, move, solta) levava três consultas para chegar inteiro. Agora, a cada volta da tela, ela lê
**tudo** o que está no anel: movimentos seguidos já chegam juntados no mais novo, toca/solta na ordem. Medido no
`make test-toque` (painel sintético, 2 processadores): **maior intervalo entre movimentos no arrasto, mediana 17 ms**
(C22.2/C22.3: 28–30 ms), 0 travadas, a interface nunca soltou o dedo no meio do arrasto.

**3. Repouso sem consulta pesada.** O ideal é o driver dormir até a interrupção do painel. No Surface Go essa
interrupção é um pino GPIO do chipset (não uma interrupção PCI), e o FerOS ainda não liga GPIO a interrupção de driver
em Ring 3 — é um trabalho no kernel que só dá para testar no aparelho, e se sair errado o toque para de vez. O que deu
para fazer agora, com segurança:
- em repouso, o `input-svc` lê só o **tamanho** do relatório (2 bytes, ~0,1 ms de barramento) em vez do relatório
  inteiro (~1,5 ms, com o processador esperando a FIFO do I2C) — **~15× menos trabalho por consulta sem dedo**;
- quando há algo, as leituras inteiras começam na hora e seguem enquanto houver dedo (e 250 ms depois);
- o primeiro relatório de um toque pode ser consumido pela leitura curta; o painel manda outro a cada ~8 ms enquanto há
  dedo, então isso custa no máximo uns 8 ms no primeiro toque. **Precisa ser conferido no Surface.**

## Vídeo estável

Duas coisas seguravam o fio da tela durante um vídeo no sistema instalado:
- **Os blocos do vídeo eram lidos pela interface** (256 KiB por volta do laço, do eMMC/SSD, depois da C22.5). Agora o
  FerMedia (que já tinha permissão de arquivos) **lê o arquivo direto do disco**: a interface não lê bloco nenhum no
  meio do vídeo. Do pendrive continua como antes (o driver USB vive na interface).
- **Gravações de diagnóstico no meio do vídeo**: `video-diag.txt` a cada 3 s, e o registro do toque depois de soltar
  o dedo. Cada gravação, com a descarga do disco, era um soluço. Agora o diagnóstico do vídeo só é gravado com o vídeo
  parado, e o registro do toque espera o vídeo acabar.

Medido (QEMU, H.264 de 30 MB no disco instalado NVMe): primeiro quadro em 1,4 s (ler o arquivo inteiro levaria 8,0 s).
No QEMU o H.264 cai para a interface (sem GPU Intel); o caminho do FerMedia lendo do disco foi conferido com um VP8
(`make test-video-disco-vp8`): "[fermedia] lendo … direto do disco". No QEMU o VP8 720p por software é lento demais
para medir tempo; no Surface o H.264 vai pela GPU e por esse caminho.

## Testes

- touchcore: `c227_consulta_leve_em_repouso_le_dois_bytes_e_acorda_no_toque` (a consulta leve lê 2 bytes; com dedo,
  acusa e a leitura inteira seguinte entrega o toque).
- `make test-toque`: os números acima. `make test-gui`, `test-freeze`, `test-qemu`, `test-selfheal`, contratos (C3.80,
  C3.130 e C3.201 atualizados para o novo ritmo e a nova abertura do FerMedia), `test-install-nvme`,
  `test-persist-nvme`, `test-video-disco` (H.264) e `test-video-disco-vp8`.

## No Surface Go (não testado aqui)

- Toque: arrastar para desbloquear e rolar listas devem ficar mais contínuos; o primeiro toque depois de um tempo
  parado deve responder igual (se parecer que "perde" o primeiro toque, me avise: é a leitura curta de repouso).
- Vídeo: deve tocar sem soluços periódicos, inclusive ao tocar na tela durante o vídeo.
- Calor em repouso: menos voltas da interface e consultas de toque mais leves.
