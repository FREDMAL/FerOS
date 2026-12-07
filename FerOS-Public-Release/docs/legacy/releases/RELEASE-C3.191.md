# FerOS C3.191 — o kernel e os apps separados

Base: C3.190.

## O que a análise do kernel achou
Desta vez olhei o kernel por dentro: o escalonador, o IPC, a criação e a morte de processos. Achei um defeito grave
que cresce com o uso e que só apareceu de verdade depois da separação dos apps, mais quatro pontos menores.

1. **Cada processo que terminava gastava uma vaga do escalonador para sempre.**
   - A tabela do escalonador tem 32 vagas (processos e threads). Quando um processo terminava, a vaga dele ficava
     marcada "terminado" e nunca voltava. Só as threads devolviam a vaga.
   - Antes da separação quase nenhum processo morria. Agora morrem o tempo todo: cada diagnóstico do Wi-Fi (inclusive
     a sondagem da partida), cada app fechado há mais de 10 min, cada app que caiu ou foi reaberto.
   - Quando as vagas acabam, **nenhum processo e nenhuma thread nasce mais**:
     - os apps não abrem;
     - o FerMedia não sobe, e a interface passa a decodificar o vídeo **dentro do laço que desenha a tela** (o
       registro diz `sem media-svc (spawn errno -11)`). Isso trava a tela;
     - a thread de decodificar fotos e a thread de som não sobem;
     - se a interface cair, o kernel não consegue recriá-la, e a tela fica congelada.
   - Por isso o travamento vinha "depois de um tempo de uso", e cada correção anterior parecia ajudar no começo.
2. **Mensagem para app pausado não contava como trabalho.**
   - Desde a C3.143 quem espera mensagem fica numa fila de espera do próprio endereço. Duas funções do escalonador
     só conheciam o jeito antigo de esperar.
   - Na C3.190 os apps escondidos passaram a esperar assim. Com isso, quando a interface mandava "visível":
     - o `sleep(0)` de quem mandou não cedia a vez ao app;
     - nenhum processador parado era acordado para ele.
   - O app só rodava quando a interface dormia ou o turno dela acabava.
3. **Só 8 processos por grupo.** Root Manager, interface, rede, FerMedia, navegador, Arquivos, Imagens e Vídeos já
   são 8. O 9º (diagnóstico do Wi-Fi, app instalado, ou o FerMedia se fosse o último a abrir) recebia "tente de novo".
   Depois de uma recusa, o diagnóstico do Wi-Fi ficava indisponível até reiniciar.
4. **Endereço reaproveitado na hora.** O processo novo ganhava o endereço de IPC do que acabou de morrer. Uma resposta
   atrasada para o morto (da rede, do FerMedia) caía na fila do app novo.
5. **Livelock derrubava tudo.** A proteção contra troca infinita de mensagens encerrava o grupo inteiro, inclusive o
   Root Manager. Sem ele a interface não pode ser recriada, e a tela congelava para sempre.

Achei também um defeito na interface que alimentava o problema 1: **fila cheia era tratada como app morto.** Se um app
estava ocupado (página pesada, foto grande, pasta enorme) e o toque ou o arrasto mandavam mais de 32 mensagens, a
interface o encerrava com "O processo parou". Cada vez gastava mais uma vaga.

## Correções
- **Kernel, vaga devolvida.** O processo recolhido devolve a vaga do escalonador, como as threads. A vaga volta limpa:
  sem o quadro salvo, sem pedido de morte antigo, sem prioridade, fila ou prazo do morto. O resultado do morto
  continua no relatório do grupo.
- **Kernel, mensagem é trabalho.** A espera por mensagem conta como trabalho nos dois jeitos de esperar. O `sleep(0)`
  cede a vez ao app que recebeu "visível", e um processador parado é acordado para ele.
- **Kernel, limites.** 16 processos por grupo (era 8) e 32 endereços de IPC (era 16). O teto de 32 vagas continua.
- **Kernel, endereços em rodízio.** O filho novo recebe o próximo endereço depois do último entregue, e não o menor
  livre.
- **Kernel, livelock.** Quem tem a tela (a interface e o Root Manager) fica. Só os outros processos caem, e a
  interface mostra "parou".
- **Kernel, revogação.** A cópia da árvore cobria só as 16 primeiras vagas: um processo numa vaga mais alta não
  perdia a permissão revogada. Agora cobre as 32.
- **Interface, fila cheia.** Ela guarda o que não coube (até 1024 mensagens por app) e manda na volta seguinte. O app
  só é dado como parado quando o kernel diz que ele não existe mais. Se ele travar de verdade, o pulso continua
  mostrando "não está respondendo".

## Como conferir no aparelho
1. Use o tablet como antes, por bastante tempo:
   - abra e feche os apps;
   - deixe alguns fechados por mais de 10 min;
   - rode diagnósticos do Wi-Fi;
   - toque vídeos.
2. O registro **não** deve mais mostrar `sem media-svc (spawn errno -11)` nem `nao abriu: Kernel(-11)`.
3. As linhas `[TREE] pid ... criou pid ...` mostram os endereços avançando (3, 4, 5...) em vez de repetir sempre o
   mesmo.
4. Com um app escondido, traga-o para a frente pelo seletor de abertos: ele deve aparecer na hora.
5. Arraste rápido dentro do navegador com uma página pesada carregando: ele não deve mais "parar" sozinho.

## Testes
- Kernel: 346 testes passam, nenhuma falha. São 3 testes novos:
  - 100 processos nascendo e morrendo na mesma vaga;
  - mensagem para app pausado conta como trabalho;
  - endereços em rodízio.
  
  O teste antigo `revoke_validates_the_mask` foi corrigido: ele usava o bit 10, que virou `CAP_APP_SURFACE` na C3.176.
- **Kernel do aparelho compilado** (alvo `x86_64-unknown-none`, com o mesmo comando do `build-iso.sh`), com o
  cabeçalho Multiboot2 no lugar. O número de avisos é o mesmo da C3.190. Desta vez usei o Rust estável com
  `RUSTC_BOOTSTRAP=1` e o código-fonte da biblioteca do Rust baixado à parte.
- **Interface do aparelho compilada** (alvo `x86_64-fer-user`).
- Autoteste da partida: o teste da largura da árvore passou a usar o limite novo (15 filhos em vez de 7), ligado à
  constante do kernel por um teste.
- Contrato novo `scripts/test-c3191-kernel-apps-separados.py`: 12/12. C3.134 e C3.190 foram ajustados ao limite e à
  versão novos. As falhas antigas (c3169, c372 a c376, c381, c392) são as mesmas.
- Versão do userland: `0.24.0-C3.191`.
- **Não testado no Surface Go nem no QEMU** (este ambiente não tem QEMU). O autoteste da partida não foi rodado.

## O que ficou de fora
- **Criar um processo ainda é caro.** O kernel reserva e zera o heap inteiro (até 256 MB) com a trava global na mão.
  Ao abrir um app pela primeira vez pode haver um tranco curto. Corrigir isso pede páginas sob demanda, uma mudança
  grande.
- A interface ainda tenta de novo até 50 vezes, cedendo a vez, quando a fila do FerMedia está cheia
  (`Engine::send`). Com a correção 2 o FerMedia esvazia a fila nessas tentativas, mas o ideal é uma fila de saída
  como a da rede.
