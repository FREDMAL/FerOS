# C25 — Dreno de bateria: diagnóstico e correção, página Bateria e testador no Monitor

Pedido:
- analisar o kernel atrás do dreno rápido de bateria e corrigir;
- pôr a Bateria nas Configurações (ícone no menu, saúde da bateria etc.);
- pôr um testador de bateria no Monitor.

## 1. Diagnóstico: o que gastava

O kernel já fazia o principal: relógio sob demanda (sem tique fixo) e repouso fundo dos núcleos (MWAIT C6) desde a
C22.9. O dreno vinha de **muitas acordadas pequenas** e de **dispositivos que nunca economizam**. Cada acordada tira o
pacote do processador dos estados fundos (PC6/PC8/PC10), onde o Pentium 4415Y gasta décimos de watt em vez de watts.

| Causa | Onde | Efeito |
|---|---|---|
| Processador 0 acordando a cada 10 ms para conferir um teclado PS/2 | `runtime::arm_timer`, `group::idle_wait` | 100 acordadas/s, com ou sem tela, mesmo sem 8042 (o Surface Go não tem) |
| Serviços acordando a cada 15–25 ms, cada um num instante diferente | `acpi-svc`, `input-svc`, `net-svc`, `usb-svc`, `audio-svc` | ~250 acordadas/s espalhadas |
| Nada mudava com a tela apagada | todos os laços | a noite inteira no mesmo ritmo; a interface acordava a cada 30 ms |
| Toque lido pelo I2C 50 vezes/s e sensor de rotação 50 vezes/s com a tela apagada | `input-svc` | barramento e processador acordados sem ninguém olhar |
| HWP com EPP 0x40 (puxado para desempenho) | `cpufreq` | qualquer carga leve subia a frequência |
| Economia do rádio Wi-Fi nunca ligada | `athcore::driver` | o QCA6174 escutava o canal o tempo todo |
| Navegador em processo próprio acordando a cada 8 ms, na frente | `apps/browser` | 125 acordadas/s parado, inclusive com a tela apagada |
| Painel e enlace eDP ligados com a tela apagada | `gpu.rs::lights` (só `painel_desligar=1`) | a varredura do painel segura o pacote fora dos estados mais fundos |

Não eram os vilões: o áudio para o DMA no silêncio; a `media-svc` dorme bloqueada; o compositor dorme 250 ms; a luz de
fundo já apaga com a tela; a leitura da bateria é moderada (tomada a cada 2 s, `_BST` a cada 10 s).

## 2. Correções

### Kernel

- **Dica de energia** (`SYS_POWER_HINT`, número 94; bits em `fer_abi::energia`).
  - A interface diz se a tela está apagada, se está na bateria e o modo escolhido.
  - Qualquer processo lê (os serviços leem a cada volta); só a interface (`CAP_POWER`) troca. Bits inválidos dão `EINVAL`.
- **EPP pela dica:** desempenho 0x40, equilibrado 0x80 (o novo padrão), economia 0xC0, tela apagada 0xFF. Cada
  processador regrava o pedido do HWP na próxima saída do repouso, se a geração mudou (`cpufreq::reapply_if_changed`).
- **Acordadas alinhadas** (`sched::energia::coalesce`).
  - O sono de um processo comum termina num múltiplo de uma grade de potência de 2: até 8 ms com a tela acesa e até
    32 ms com ela apagada. Nunca passa de metade do sono pedido.
  - Os serviços passam a acordar juntos, e o processador sai do repouso uma vez por grade em vez de uma vez por
    serviço.
  - A interface e as threads de tempo real (toque, som) ficam de fora.
  - Na simulação com seis serviços nos períodos antigos: 3066 → 1254 acordadas em 10 s (−59%), só com a grade.
- **Processador 0:** confere a cada 100 ms sem controlador PS/2 (antes sempre 10 ms). Com PS/2: 10 ms (50 ms com a tela
  apagada).
- **Medições para o Monitor** (`SYS_ENERGY`, número 95): saídas do repouso por processador e os contadores RAPL do
  processador (pacote, núcleos e gráficos), só nos modelos conhecidos (Skylake/Kaby Lake), como os de residência.

