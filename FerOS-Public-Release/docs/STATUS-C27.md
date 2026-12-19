# C27 — Duas rodovias (IPC de ida e volta separadas)

**Pedido:** mudar a comunicação do sistema para ser como uma rodovia de ida e volta. Comandos e pedidos numa pista, respostas
e eventos noutra, independentes, para não haver engarrafamento nem bloqueio, com número de correlação nos pedidos e
eventos sem consulta periódica.

## Como era (C26)

- **Uma fila só por endereço no kernel** (32 lugares). Nela entravam tudo:
  - comandos dos apps;
  - respostas dos serviços;
  - eventos da rede, da bateria e do vídeo.
- **Respostas presas atrás de eventos:** quando a rede enchia a fila da interface de eventos, a resposta do USB achava a
  fila cheia. O serviço então tentava de novo a cada 1 ms, até 50 vezes, **parado**. A rede, o FerMedia e o ACPI faziam
  o mesmo (até 200 tentativas).
- **Serviços acordando para nada:** um serviço parado acordava a cada 20–40 ms (1 s no sono profundo) só para olhar uma
  fila vazia, e o pedido da interface esperava esse tempo para ser visto.
- **A interface dormia numa porta à parte** ("gui-acorda"). Uma resposta que chegava não a acordava: ela esperava o fim
  do sono.

## A árvore de agora

```
FerOS (Duas Rodovias — IPC separado)
├── [CAMADA 1] Interface e apps (Ring 3)
│   ├── apps/shell/src/main.rs ............ laço da interface: dorme na própria VOLTA (ipc::wait)
│   ├── apps/shell/src/instalador.rs, video.rs, som.rs, usb.rs, touch.rs ... clientes dos serviços
│   ├── apps/browser, files, photos, media-player ... apps em processo próprio
│   │
│   ├── ─── [ RODOVIA DE IDA ] ──────────────────────────────► (comandos e pedidos; nunca espera)
│   │   ├── rodovia::mandar(destino, tipo, dados) ....... comando, sem resposta
│   │   ├── rodovia::pedir(destino, tipo, dados) ........ pedido: reserva o lugar da resposta na nossa volta
│   │   └── fila de saída própria quando a ida do destino está cheia (net.outbox, video engine) → próxima volta
│   │
│   └── ◄── [ RODOVIA DE VOLTA ] ────────────────────────────── (respostas e eventos)
│       ├── respostas: K_RSP (seq = número do pedido), K_S5, K_READ_DONE ... lugar garantido
│       ├── eventos: toque (campainha K_ACORDA + anel), botões, bateria, rede, quadros de vídeo
│       └── apps/shell/src/ipc.rs ... distribuidor da volta: esvazia, separa por remetente, decide quem acorda
│
├── [CAMADA 2] Runtime (system/runtime/fer-rt)
│   ├── rodovia.rs .... mandar / pedir / responder / avisar / devolver / receber / esperar; Carta; Pendentes
│   ├── svc.rs ........ Server (responde pela volta, guarda eventos recusados, dorme na ida com wait)
│   │                   Client (pede pela ida; espera a resposta pelo número)
│   ├── svc_protocol.rs Req/Rsp com seq (o id de correlação), K_ACORDA
│   └── acorda.rs ..... campainha da interface (botão liga/desliga)
│
├── [CAMADA 2½] ABI (sdk/fer-abi/src/rodovia.rs)
│   └── P_IDA, P_QUER_RESPOSTA, P_VOLTA, P_RESPOSTA; R_IDA, R_VOLTA, R_NOWAIT; limites
│
└── [CAMADA 3] Kernel e serviços
    ├── kernel/src/ipc/messages.rs ... cada endereço: IDA (32) + VOLTA (64) + reservas por remetente
    ├── kernel/src/syscall/mod.rs .... SYS_RODOVIA_ENVIAR (96), SYS_RODOVIA_RECEBER (97)
    ├── kernel/src/runtime/ .......... espera com prazo (o prazo da 1ª tentativa vale nas repetições),
    │                                   alinhada à grade de energia da C25 para os serviços
    │
    ├── ─── [ ENTRADA DA IDA ] ◄─── cada serviço dorme na própria ida (Server::wait / esperar): o pedido o acorda
    ├── serviços: net-svc, media-svc, audio-svc, usb-svc, input-svc, acpi-svc
    └── ─── [ SAÍDA DA VOLTA ] ───► responder (lugar reservado) e avisar (evento; recusado = guardado, sem parar)
```

## As regras

1. **A ida nunca espera a volta.**
   - `mandar` e `pedir` voltam na hora. Sem lugar, devolvem `-EAGAIN`, e quem manda decide: fila própria e próxima
     volta, ou avisar a pessoa.
   - A interface continua desenhando: as filas de saída para a rede e o vídeo seguem como eram.
2. **A resposta tem lugar garantido.**
   - `pedir` reserva um lugar na volta de quem pede, e a resposta (`responder`) usa essa reserva.
   - Nenhuma enxurrada de eventos tira o lugar de uma resposta.
   - Limites de reserva:
     - até 16 pedidos em andamento para o mesmo destino, para um serviço travado não comer a volta inteira;
     - até 40 reservas no total, o que deixa sempre 24 lugares para eventos.
