# C22.10 — Compasso: o desenho por quadro do FerOS

Pedido: analisar o desenho por quadro, estudar como Linux, Windows e BeOS fazem e criar uma lógica própria, melhor que
as três.

## 1. O que estava errado na C22.9

Desde a C22.9 só o vídeo segue a varredura do painel (`vpace`). O resto da interface desenhava assim:

| Defeito | Onde | Efeito |
|---|---|---|
| Passo da animação = tempo da volta em **ms** (`time_ms`) | `main.rs`: `dt = now - last` | Cada quadro anda 16, 17 ou 30 ms, sem relação com o instante em que aparece. É trepidação mesmo a 60 q/s |
| Animando, o laço **não dormia** (`wait = 0`) | `main.rs`: cálculo do `wait` | Vários quadros por varredura (só um aparece), processador em 100% |
| Cópia **sem olhar o feixe** | `wait_vsync` opcional (`vsync=1`) | Sem `vsync=1` (o padrão), rasga. Com ele, espera o vblank inteiro: +1 quadro de atraso |
| Dano = **um retângulo só** | `Shell::request_redraw_rect` | Bateria em cima + barra embaixo = um retângulo da altura da tela |
| Nenhuma **previsão de custo** | — | Não dá para começar o quadro "na hora certa" |

## 2. Como os outros fazem

### Linux (Wayland + Mutter + KMS)

- **Relógio por monitor.** Cada monitor tem o seu relógio de quadros.
- **Avisos ao cliente.** O compositor avisa quando o cliente deve desenhar (frame callback) e depois quando o quadro
  apareceu (presentation-time), com a previsão do próximo.
- **Prazo dinâmico** (Mutter, *dynamic max render time*). O compositor começa o mais tarde possível. A estimativa é o
  maior tempo medido nos quadros recentes, mais 2 ms fixos.
  - Problemas conhecidos: o ritmo oscila quando quadros que só mexem o cursor se alternam com quadros cheios; há casos
    de ficar preso a 30 q/s em laptops Intel.
  - O próprio autor sugere, no commit, uma função de "o próximo quadro vai ser pesado", que não existe.
- **Troca de página.** O KMS troca a página no vblank (buffer duplo ou triplo): não rasga, mas custa pelo menos um
  quadro de atraso.
- **Dano.** `FB_DAMAGE_CLIPS` passa os retângulos de dano ao driver como dica.

### Windows (DWM)

- **Composição.** O DWM compõe a área de trabalho uma vez por quadro do compositor, preso ao vblank.
- **Modelo flip.** Os apps entregam buffers no modelo flip, e o DWM compõe direto deles. O atraso mínimo é de um quadro;
  só em tela cheia independente (*independent flip*) chega a menos.
- **Relógio do compositor.** `DCompositionWaitForCompositorClock` é a batida para as animações. O DRR sobe a taxa
  durante toque e caneta.
- **Estatísticas por quadro.** Servem para telemetria; a documentação as indica a frameworks, não a apps.

### BeOS (app_server)

- **Buffer único.** Por falta de memória, o app_server desenhava num framebuffer único: resposta imediata, sem nenhuma
  sincronia com a varredura (rasga).
- **Regiões inválidas.** Viram pedidos `Draw(updateRect)` para cada `BView`, recortados pela região exata
  (`BRegion`).
- **Uma thread por janela** (`ServerWindow`). Não existe relógio de quadros.

### Resumo