### Serviços, interface e Wi-Fi

O ritmo de quem acorda (contas pelo código, por segundo, parado):

| Quem | Antes (tela acesa / apagada) | Agora (acesa / apagada) |
|---|---|---|
| Kernel, processador 0 (Surface Go, sem PS/2) | 100 / 100 | 10 / 10 |
| Interface | 40 / 33 | 40 / 4 (250 ms; o botão e o toque a acordam na hora) |
| `acpi-svc` (botões) | 40 / 40 | 40 / 20 |
| `input-svc` (toque + sensor) | 50 / 50 | 50 / 17 (toque a 60 ms; sensor parado) |
| `net-svc` parada | 50 / 50 | 25 / 5 |
| `usb-svc` parado | 50 / 50 | 50 / 10 |
| `audio-svc` sem som | 50 / 50 | 50 / 10 |
| Navegador (processo próprio, na frente) | 125 / 125 | 62 / 4 |

Com a tela apagada, o conjunto vai de ~370 para ~80 acordadas/s (fora o navegador), antes da grade comum juntá-las.

- **Wi-Fi:** depois de conectar, a economia da estação é ligada como no ath10k do Linux.
  - Os parâmetros: rádio acordado para transmitir, PS-Poll sem limite, 200 ms de inatividade, modo ligado.
  - O rádio dorme entre os beacons, e o AP guarda os pacotes.
  - Para um roteador que se dê mal com isso, o arquivo `/downloads/sem-economia-wifi.txt` desliga.
- **`acpi-svc`:** acorda a interface pela porta "gui-acorda" quando um botão é apertado (`fer_rt::acorda::GuiWake`).
- **Relógio da interface com a tela apagada:** o passo vai em pedaços de 0,1 s, para que o atraso do bloqueio e o
  testador não andem mais devagar com voltas de 250 ms.
- **Música e vídeo com a tela apagada** continuam no ritmo deles (o custo da música, não desperdício).

## 3. Configurações → Bateria

Ícone próprio no menu (bateria verde com raio), logo depois de Tela.

- **Destaque:** medidor, porcentagem, estado e tempo restante (ou para encher).
- **Saúde:** carga cheia sobre a de projeto, com a palavra (ótima, boa, gasta, fraca) e os Wh. Se o firmware não
  informa o projeto, aparece "não informa", em vez de um 100% falso.
- **Ciclos de carga** (`_BIX`).
- **Consumo agora:** potência que sai ou entra e tensão. Baterias que falam em mAh são convertidas pela tensão.
- **Bateria instalada:** modelo, fabricante, química e tensão nominal, quando o firmware informa.
- **Modo de energia:** Desempenho, Equilibrado, Economia.
- **Economia automática abaixo de 20%** na bateria (ligada por padrão).
- **Desligar o painel com a tela apagada** (experimental): escreve `painel_desligar=1` no `video.cfg`.
- **Testador da bateria:** abre o Monitor.

O driver ACPI (`amlcore::battery`) agora lê do `_BIX`/`_BIF` a unidade, a tensão de projeto, os ciclos e os textos. A
`acpi-svc` manda tudo em `K_BATTERY_INFO` (36 bytes) e `K_BATTERY_NAME`. As escolhas ficam em `/config/energia.cfg`.

## 4. Monitor → Testador da bateria

- **Uso:** "Iniciar teste", usar o aparelho normalmente (fora da tomada), "Parar teste".
- **Medidas:**
  - duração, carga do começo e de agora, energia usada;
  - consumo médio, quanto dura uma carga cheia nesse ritmo e quanto dura o que resta;
  - potência do processador (RAPL) e acordadas por segundo;
  - um veredito para a bateria de ~27 Wh do Surface Go.
- **De onde vem a medida:** da potência que a bateria informa, integrada segundo a segundo. Se a bateria não informa
  potência, da queda da carga (depois de 1 min).
- **Avisos:** avisa se o carregador está ligado.
- **Relatório:** sai em `/downloads/teste-bateria.txt` ao parar e a cada 5 min (se a bateria acabar no meio, fica o
  parcial).