3. **Serviço que cai devolve as reservas.** Quem pediu ganha os lugares de volta, e o substituto no mesmo número não
   herda dívida nenhuma.
4. **O id de correlação vai nos dados.**
   - O `seq` do `svc_protocol` faz esse papel; o kernel só conta as reservas.
   - A resposta casa pelo número (`Client::call`, `rodovia::Pendentes`). A que chega depois do prazo é descartada e
     nunca é confundida com a de um pedido novo.
5. **Eventos sem consulta periódica.**
   - Serviços e interface **dormem na própria fila** e acordam quando chega mensagem, ou no prazo do próprio trabalho.
   - **A campainha do toque e do botão** liga/desliga é um evento na volta da interface (`K_ACORDA`); a porta
     "gui-acorda" saiu.
6. **A interface escolhe quem a acorda.**
   - Com a tela acesa, qualquer mensagem a acorda, menos o progresso de download, que chega dezenas de vezes por segundo
     e espera a volta seguinte.
   - Com a tela apagada, só a campainha, os botões e as respostas a acordam: rede e bateria esperam (bom para a C26).
7. **Compatível.** `SYS_SEND` continua sendo "mandar pela ida" e `SYS_RECV` lê as duas pistas, a volta primeiro. O
   Root Manager em assembly (`user.S`) e qualquer programa antigo funcionam sem mudança. O byte 7 da mensagem recebida,
   que antes era sempre 0, agora diz a pista.

## O que mudou em cada lado

- **Kernel**
  - `ipc/messages.rs`: duas filas, reservas, estatísticas e liberação ao morrer.
  - `syscall/mod.rs`: syscalls 96 e 97.
  - Runtime: prazo da espera por thread (`syscall_entry.rs`) e bloqueio com prazo na grade de energia (`group.rs`).
  - O IPC passa de ~80 KiB para ~230 KiB de memória fixa (64 lugares a mais de volta por endereço).
- **fer-rt**
  - `rodovia.rs` (novo).
  - `svc.rs`: o servidor responde sem tentar de novo, guarda até 8 eventos recusados e tem `wait`; o cliente pede pela
    ida.
  - `acorda.rs`: a campainha vai pela volta.
  - `app.rs`: eventos ao app pela volta dele.
- **Serviços**
  - Dormem na própria ida:
    - `usb-svc`;
    - `audio-svc`, quando parado (tocando, o ritmo de 5 ms segue preso ao relógio);
    - `input-svc`;
    - `acpi-svc`;
    - `net-svc`.
  - Ninguém mais tenta de novo parado:
    - `net-svc` e `acpi-svc` guardam os avisos recusados e mandam nas voltas seguintes;
    - o FerMedia pede os blocos com reserva e manda quadros e estado pela volta.
- **Interface**
  - `ipc.rs`: distribuidor da volta e `wait`.
  - `main.rs`: dorme na volta.
  - Esperando resposta fora de uma tarefa, dorme na volta (`jobs::pause_reply`) em vez de olhar a fila a cada 1 ms.
  - O serial mostra a cada 30 s quantas mensagens passaram por cada pista.

## Testes

- **Kernel (`ipc/messages.rs`)**
  - `c27_evento_em_massa_nao_engarrafa_a_resposta`: a rede enche a volta da interface e a resposta do USB entra mesmo
    assim; a ida continua livre.
  - `c27_resposta_sem_pedido_vale_como_evento_e_nao_rouba_reserva`.
  - `c27_reservas_tem_limite_por_destino_e_no_total`.
  - `c27_servico_que_cai_devolve_as_reservas`.
  - `c27_a_pista_vai_no_byte_7`.
  - `c27_invariantes_das_pistas_sob_carga_aleatoria`: 200 mil operações ao acaso. A resposta devida nunca é recusada,
    a volta nunca passa da capacidade e as reservas batem com as dívidas.
- **Kernel (`syscall/mod.rs`)**
  - `c27_rodovia_enviar_e_receber_pelas_pistas`.
  - `c27_prazo_da_espera_nao_estica_nos_despertares`.
- **fer-abi e fer-rt**
  - `c27_bandeiras_das_pistas`.
  - `c27_carta_le_a_pista_do_byte_7`.
  - `c27_pendentes_casam_a_resposta_pelo_numero_e_descartam_a_atrasada`.
- **Contrato** `tools/contracts/test-c27-duas-rodovias.py` (14/14). Três contratos antigos foram atualizados para a
  escrita nova do mesmo requisito (C3.143, C3.158, C3.188). Os 7 contratos que já falhavam na C26 continuam iguais.
- **Total:** 1236 testes passam e 0 falham. `cargo check` da área de trabalho sem avisos. O `runtime/` do kernel foi
  verificado com a configuração do aparelho (`--cfg target_os="none"`).

## Não testado aqui

- **Nada rodou no aparelho nem no QEMU:** aqui não há o `rust-src` para compilar a imagem.
- **Pontos a conferir no Surface Go:**
  - o toque acorda a interface na hora (a campainha agora vem pela volta);
  - o botão liga/desliga acorda a tela;
  - o vídeo continua liso (os quadros do FerMedia agora acordam a interface quando chegam);
  - as cópias para o pendrive (o `usb-svc` agora acorda com o pedido).