| | Linux/Mutter | Windows/DWM | BeOS | **FerOS C22.10 (Compasso)** |
|---|---|---|---|---|
| Relógio de quadros | por monitor | por compositor | nenhum | **um só, para toda a interface** |
| Fase da varredura | evento do flip | vblank | — | **linha do feixe (PIPEDSL), lida a cada volta sem esperar** |
| Prazo para começar | maior tempo recente + 2 ms | fixo (DWM) | — | **custo por área (reta aprendida) + 2σ do resíduo** |
| Quadro pesado depois de leves | erra (usa o maior recente) | — | — | **previsto pela área** |
| Animação calculada para | o instante previsto (se o cliente usar) | idem | o instante do desenho | **o vblank em que aparece, sempre** |
| Quando não cabe | alterna 16/33 ms ou fica preso | idem | — | **cadência estável 1/2, 1/3 com histerese; volta sozinha** |
| Rasgo | não (buffer duplo, +1 quadro) | não (+1 quadro) | sim | **não, com buffer único e sem esperar o vblank inteiro** |
| Dano | dica ao driver | — | região exata | **passadas planejadas pelo mesmo custo** |
| Sabe o que o quadro desenha | não (o cliente desenha) | não | não | **sim: prazo pela origem do quadro (dedo × animação)** |

## 3. A lógica do FerOS: o Compasso (`sdk/fer-core/src/compasso.rs`)

Um único modelo de tempo serve para tudo: quando começar, para qual vblank animar, quando copiar e o que juntar no
dano.

1. **Âncora da varredura.** A fonte é a melhor disponível:
   - a linha do feixe (`PIPEDSL`, `gpucore::scanline`), exata numa leitura de ~1 µs;
   - o contador de quadros lido sem girar: a borda fica entre duas leituras, e o colchete mais estreito vence. O período
     se afina por base longa;
   - sem hardware (QEMU), uma grade de 60 Hz pelo relógio.

   A linha do feixe que para de andar (autorrefresco do painel) suspende o feixe até ele voltar.
2. **Custo por área.**
   - Desenho ≈ a·passadas + b·Mpx; cópia ≈ c + d·Mpx.
   - Mínimos quadrados com esquecimento, mais uma folga de 2σ do resíduo. Um pico raro perde um quadro, em vez de
     inflar a folga de todos.
3. **Prazo pela origem do quadro.** Um quadro por varredura, e o laço dorme entre eles. Como a interface sabe o que
   desenha, o prazo depende da origem do quadro:
   - **Com o dedo na tela**, o quadro começa tarde, com reserva de até ¼ de varredura, para ler o dedo perto da tela.
   - **Na animação solta**, começa com reserva de até ½ varredura. Ela é calculada para o alvo de qualquer jeito: começar
     antes não muda a imagem e absorve picos.
   - **Num toque solto** (sem animação), começa já.

   O alvo fica preso ao quadro agendado, para que acordar 1 ms atrasado não empurre o quadro para a varredura seguinte.
4. **Tempo do alvo.** A animação anda até o vblank em que o quadro aparece, com passos de varredura exatos, em µs. O
   rastro do dedo continua no tempo real (`Shell::set_clock_lead`), para a velocidade do arremesso não mudar.
5. **Cadência estável.**
   - A cadência cai quando o custo típico passa de 92% de uma varredura (3 seguidos).
   - Volta quando fica abaixo de 75% (12 seguidos).
   - Zera depois de 0,5 s parada.
   - Um pico isolado não muda a cadência.
6. **Regra do feixe** (`Compasso::feixe`). Sem buffer duplo, uma faixa `[y0, y1)` pode ser escrita agora se:
   - o feixe está **acima** dela e a escrita chega ao fim antes dele; ou
   - o feixe está **abaixo** dela e a escrita acaba antes de ele dar a volta.

   Fora desses casos, espera só o feixe sair da faixa. Para a tela inteira, isso é o vblank, e a cópia corre à frente
   do feixe. A faixa nunca aparece antes da varredura para a qual foi calculada. É a parte que nenhum dos três tem:
   Linux e Windows pagam um quadro de troca de página, e o BeOS rasgava.
7. **Dano planejado.**
   - `Shell::request_redraw_rect` guarda várias áreas.
   - `compasso::planejar_dano` junta duas só quando a união custa menos que duas passadas (custos aprendidos), com no
     máximo 4.
   - O `RowPresenter` olha só as faixas delas (`set_damage_rects`).