- **Linha nova do Monitor:** "Energia: processador e gráficos X W (núcleos · gráficos) · acordadas N/s · EPP".

## 5. Testes

| Pacote | Resultado |
|---|---|
| `fer-kernel` | 443, com `sched::energia` (EPP, grade, simulação das acordadas, processador 0) e a syscall da dica |
| `fer-core` | 400 (fotos de tela novas: página Bateria e Monitor com o testador), mais os de ponta a ponta |
| `amlcore` | 40: `_BIX`/`_BIF` com unidade, tensão e ciclos; saúde, potência em mWh e mAh |
| `athcore` | 82: comandos de economia do Wi-Fi conferidos byte a byte |
| `fer-rt` | o detalhe da bateria ida e volta |
| Total das suítes rodadas | 1220 passam, 0 falham |

`cargo check` da área de trabalho sem avisos.

## Não testado aqui, e o que falta

- **Nada disto foi medido no aparelho:** aqui não há QEMU nem o Surface Go. Os números da tabela são contas pelo código,
  não medições.
- **Para medir no aparelho:** o testador do Monitor faz isso. Rode 15 min parado com a tela acesa, e 15 min com a tela
  apagada (o relatório parcial cobre). Compare os modos e o painel experimental.
- **No serial, as linhas novas:**
  - `[ENERGIA] tela apagada; EPP 0xff, grade de acordadas 32 ms`;
  - `[ENERGIA] sem controlador PS/2`;
  - `economia do Wi-Fi ligada`.
- **Próximos passos:**
  - Só um processador ocioso deveria armar o despertar dos processos comuns. Hoje todos armam e acordam juntos; com a
    grade comum isso acontece no mesmo instante, mas ainda são quatro saídas do repouso. Mexer nisso é no escalonador
    e pede teste no aparelho.
  - Toque por interrupção (GPIO do painel pela ACPI) em vez de consulta a cada 20 ms.
  - Desligar o painel de verdade por padrão, depois de medir que o religar é confiável.
  - PSR (o painel guarda a imagem e a GPU para de varrer) e RC6 da GPU.

## C25.1 — Atualização presa no primeiro bloco

**Sintoma.** O servidor entregava o bloco inteiro (`bloco 95e8ac50..  1024 KiB`), e o aparelho pedia o mesmo bloco de
novo, com espera crescente (2, 3, 5, 14, 30, 58 s), para sempre.

**Causa.** O cache HTTP da C24 aceitava até 48 MiB e não tinha limite de quantidade. Mas o `/cache` do aparelho fica na
memória e tem 32 MiB e 256 arquivos (cada entrada do cache usa dois). Navegando, o cache enchia o `/cache`. Daí em
diante a `net-svc` não conseguia mais criar ou gravar o arquivo da resposta: o bloco saía cortado ou com erro, o
atualizador descartava e pedia de novo. Além disso, cada bloco de 1 MiB da atualização também ia para o cache, então
mesmo com o `/cache` vazio a atualização enchia tudo no meio do caminho.

O `manifest.txt  nao encontrado` do servidor era outra coisa, e não era erro: o aparelho perguntou "mudou?" (cache
funcionando), o servidor respondeu 304 e o script registrava como 404.

**Correção:**
- `netcore::cache`:
  - no máximo 512 KiB por entrada (os blocos de 1 MiB ficam de fora);
  - no máximo 8 MiB no total;
  - no máximo 64 entradas (128 dos 256 arquivos).
- `net-svc`: se o `/cache` encher ou faltar arquivo livre ao gravar uma resposta, o cache HTTP é esvaziado na hora, e a
  próxima tentativa passa.
- `tools/update/serve.py`:
  - os blocos saem com `Cache-Control: no-store`, e o manifesto com `no-cache`;
  - o 304 aparece como `nao mudou (304): o aparelho ja tinha`.
  - O `no-store` faz um aparelho que ainda roda a C24/C25 (com o defeito) aceitar a atualização sem precisar de cabo,
    desde que ele seja reiniciado antes (o reinício esvazia o `/cache`, que fica na memória).

**Teste novo:** `c25_1_cache_cabe_no_cache_de_verdade`.