- **O serial ajuda a conferir:**
  - a linha `[fer] sono: N acordadas pela volta ... rodovias desde o boot: ida X, volta Y (R respostas, C campainhas)`;
  - a linha `[input-svc] toque: interface acordada pela volta`.

## O que ficou para depois

- **Prioridade dentro da volta:** a volta ainda é FIFO.
- **Pedidos de app à interface com reserva:** o Arquivos pedindo leitura de pendrive ainda vai pela ida sem reserva; a
  resposta chega como evento, o que funciona, mas sem a garantia de lugar.
- **Uma thread por serviço para atender a ida enquanto o trabalho longo roda:** hoje o `net-svc` guarda o que chega
  durante o firmware do Wi-Fi numa caixa local.

## C27.1 — o boot parava em 0% (QEMU)

**Sintoma:** com a C27, o QEMU ficava na tela de boot com a barra em 0%. A interface nunca subia.

**Causa:**
- O teste de desempenho do boot (`diag::benchmark::run_boot_baseline`, depois dos autotestes e antes da interface)
  criava um `Ipc` **na pilha**.
- Com as duas pistas, um `Ipc` passou de ~78 KiB para ~237 KiB, e a função reservava ~466 KiB numa pilha de boot de
  256 KiB.
- A pilha estourava na página de guarda e o kernel caía em falha dupla (`#DF`).
- Os testes de host não pegavam: lá a pilha tem vários MiB.

**Correção:** o broker da medição agora é estático (`BENCH_IPC`). A medição também passou a usar as pistas de verdade:
pedido pela ida e resposta pela volta (`ipc_broker_pingpong_2way`, mediana de 890 ciclos no QEMU).

**Trava:** o contrato `test-c27-duas-rodovias.py` falha se algum código do kernel fora dos testes criar um `Ipc` que
não seja `static` (confirmado: ele acusa a C27 original).

**Verificado aqui:** a ISO foi compilada e rodada no QEMU (sem KVM, `-cpu max`):
- autotestes 78/78;
- a medição do boot passou;
- a interface subiu até a tela de bloqueio;
- `input-svc`, `acpi-svc`, `audio-svc`, `usb-svc` e `net-svc` lançados;
- o serial mostra as rodovias funcionando (`volta 306 (262 respostas)` nos primeiros 30 s).

A maior função do kernel na pilha agora usa 80 KiB (`init_filesystems`, de antes).

## C27.2 — o boot parava na APIC com KVM (QEMU `-cpu host`)

**Sintoma:** com KVM, o serial parava logo depois de `[APIC] a pagina da APIC local ... refeita sem cache`, e a tela
ficava na animação em 0%.

**Este defeito vem de antes da C27:** os arquivos envolvidos não tinham mudado. O QEMU sem KVM não o mostrava, porque
não impõe a regra abaixo.

**Causa:**
- O pré-voo de boot (C13) põe a APIC "quieta": desligada por software, prioridade no máximo e todas as entradas
  mascaradas.
- Depois ele devolvia o estado do firmware escrevendo as entradas (LVT) **antes** de religar a APIC (SVR).
- Com a APIC desligada por software, o processador ignora a escrita que desmascara uma entrada (manual da Intel; o KVM
  segue à risca). A LINT0, por onde chega o relógio do PIT, ficava mascarada.
- O kernel só refazia a LINT0 se o firmware tivesse deixado a APIC desligada de vez.
- Assim, a calibração do timer esperava o primeiro tique do PIT para sempre, num `hlt` sem prazo.
- Os dois avisos do pré-voo no serial ("inicializacao quiescente ... recusada" e "restauracao ... nao confirmou") eram o
  sinal disso.

**Correções:**
- **Pré-voo** (`local_apic::restore_handoff`): agora religa o SVR primeiro (prioridade ainda bloqueada e interrupções
  desligadas), depois escreve as LVT e por último o TPR. A ordem fica em `handoff_writes`, testada contra um modelo de
  APIC estrito; o mesmo teste mostra que a ordem antiga deixava a LINT0 mascarada.
- **Kernel** (`smp_hw::init_bsp_apic`):
  - liga a APIC por software e então põe o processador de boot **sempre** em "virtual wire" (LINT0 em ExtINT, LINT1 em
    NMI), como o Linux faz;
  - se a LINT0 estava mascarada, avisa no serial e faz o PIC reavaliar o pedido do relógio.
- **Espera do tique com prazo:** a calibração espera no máximo ~1 s pelo contador de ciclos (TSC). Se o PIT não vier, o
  serial diz isso (`[APIC] o PIT nao chegou ...`) e o boot segue sem calibrar, em vez de travar calado.
- **Opção de teste `fer.test.lint0_mask=1`:** imita o estado que o KVM recebia (APIC desligada por software e LINT0
  mascarada). Com ela, o kernel avisa `LINT0 estava 0x18700 (mascarada): refeita em ExtINT`, calibra o timer e chega à
  tela de bloqueio.