### Ligações

- **`main.rs`:**
  - lê o feixe a cada volta;
  - decide por `planejar` se a volta desenha;
  - `passo_animacao` dá o `dt` até o alvo;
  - `esperar_feixe` faz a cópia (no lugar do `wait_vsync`);
  - `quadro_feito` aprende;
  - o sono vai até o início do próximo quadro (com o dedo na tela, no máximo 2 ms).
- **Vídeo preso ao vblank** (C22.9): continua com o ritmo dele (`vpace` e `ui_gate`). O Compasso só mede.
- **Monitor e `desempenho-agora.txt`:** a linha nova `Compasso:` mostra fonte, erro da âncora, q/s, cadência, perdidos,
  repetidos, passadas, esperas do feixe, erro da previsão, atraso do acordar e custo aprendido.
- **Desligar:**
  - `compasso=0` em `/config/video.cfg`, ou `fer.compasso=0` na linha do kernel, volta ao laço da C22.9;
  - `feixe=0` em `/config/video.cfg` desliga só a regra do feixe.

## 4. Medições

### Simulação (`cargo test --release -p fer-core --test compasso_sim -- --nocapture`)

O mesmo painel (60 Hz, 1200 de 1235 linhas, feixe de verdade), o mesmo custo (±20% e 3% de picos de +8 ms) e o mesmo
acordar atrasado (0 a 1,2 ms), durante 10 s. As colunas:
- **Trepidação:** desvio-padrão, a cada troca de quadro na tela, entre o quanto o conteúdo andou e o tempo que passou
  (0 = movimento perfeito).
- **Atraso:** do valor na tela até a leitura pelo feixe, no meio da tela.

| Cenário | Desenhados | Vistos | Rasgos | Trepidação | Atraso | Processador |
|---|---|---|---|---|---|---|
| Animação, desenho ~5 ms — C22.9 | 1217 | 595 | 590 | 3,71 ms | 11,2 ms | 100% |
| — C22.9 `vsync=1` | 596 | 591 | 0 | 1,97 ms | 23,0 ms | 58% |
| — **Compasso** | **599** | **595** | **0** | **0,01 ms** | **8,6 ms** | **53%** |
| Animação, desenho ~16,5 ms — C22.9 | 510 | 504 | 416 | 6,84 ms | 28,1 ms | 100% |
| — C22.9 `vsync=1` | 313 | 311 | 0 | 6,14 ms | 46,1 ms | 66% |
| — **Compasso** (cadência 1/2) | **295** | **293** | **0** | **4,02 ms** | **17,8 ms** | **62%** |
| Arrasto, ~5 ms — C22.9 | 1217 | 595 | 590 | 3,69 ms | 10,7 ms | 100% |
| — C22.9 `vsync=1` | 596 | 591 | 0 | 1,94 ms | 22,5 ms | 58% |
| — **Compasso** | **588** | **586** | **0** | **1,37 ms** | **22,4 ms** | **53%** |
| Arrasto, ~16,5 ms — C22.9 `vsync=1` | 313 | 311 | 0 | 6,13 ms | 45,6 ms | 66% |
| — **Compasso** | **295** | **293** | **0** | **3,70 ms** | **39,9 ms** | **62%** |

Toque solto (um botão acende numa faixa de 100 linhas), 400 toques, até o feixe ler a faixa pintada:

| | Média | Pior | Rasgos |
|---|---|---|---|
| C22.9 (cópia na hora) | 11,3 ms | 20,8 ms | 40 |
| C22.9 `vsync=1` | 20,5 ms | 35,7 ms | 0 |
| **Compasso** | **12,9 ms** | **22,3 ms** | **0** |

O que os números dizem:
- **Animação:** movimento perfeito a 60 q/s, sem rasgo, com metade do processador e menos atraso que os dois modos
  antigos.
