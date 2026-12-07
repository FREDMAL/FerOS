# FerOS C3.188 — estabilidade dos apps separados e limites maiores

Base: C3.187.

## Por que o sistema passou a travar depois da separação
Examinei o caminho de abrir e fechar os apps separados (navegador, Arquivos, Imagens, Vídeos) e achei três defeitos
introduzidos nas C3.184 a C3.187. Os três pioravam **a cada vez que uma janela era fechada e aberta de novo**, porque a
interface encerrava o processo do app ao fechar e criava outro ao abrir.

1. **Memória compartilhada presa para sempre.** A superfície de um app tem dois donos: o processo do app e a
   interface. Quando o app morria, o kernel tirava só o app da lista. A interface continuava dona, e ela nunca morre.
   - Cada abrir/fechar perdia cerca de **14 MB de memória física contígua** e **uma das 64 vagas** de memória
     compartilhada do sistema, as mesmas vagas que o FerMedia usa para os quadros de vídeo.
   - A memória contígua é a mesma de que os drivers precisam (DMA do Wi-Fi, do USB, do som). Com ela acabando,
     começam falhas em lugares que não têm nada a ver com o app.
2. **Mensagens entregues ao processo errado.** Ao fechar a janela, a interface encerrava o processo mas **não o tirava
   da lista do gerenciador de apps**.
   - O kernel reaproveita o número de endpoint no próximo processo, e a interface procura quem mandou cada mensagem
     pelo endpoint, pegando o **primeiro** registro: o do morto.
   - O app novo mandava pedidos que a interface atribuía ao morto. O app ficava esperando respostas que nunca
     chegavam (até 20 s) e aparecia "não está respondendo" ou "parou".
3. **Criar processo é caro.** O kernel reserva e zera o heap inteiro quando o processo nasce (256 MB para o navegador,
   o Imagens e o Vídeos; 128 MB para o Arquivos). Isso acontecia a cada abertura de janela, dentro do kernel, e somava
   pressão de memória a cada vez.

Junto veio um quarto ponto: a fila de mensagens de cada processo no kernel tinha **8 lugares**. Com mais processos
falando com a interface (quadros, pulsos, pedidos da caixa de correio, rede, FerMedia), ela enchia e mensagens se
perdiam.

## Correções
- **Kernel: chamada 82, `app_surface_release`.** A interface (só quem tem a tela) larga a superfície de um filho que
  acabou: o kernel desmapeia dela e, quando o filho também saiu, devolve a memória. É seguro porque a validação de
  leitura exige os dois donos, então nenhuma leitura atrasada passa depois disso. Teste novo no kernel.
- **Kernel: fila de mensagens de 32 lugares** (era 8).
- **Interface: uma função única para encerrar qualquer filho** (`end_child`): encerra, **esquece** o registro e devolve a
  superfície. Ela é usada em todos os caminhos: fechar a janela, o app parar, o diagnóstico do Wi-Fi terminar e o
  próprio app pedir para sair.
- **Apps ficam estacionados ao fechar a janela.**
  - O processo continua vivo, escondido e sem desenhar, por até **10 minutos**. Reabrir nesse tempo é instantâneo,
    não cria outro processo e mantém o estado: as abas do navegador, a pasta do Arquivos, a biblioteca do Vídeos já
    varrida.
  - Depois de 10 minutos fechado, o processo é encerrado do jeito certo e tudo volta para o sistema.
- **Heaps menores** (o kernel reserva tudo quando o processo nasce): Arquivos 64 MB (era 128), Vídeos 192 MB (era
  256), Imagens e navegador continuam com 256 MB.

## Os limites
- **Vídeos: sem o teto de 160 MB.** Errei na C3.187 ao escrever que o kernel não tinha leitura com deslocamento: ele
  tem `lseek` (chamada 6), só faltava o atalho no `nxrt` (`sys::lseek`).
  - Agora o arquivo do sistema é lido aos pedaços, com o mesmo cache de blocos do pendrive. Qualquer tamanho, sem
    passar inteiro pela memória.
  - Enquanto faz uma capa demorada, o processo continua respondendo ao pulso da interface (`Rpc::keepalive`).
- **Imagens: a janela não fica mais "não está respondendo" com foto grande.** A decodificação roda numa **thread
  separada**, e o processo continua respondendo e desenhando enquanto isso.
  - Se o kernel recusar a thread, o laço principal decodifica, como antes.
  - Se você passar para outra foto durante a decodificação, a mais nova vence.
  - O teto de arquivo subiu de 48 MB para **96 MB**.

## Testes
- Kernel: 342 testes passam, entre eles o novo da chamada 82 (só com a tela, só dentro da janela de memória
  compartilhada). A falha antiga `revoke_validates_the_mask` continua.
- `fer-core`: 306 testes passam. Os testes do navegador e do Arquivos agora conferem o estacionamento: fechar não
  encerra; reabrir não cria outro processo; depois de 10 minutos fechado, encerra.
- Contrato `test-c3188-estabilidade-apps.py`: 11/11. O contrato da C3.187 foi ajustado para os 96 MB.
- Todos os programas passam no `cargo check`. As falhas antigas dos contratos continuam as mesmas.

## Limites (honesto)
- **Não consegui ver o travamento no aparelho.** Os três defeitos acima são reais e cresciam com o uso, como você
  descreveu, mas não posso garantir que eram a única causa.
- O código do kernel (chamada 82 e fila maior) passa nos testes do PC, mas a parte que roda só no tablet foi revisada
  à mão.
- Com os apps estacionados, a memória deles fica ocupada até 10 minutos depois de fechar a janela, em troca de não
  criar processo a cada abertura.
- Se o app parar sozinho (pânico), a interface ainda só percebe na próxima mensagem para ele, no máximo 1 s depois.

Se travar de novo, mande as linhas do log com `[SHM]`, `[apps]` e `[TREE]`. Elas mostram se a memória está voltando
("paginas devolvidas") e quantos processos estão vivos.