**Verificado aqui (QEMU sem KVM, `-cpu max` e `-cpu EPYC`):**
- boot normal com autotestes 78/78 até a tela de bloqueio;
- com a opção de teste, a recuperação descrita acima.

**Não verificado:** sem KVM aqui, o seu `make run` com KVM é a prova. Se ainda parar, o serial agora mostra onde.

## C27.3 — primeiro boot lento e Monitor confuso no QEMU com KVM

Os quatro defeitos abaixo vêm de antes da C27; o QEMU com KVM os deixou à vista.

**1. Disco IDE ~20 vezes mais lento com KVM**
- **Sintoma:** o autoteste que grava 6 MiB levou 46,7 s no QEMU com KVM, contra 2,4 s sem KVM.
- **Causa:** o kernel transferia cada setor palavra por palavra (um `in`/`out` por vez). Com KVM, cada acesso a porta é
  uma saída cara para o QEMU: 256 por setor.
- **Correção:** `rep insw`/`rep outsw` (`Devices::io_ins16`/`io_outs16`), que o KVM atende numa saída só. No Surface,
  com eMMC/NVMe, nada muda.

**2. O arquivo de latências se realimentava**
- **Sintoma:** com o disco lento, a interface ficava 99% ocupada gravando, e o serial se enchia de linhas
  `[LAT] vfs: 'fer' ... syscall 2 ... 16-31 ms`.
- **Causa:** a cada 3 s a interface regravava `/downloads/latencias.txt`. Cada gravação passava de 16 ms, o kernel
  anotava isso como latência nova, e 3 s depois o arquivo era regravado de novo, sem fim.
- **Correção:** o arquivo agora é regravado no máximo a cada 60 s.

**3. A busca do painel de toque não acabava**
- **Sintoma:** num aparelho sem o controlador I2C (o QEMU, um PC), a interface procurava o painel a cada 15 s para
  sempre. Cada procura regravava os diagnósticos, e o `input-svc` ocupava o disco 400–500 ms. Daí as "travadas" de
  ~800 ms no serial.
- **Correção:** depois de 3 tentativas sem controlador, a busca para e só volta ao acordar a tela. No Surface, com o
  controlador, nada muda.

**4. Conta errada no Monitor**
- **Sintoma:** o Monitor mostrava "0,0 ms de trabalho por volta" ao lado de 86,8 ms de "Atualização" e 87,8 ms de
  "Espera".
- **Causa:** o último trecho da volta (bateria/ACPI, serviços e as gravações dos diagnósticos) era somado em
  "Atualização", mas a marca de tempo não avançava. O mesmo trecho entrava de novo em "Espera", e o trabalho saía 0.
- **Correção:** a marca agora avança (`lap!`).

**`run-qemu.sh`:** os números do QEMU estão certos para o que ele emula: 1 processador, sem TSC invariante, PIT a
1000 Hz. Há duas opções novas para ficar parecido com o Surface:
- `FER_SMP=2` liga 2 processadores (testado sem KVM: `2 de 2 processador(es) trabalhando`);
- com KVM, `FER_CPU="host,migratable=no,+invtsc"` expõe o TSC invariante e liga o relógio sob demanda.

**Verificado aqui (QEMU sem KVM, `-cpu EPYC`):**
- 6 MiB em 2,1 s;
- nenhuma linha `[LAT]` da interface;
- a busca do toque parou na 3ª tentativa;
- autotestes 78/78 até a tela de bloqueio;
- com `-smp 2`, os 2 processadores trabalhando.

**Não verificado:** o ganho do disco com KVM só o seu `make run` mostra.

## C27.4 — o boot parava em 0% no Surface Go

**Sintoma:** no Surface Go a tela ficava no primeiro quadro da animação, em 0%, para sempre. No QEMU o boot demorava, mas
chegava à interface.

**O 0% é um quadro parado, desenhado pelo kernel.** Qualquer parada do kernel antes da interface deixava essa mesma imagem,
e o motivo só saía no serial, que o Surface não tem. Imitando o aparelho no QEMU (UEFI, 4 processadores, 4 GB, relógio
TSC, PIT mudo), a C27.3 parou em 0% de quatro jeitos:

| | Causa | Como era | Correção |
|---|---|---|---|
| 1 | Um autoteste reprovado bloqueava a interface | Com 4 processadores e o relógio TSC, o teste de tempo "pior sono de 5 ms <= 12 ms" falha (75/76), e o kernel parava calado | Só falha crítica (proteção de memória do kernel) bloqueia, e aparece na tela |
| 2 | O teste do ping-pong infinito podia não acabar | O teto de 10.000 trocas zera a cada preempção; com 4 processadores e o TSC bem medido, ele não chegava lá | Cada grupo de autoteste tem prazo de 5 s |
| 3 | O relógio dependia da interrupção do PIT | Chipsets Skylake/Kaby Lake podem vir com o 8254 desligado. Sem ele não havia relógio nenhum | TSC medido pelo timer do ACPI (conferido com o CPUID.15H); PIT mudo: o TSC assume |
| 4 | Módulos acima de 1 GiB eram ignorados | O carregador pode usar qualquer lugar abaixo de 4 GiB; sem o módulo `gui` não havia interface | O kernel mapeia os módulos onde estiverem |