- **Toque:** sem rasgo, com 1,6 ms a mais que a cópia na hora (que rasga 10% das vezes) e 7,6 ms a menos que o
  `vsync=1`.
- **Arrasto com o dedo:** o atraso fica igual ao do `vsync=1`, com 30% menos trepidação e sem rasgo. O modo padrão
  antigo era mais rápido (10,7 ms), mas rasgava quase todo quadro.

### Dano em várias áreas (`perf_monitor`, 1800×1200, Monitor aberto)

| | ms por quadro |
|---|---|
| Quadro inteiro | 2,44 |
| Bateria + faixa embaixo como um retângulo (C22.9) | 2,27 |
| As mesmas duas áreas em 2 passadas (C22.10) | **0,06** |

## 5. Testes

- **`compasso` (9 testes):**
  - fase exata pelo feixe;
  - colchete do contador;
  - custo pela área;
  - prazo e um quadro por varredura;
  - cadência estável que volta;
  - relógio da animação e da entrada;
  - regra do feixe contra um feixe simulado em 4000 faixas aleatórias (nunca rasga, nunca antes do alvo);
  - sem hardware;
  - planejador de dano.
- **`present`:** `c2210_varias_faixas_de_dano_so_olham_as_linhas_delas`.
- **`redesenho_parcial`:** `c2210_duas_areas_longe_viram_duas_passadas_e_o_quadro_fica_igual`. As duas passadas dão o
  quadro pixel a pixel igual ao inteiro, em 1024×768 e 1800×1200.
- **`compasso_sim`:** a tabela acima, com as conferências (zero rasgo, menos trepidação, quase nenhum quadro
  desperdiçado, menos processador).
- **Quadros dourados** (`snapshots`): iguais.
- **Totais:** `cargo test --release -p fer-core`: 390 + testes de integração, todos passando; `gpucore`: 51.
- **Workspace:** `cargo check --workspace` sem avisos. O `feros-x86_64-boot` só compila no alvo bare-metal, como antes.

## 6. Não testado aqui

- **ISO e QEMU.** Este ambiente não tem QEMU nem o `rust-src` que o `-Z build-std` usa, então não gerei a ISO nem
  rodei `test-gui`/`test-toque`/`test-video-disco`. Tudo o que é lógica está testado no host. O `fer-gui` e o
  `display-svc` passam pelo `cargo check`.
- **Surface Go.** Falta confirmar no aparelho:
  - se o `PIPEDSL` anda (o relatório de vídeo da C3.173 já o lê: "varredura a -> b");
  - se a linha `Compasso:` do Monitor mostra "linha do feixe" com "perdidos 0" ao abrir e fechar apps e rolar listas.
- **Se algo der errado no aparelho:**
  - `compasso=0` volta ao laço da C22.9;
  - `feixe=0` mantém o relógio e tira só a regra do feixe.

## Fontes

- Mutter, *dynamic max render time*: https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/1762 e o commit
  592fbee065 ("clutter: Compute max render time heuristically").
- Mutter, oscilação do prazo dinâmico: https://gitlab.gnome.org/GNOME/mutter/-/merge_requests/3074 e
  https://gitlab.gnome.org/GNOME/mutter/-/issues/3113.
- Wayland presentation-time: https://gitlab.freedesktop.org/wayland/wayland-protocols (stable/presentation-time).
- DRM `FB_DAMAGE_CLIPS`: `drivers/gpu/drm/drm_damage_helper.c`.
- Windows, compositor clock: https://learn.microsoft.com/windows/win32/directcomp/compositor-clock/compositor-clock.
- Windows, DXGI flip model: https://learn.microsoft.com/windows/win32/direct3ddxgi/dxgi-flip-model.
- Haiku/BeOS app_server: https://www.haiku-os.org/docs/develop/servers/app_server/graphics.html e
  https://haiku-os.org/documents/dev/windows_and_views_in_the_haiku_app_server.