**Outros pontos que só aparecem em hardware, corrigidos junto:**
- **Vetores sem dono:** os vetores 33 a 255 não tinham porta na IDT. Uma interrupção espúria do PIC ou uma que o firmware
  deixou ligada virava pânico calado. Agora recebem o fim de interrupção certo e são contadas (`[IRQ]` no serial). O mesmo
  vale para a NMI.
- **Restos do firmware:** as entradas LVT da APIC, as interrupções em serviço sem EOI e as entradas dos IOAPICs que a
  UEFI deixou ligadas são limpas, como o Linux faz. As de SMI ficam.
- **Disparo conferido:** antes de depender do TSC-deadline, o kernel confere que ele dispara. Se não, usa o timer da APIC
  em disparo único; se nem ele, o PIT.
- **Serial:** sem porta serial, o kernel não escreve nela; com uma porta presa, a espera tem prazo.
- **Carregador UEFI:** o trampolim vai para uma página de código (um firmware que proíbe executar dados o derrubaria).

**A tela agora diz onde parou** (`platform/tela.rs`):
- cada etapa escreve uma linha pequena no canto de baixo: `3/7 NUCLEOS E RELOGIO`. As etapas são: 1 ACPI, 2 processador,
  3 núcleos e relógio, 4 disco, 5 arquivos, 6 autotestes (com o número do teste), 7 interface;
- pânico, exceção do kernel, autoteste crítico ou falta da interface mostram o motivo e as últimas linhas do registro.

**Boot mais rápido:** a ISO sobe pela entrada sem autotestes. Na mesma máquina de teste (`make run` sem KVM), da entrada do
kernel até o fim da animação caiu de ~13,5 s para ~8,5 s. Desses, ~7,5 s são a própria animação, que toca inteira de
propósito. Os autotestes continuam na primeira entrada do GRUB; os testes do QEMU usam `tools/qemu/iso-autotestes.sh`.

**Opções novas na linha do kernel:** `fer.selftest.strict=1` (qualquer falha bloqueia a interface, como antes);
`fer.test.stray=1` e `fer.test.panic=1` (testes).

**Verificado aqui (QEMU sem KVM):**
- `make test-surface` (novo): os 6 casos passam;
- `test-qemu.sh`: 4 boots, 78/78 e 79/79; `test-apic-religada`, `test-iommu`, `test-gui`, `test-install` e
  `test-install-nvme` passam;
- testes do kernel no host: 461 passam; contratos: os mesmos 7 que já falhavam, mais o novo `test-c27-4-boot-surface.py`
  (13/13);
- `test-disk-policies.sh` continua com 4 falhas de antes: procura frases do registro que o kernel não escreve mais.

**Não verificado:** nada rodou no Surface Go. O QEMU sem KVM não tem o TSC-deadline, o repouso C6 nem o firmware dele. Se
ainda parar, a linha no canto da tela ou a tela de parada dizem onde.

## C27.5 — dois toques, segurar, som mais alto e vídeo sem verde

**Toque (Arquivos e Vídeos, `shell/vids/sel.rs` e `shell/files/ops.rs`)**
- Vídeos: um toque seleciona a capa, o segundo abre. Arquivos já era assim.
- Segurar 0,45 s e soltar marca o item, mostra um quadradinho em cada um e abre o menu: Abrir, Copiar, Recortar (só no
  Arquivos), Favoritar (só no Vídeos), Selecionar tudo, Excluir. Fechado o menu, cada toque marca ou desmarca.
- Segurar e arrastar: no Arquivos leva o item para outra pasta, como antes; no Vídeos, que não tem pastas na tela, marca
  todas as capas por onde o dedo passa.
- Copiar no Vídeos vai para a área de transferência do Arquivos ("Colar aqui"), também com os dois em processos separados
  (`CTL_CLIP`, `CTL_CLIP_TAKE`, `EV_CLIP`). Excluir pede confirmação e a interface apaga (`CTL_VIDS_DELETE`).
- A folga de um toque era de 10 pixels fixos: numa tela de 1800x1200, o dedo passava disso e o toque se perdia. Agora
  acompanha a escala da tela.

**Som (`hdacore`, `shell/somui.rs`)**
- Codecs Realtek (o ALC298 e outros 16): o controle automático do amplificador externo (EAPD) é desligado na partida, como
  o Linux faz (`alc_fill_eapd_coef`). `/downloads/som.txt` passa a mostrar o ganho que cada amplificador aceitou.
- Filmes em 5.1: a mistura para estéreo perdia até 7,7 dB; agora sobe 4,6 dB com um joelho suave nos picos.
- Barra: potência 1,25 (era 1,6). Em 60% o som sai 1,6 dB mais alto; 100% continua igual.
- **Som envolvente** (painel rápido e Configurações → Som): nivelador (até +12 dB no que está baixo), equalizador e
  abertura estéreo, só na música e no vídeo. É um realce próprio do Fer; não é Dolby, que é marca e tecnologia licenciada.
- **Até 200%**: libera mais 8 dB, depois de um aviso sobre a audição. Passar de 100% mostra o aviso de novo e deixa uma
  notificação. O aparelho sempre liga em 100% ou menos. Um limitador segura os picos; os sons da interface não sobem.

**Verde no vídeo (`fermedia`, `media-svc`)**
- Causa reproduzida no QEMU: o tamanho vinha da etiqueta do MP4. Quando ela é maior que a imagem (comum em filme
  recortado ou de formato largo), a sobra nunca era escrita, e memória zerada em YUV é verde. Agora vale o tamanho do
  fluxo (SPS) e a sobra é preta.
- Outras formas de chegar ao mesmo verde, fechadas: superfícies começam pretas; uma leitura que falha é repetida em vez de
  a amostra ser pulada; uma imagem sem nenhuma referência não vai para a GPU; troca de tamanho no meio do filme vai para o
  software; um quadro atrasado de outro vídeo ou de outro arranjo é devolvido (`serial`); a conferência do primeiro quadro
  da GPU olha a cor além do brilho.

**Quedas de quadro em arquivos grandes**
- Leitura adiantada (`leitura.rs`): uma thread própria mantém até 12 MiB à frente no disco do sistema; no pendrive, os
  blocos são pedidos antes de fazer falta. Antes cada 1 MiB era lido no meio da decodificação.
- O `media-svc` gravava o diagnóstico no disco a cada 3 s, na mesma thread que decodifica. Agora só grava com o vídeo
  parado.
- Memória: cada superfície ocupava uma das 64 vagas do sistema. Um filme com 16 referências usava 58 e a GPU era recusada,
  caindo para o software. Agora as superfícies dividem pedaços de 16 MiB, e o kernel tem 128 vagas.
- O salto para alcançar o som podia parar no quadro-chave anterior (conta truncada) e aumentar o atraso. Arredonda.
- 16 quadros prontos (eram 10). O índice do WebM é montado uma vez por abertura (eram duas).

**Verificado aqui (QEMU sem KVM e testes no computador):**
- a faixa verde apareceu com o `media-svc` antigo e sumiu com o novo, com o mesmo arquivo (etiqueta 240x135, imagem 160x90);
- leitura pesada no disco instalado (o disco emulado lê uns 5 MB/s), quadros descartados de 210: a 8 Mbit/s, 57 antes e 3
  depois; a 16 Mbit/s, 86 antes e 10 depois. Do pendrive a 16 Mbit/s, nenhum nos dois, e o tempo de decodificação com a
  espera pela leitura caiu de 3,4 s para 0,6 s (`test-video-disco.py --ritmo --sem-som --pendrive`, opção nova);
- `test-gui`, `test-qemu.sh`, `test-surface`, `test-selfheal`, `test-toque`, `test-install` (nvme), `test-persist`,
  `test-video-disco` (vp8 e ritmo) passam;
- testes no host: interface 410, kernel 461, mp3core 72, fermedia 39, hdacore 35; contratos: os mesmos 7 que já falhavam,
  mais o novo `test-c27-5-toque-som-video.py` (20/20).

**Não verificado:** nada disto rodou no Surface Go. O QEMU não tem a GPU Intel (o caminho da GPU só roda contra o VDBox
simulado dos testes) nem o codec de som do aparelho. A 63 Mbit/s o disco emulado não dá conta, antes nem depois. Vídeo que
a GPU não aceita (H.264 de 10 bits, entrelaçado, HEVC) continua no software, que no Pentium do Surface Go não acompanha
1080p. Se algo falhar: `/downloads/som.txt` (ganhos do codec) e `/downloads/fermedia-diag.txt` (leitura adiantada,
descartes; gravado ao pausar ou fechar).

## C27.6 — fluidez, HEVC, H.264 de 10 bits e filmes em MKV

**De onde vinham os números do Monitor (fotos do Surface Go na C27.4).** A C27.5 não mexia em nada disto.
- **138 a 168 mil acordadas por segundo, pacote preso em C2, processador em 700 MHz.** O aviso que acorda cada processador
  (`KICKED`, `smp_hw.rs`) era 1 byte, e os dos quatro ficavam na mesma linha de cache. O repouso vigia a linha inteira
  (MONITOR/MWAIT), e quem acordava conferia o seu com uma escrita: isso acordava o vizinho, que conferia o dele e acordava
  o primeiro, sem parar. Agora cada aviso tem 128 bytes só dele, e conferir é só leitura. O QEMU não mostra o problema
  (repousa com `hlt`): a causa saiu da leitura do código e das contas das fotos, e só o Surface confirma.
- **Desenho de 21 a 24 ms.** O mesmo quadro leva 2 ms no computador de teste. A diferença é o relógio a 700 MHz e o núcleo
  dividido com o vizinho que não dormia. Além do conserto acima, com o dedo na tela ou algo se mexendo (e por 0,4 s depois)
  a interface avisa o kernel (`H_ACTIVE`) e o mínimo do HWP sobe para a frequência garantida. Não vale no modo economia.
- **Cópia de 8 a 21 ms.** Quase tudo era espera do feixe da tela, não cópia. O Monitor agora mostra só a cópia.
- **Vídeo tocando atrás de outra janela:** a interface dava ~300 voltas por segundo sem ter o que mostrar; agora ~60.

**Desenho (`gfx.rs`, `qs.rs`), 1800x1200 no computador de teste, média por quadro** (`cargo test --test fluidez`):

| | antes | agora |
|---|---|---|
| painel de ajustes abrindo | 7,8 ms | 3,4 ms |
| puxar o painel com o dedo | 4,8 ms | 2,1 ms |
| abrir um app | 4,4 ms | 3,7 ms |

Só a borda dos cantos redondos é calculada pixel a pixel; gradientes translúcidos e ícones vão de 4 em 4 pixels (SSE2); e
com o painel andando a tela de baixo é guardada em vez de redesenhada. Os testes comparam pixel a pixel com o caminho lento.

**Vídeo**
- **HEVC (H.265) Main e Main 10 pela GPU** (`fermedia::h265`, `gen9/hevc.rs`, `gen9/hwhevc.rs`), com os comandos do driver
  VA-API da Intel (`gen9_mfd.c`, MIT). 10 bits saem em P010 e viram 8 na conversão. Reserva por software:
  `third_party/filmcraft-hevc`.
- **VP9 de 10 bits (perfil 2) pela GPU.**
- **H.264 de 10 bits, 4:2:2, 4:4:4 e entrelaçado**, por software (`third_party/oxideav-h264`): o VDBox do Gen9 não faz 10
  bits em H.264. O H.264 comum continua como era.
- **MKV com H.264 e HEVC.** Acima de 24 MiB o índice é feito aos poucos pelos pontos de salto (`Cues`), sem percorrer o
  arquivo (`amostras.rs`); os WebM grandes também ganham.
- **Som dos filmes** (`filme.rs`): AC-3, E-AC-3, AAC e MP3 em MKV; AC-3 e E-AC-3 em MP4 (`third_party/oxideav-ac3`).
- **Conferência:** nos caminhos novos da GPU (HEVC e VP9 de 10 bits), os primeiros 12 quadros (4 em 4K) são comparados com
  os do software, uma vez por ligada. Se algum diferir, aquele codec passa para o software e os outros seguem na GPU.
- Falta de memória para um vídeo não desliga mais a GPU para os seguintes.
- Biblioteca: a duração dos MKV saía multiplicada por um milhão; HEVC em MP4 aparecia como H.264; a capa decodificava até
  250 quadros para chegar ao ponto exato e agora usa o quadro-chave.

**Verificado aqui:** 
- cada quadro dos arquivos de teste igual ao do ffmpeg, bit a bit: HEVC 8 e 10 bits (fatias, pesos, GOP aberto), H.264 de 10
  bits, 4:2:2 e entrelaçado, VP9 de 10 bits, e os MKV com o índice aos poucos, do começo ao fim e depois de saltos. O som
  (AAC, AC-3, E-AC-3, MP3) bate com o do ffmpeg. Vetores: `tools/vectors/filme-vectors.sh`;
- milhares de arquivos estragados de propósito, sem derrubar nenhum decodificador;
- QEMU: filme HEVC de 10 bits com AC-3 em MKV de 31 MB, do disco instalado e do pendrive (`test-video-disco.py --codec
  hevc`, novo); `test-gui`, `test-qemu.sh`, `test-surface`, `test-selfheal`, `test-toque`, `test-install` (nvme),
  `test-persist` e os testes de vídeo anteriores passam;
- no host: interface 413, kernel 462, mp3core 81, fermedia 46, hdacore 35; contratos: os mesmos 7 que já falhavam, mais o novo
  `test-c27-6-fluidez-codecs.py` (21/21). Seis contratos antigos foram atualizados para o comportamento novo.

**Não verificado:** nada disto rodou no Surface Go. O HEVC e o VP9 de 10 bits na GPU só passaram pelo VDBox **simulado**, que
confere comandos e endereços, não a imagem; por isso a conferência acima. Por software, HEVC 1080p leva ~32 ms por quadro
(8 bits) e ~41 ms (10 bits) num núcleo do computador de teste, e H.264 de 10 bits ~47 ms; o Pentium do Surface Go é mais
lento, então 1080p por software deve perder quadros (os que ninguém usa como referência são pulados). Continuam de fora:
HEVC 4:2:2/4:4:4, AV1 pela GPU (a HD 615 não tem), DTS, TrueHD, MPEG-2, MPEG-4/DivX e AVI.

## C27.7 — o verde que voltava nos filmes do pendrive e o som baixo dos filmes 5.1

**O que o diagnóstico do Surface Go mostrou** (`fermedia-diag.txt`, "De Volta para o Futuro", MP4 720p H.264 + AAC 5.1, no
pendrive): "169 falhas de leitura", leitura adiantada com 0 blocos prontos e as amostras 336 a 355 dadas como ilegíveis, uma
a cada ~36 ms. O verde não vinha da conversão de cor nem da GPU: vinha de imagens montadas sobre uma referência que não
chegou. Três defeitos em cadeia:

1. **O cliente USB "ocupado" virava erro de leitura.** O som do filme lê o mesmo arquivo do pendrive numa tarefa de fundo;
   enquanto ela espera a resposta, a tela continua andando e serve os blocos do vídeo. O pedido da tela encontrava o
   cliente em uso e voltava como erro de E/S (`usb.rs`). Agora isso é `OCUPADO`, e o bloco continua na volta seguinte.
2. **Um bloco pela metade era guardado como inteiro.** Com o erro acima, a interface respondia com os bytes lidos até ali,
   como se fosse o fim do arquivo, e o FerMedia guardava o bloco incompleto: as amostras daquele trecho nunca mais vinham.
   Agora a interface só responde "pronto" com o bloco inteiro (um erro de verdade é tentado 4 vezes e responde "não
   consegui"), e o FerMedia não guarda bloco incompleto, nem do pendrive nem do disco.
3. **Depois de uma demora, nenhuma leitura terminava mais.** Passados 4 s, o FerMedia pedia o bloco de novo; a interface
   cancelava a leitura em curso e respondia "0 bytes" para ela, com o mesmo número de bloco; o FerMedia tomava isso como
   a resposta do pedido novo, pedia outra vez, e assim por diante. Agora cada pedido tem um número (`seq`) que a resposta
   repete (`proto.rs`), pedir de novo o mesmo bloco só troca o número (a interface continua de onde parou), e resposta de
   pedido trocado não conta.

**E se uma amostra não vier mesmo** (pendrive com defeito naquele ponto):
- ela é pedida por até 6 s, com o último quadro parado na tela (era 4 tentativas em 40 ms);
- depois é dada como perdida e **nada que dependa dela aparece**: as amostras até o próximo quadro-chave nem são lidas; no
  quadro-chave o decodificador recomeça limpo, e os quadros com tempo antes dele (B de GOP aberto, que ainda olhavam para a
  imagem perdida) são decodificados mas não mostrados. Vale para a GPU (H.264, HEVC, VP9) e para o software;
- um erro de decodificação faz o mesmo (antes a amostra era só pulada);
- na sessão H.264 da GPU, uma lacuna em `frame_num` que o SPS não permite (referência perdida) é recusada antes de ir para a
  GPU (`h264.rs`).

O diagnóstico ganhou: respostas velhas ignoradas, amostras perdidas, quadros escondidos até o quadro-chave e recomeços.

**Som dos filmes 5.1/7.1** (`mp3core/src/cinema.rs`). A mistura para dois alto-falantes dividia tudo pela soma dos pesos
(−7,7 dB num 5.1) e punha o canal central, onde fica a fala, a −3 dB. Num filme, com a fala gravada a uns −31 dBFS, ela saía
a ~−29 dBFS, baixa mesmo com o volume em 200 %. Agora, só para fontes com mais de 2 canais (música estéreo não muda):
fala inteira nos dois lados, surround a −3 dB, sem dividir pela soma, um **nivelador** (sobe devagar até +12 dB, desce em
milissegundos numa explosão, não mexe no silêncio nem nas pausas entre falas) e um joelho suave no lugar do corte. A fala
do filme de teste sai a ~−20 dBFS, 9 dB acima. Vale para AAC (MP4 e MKV), AC-3, E-AC-3, Opus e Vorbis.

**Verificado aqui:**
- `mp3core`: arquivo com um buraco no meio do primeiro GOP (H.264 Main e High, HEVC de GOP aberto, VP9): todo quadro que sai
  é idêntico a um do ffmpeg e depois do quadro-chave o vídeo segue inteiro; com a regra antiga o mesmo teste mostra o
  borrão (quadro em 0,40 s diferente do ffmpeg). Fala de filme 5.1 sai acima de −22 dBFS; as misturas 5.1 batem com o
  ffmpeg na mesma receita;
- `fermedia`: sem uma referência, a imagem seguinte é recusada antes da GPU, e do quadro-chave em diante tudo decodifica
  (sem a regra nova, o teste falha);
- QEMU: `test-video-disco.py --pendrive --estol` (novo): no meio do filme o pendrive para 6 s e depois falha 5 vezes; o
  vídeo segue, nenhuma amostra se perde e nenhum bloco falha de verdade (na primeira rodada, antes do conserto 1, um bloco
  falhou 4 vezes seguidas com o som lendo o mesmo pendrive). Também passam os vídeos do disco (H.264, VP8, HEVC), do
  pendrive (H.264 e HEVC), o ritmo (96 e 95 % em duas rodadas; uma terceira deu 86 %, o ruído do QEMU sem aceleração já
  descrito na C22.9), `test-gui`, `test-qemu.sh`, `test-surface`, `test-selfheal`, `test-toque`, `test-install` (nvme) e
  `test-persist`. O teste do pendrive com H.264 não compara mais o tempo do primeiro quadro com a leitura "de antes", que
  é feita no disco do sistema, onde o arquivo não está;
- no host: interface 413, kernel 462, mp3core 86, fermedia 47, hdacore 35, filmcraft-hevc 22; contratos: os mesmos 7 que já
  falhavam, mais o novo `test-c27-7-verde-som.py` (16/16); dois contratos antigos foram atualizados para as esperas novas.

**Não verificado:** nada disto rodou no Surface Go. Se o verde aparecer de novo, o `fermedia-diag.txt` agora diz se foi
leitura (respostas velhas, amostras perdidas) ou decodificação.
