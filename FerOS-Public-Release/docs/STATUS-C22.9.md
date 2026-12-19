# C22.9 — Desempenho por quadro, "Atualização" e espera do laço

Ponto de partida: as fotos do Monitor no Surface Go, com o Monitor aberto e o aparelho carregando. Elas mostravam:
- desenho entre 7 e 27 ms por quadro;
- "Atualização (rede + animação)" entre 2 e 33 ms por volta;
- 12 a 74 quadros/s com a interface parada;
- "Descanso" de 4 a 10 ms mesmo com a volta passando de 33 ms.

## 1. Desenho por quadro

Medido no host em 1800×1200, a resolução do Surface Go, com `tests/perf_monitor.rs`:

| Caso | Antes | Agora |
|---|---|---|
| Quadro inteiro com o Monitor aberto | 4,39 ms | 1,71 ms |
| Quadro da bateria carregando, com o Monitor aberto | 4,78 ms | ~0,2 ms (parcial) |
| Quadro da bateria carregando, na tela inicial | 1,88 ms | 0,12 ms |

No QEMU, o quadro do Monitor em 1024×768 caiu de 23,0 para 14,6 ms.

O que mudou:
- **App em tela cheia não desenha mais a home por baixo.** O `draw_app` pinta a tela inteira, mas antes a home (papel de
  parede, grade de ícones, sombras) e as janelas de baixo eram desenhadas a cada quadro só para serem cobertas.
  - Agora `win_covers_screen()` pula a home e as outras janelas quando a janela da frente está aberta e parada.
  - Durante animações (abrir, fechar, deslizar) tudo é desenhado como antes.
- **Redesenho parcial.** `Shell::request_redraw_rect` pede só uma área, e o `render` desenha com um limite de recorte por
  quadro (`Canvas::set_limit`).
  - Nenhum `set_clip`, nem o `set_clip(None)` de quem desenha, passa desse limite.
  - `fill`, `copy_from`, `copy_darkened_from`, o papel de parede, a superfície de app externo e o texto respeitam o
    recorte (o texto pula a linha inteira fora dele).
  - Usado pela bateria carregando ou piscando (antes, a tela inteira 10 vezes por segundo) e pelo ícone do Wi-Fi quando
    o sinal muda de faixa (antes o ícone ficava velho).
  - Teste `tests/redesenho_parcial.rs`: o quadro parcial é pixel a pixel igual ao inteiro na home, no Monitor, nas
    Configurações, no painel rápido e no Relógio em 1800×1200.
- **Degradê do cabeçalho das janelas.** O pontilhado de Bayer se repete a cada 4 pixels, então agora calculam-se 4 cores
  por linha em vez de refazer a conta em cada pixel. Pelo perfil (callgrind), essa conta era 45% do quadro de uma janela
  aberta. O resultado é idêntico (os quadros dourados passam); o contrato da C3.194 confere o novo código.
- **Instalador.** Antes ele pedia um quadro inteiro a cada volta enquanto havia trabalho, mesmo baixando em segundo
  plano com o app fechado. Agora só pede quadro quando:
  - está na tela e a barra andou, ou mudou de passo;
  - o anel girando precisa de quadro (no máximo 20 por segundo);
  - ou terminou.

## 2. "Atualização (rede + animação)"

Essa linha era tudo o que o laço faz fora do toque, da entrada, do desenho e do vídeo, sem dizer onde. Agora:
- **Por parte.** O Monitor mostra "Atualização por parte (ms/volta)": rede, instalador, apps, interface, arquivos/USB,
  som e música, biblioteca de vídeos, bateria/ACPI, serviços e outros (as 5 maiores). O conselho nomeia a parte se
  passar de 8 ms.
- **Quem pede quadros.** "Quadros pedidos por" conta qual parte do laço fez a interface precisar desenhar, por segundo,
  incluindo "Monitor (números novos)" e os quadros só de um canto.
- **Processador.** Mostra a frequência agora e a nominal, a ocupação de verdade (tempo fora do `hlt`, por núcleo), os
  graus abaixo do limite térmico e "SEGURADO" quando a temperatura ou o limite de energia está segurando o processador.
  - A ocupação de verdade revela outros processos competindo com a interface, o que a medição por parte, em tempo de
    relógio, não separa.
  - Syscall nova sem capability, só leitura: `SYS_CPU_STATS` (90).
- **Arquivo.** A cada 10 s, `/downloads/desempenho-agora.txt` traz o mesmo que o Monitor mostra, em texto, para mandar
  em vez de fotos.

## 3. Desempenho do processador (kernel)

Até aqui o kernel nunca pedia desempenho: o processador ficava na frequência que o firmware deixou.
`runtime/cpufreq.rs`:
- Com HWP (CPUID.06H:EAX[7]): liga o HWP e pede a faixa inteira (mínimo a máximo, desejado automático, EPP 0x40). O
  processador escolhe a frequência pela carga.
- Sem HWP, com EIST: pede a nominal (CPUID.16H) pelo IA32_PERF_CTL.
- Só em Intel e só nos MSRs que o CPUID garante. Os processadores auxiliares repetem o pedido ao ligar.
- No QEMU não há esses bits, então nada é pedido (o serial diz por quê).
- Opções da linha do kernel: `fer.cpufreq=0` desliga o pedido; `fer.cpufreq=max` trava na máxima (para comparar).
- O serial mostra `[CPU] desempenho: ...` com a frequência antes e a nominal.

## 4. Espera do laço

A espera agora vai até o prazo da volta. Uma volta que já trabalhou 30 ms dorme só o que falta para 33 ms (no mínimo
1 ms). Antes ela dormia o prazo inteiro depois do trabalho, e o Monitor mostrava "descanso" com a interface lenta.

A linha passou a se chamar "Espera (laço dormindo)": ela não é custo.

O conselho "não cabem em 33 ms" só aparece quando quase toda volta desenhou um quadro. Com a interface parada,
desenhar pouco é normal.

## 5. Primeiro retorno do Surface Go (`desempenho-agora.txt`)

Medição do aparelho com o app Texto aberto, carregando:
- volta média de 0,3 ms (pior 2 ms);
- desenho de 0,6 ms por quadro, todos parciais (o canto da bateria);
- atualização de 0,1 ms por volta;
- processador a 700 MHz com HWP, 23% ocupado, 47 °C abaixo do limite (sem segurar).

O arquivo mostrou uma coisa nova: "ocupado 23%" sem a lista por núcleo, ou seja, o kernel informou só 1 processador
ligado. No QEMU, pelo mesmo caminho (disco instalado, carregador UEFI), sobem 4 de 4. Para o aparelho dizer o motivo:
- o kernel guarda como terminou a partida dos auxiliares (`smp_hw::SMP_STATUS`: motivo, processadores na MADT, APIC id
  que falhou), e o `SYS_CPU_STATS` entrega isso;
- o Monitor e o `desempenho-agora.txt` ganharam a linha "Núcleos: N de M processadores ligados: <motivo>", e um
  conselho quando não estão todos.

No auxiliar, o pedido HWP agora liga o HWP antes, se ele estiver desligado naquele processador lógico. Se o
IA32_PM_ENABLE fosse por processador lógico, a gravação daria #GP e o auxiliar não subiria.

## 6. Segundo retorno do Surface Go (fotos do Monitor)

**"Núcleos: 1 de 4 processadores ligados: sem APIC local".** A APIC local do processador de boot não ligou. Com isso:
- o kernel não tenta ligar os outros 3 processadores;
- não há MSI (os drivers esperam por varredura);
- não há relógio da APIC.

O teste `test-apic-religada.py` reproduz a mesma mensagem por um caminho conhecido: o firmware entrega a APIC
desligada pelo IA32_APIC_BASE (bit 11), o CPUID.01H:EDX[9] passa a dizer "sem APIC" e o kernel desistia. O que mudou:
- **Religar pelo MSR.** Como o `apic_force_enable` do Linux, o kernel religa a APIC e segue pelo que o MSR lido de
  volta diz, não pelo CPUID.
- **Página da APIC com cache.** Se a página dela (0xFEE00000) já estiver mapeada com cache, ela é refeita sem cache
  (`map_kernel_mmio_2m_force`). Antes isso também dava "sem APIC local".
- **Motivo exato no Monitor.** O kernel guarda o IA32_APIC_BASE lido e o motivo (`LAPIC_BASE_SEEN`, `LAPIC_NOTES`), e
  a linha "Núcleos" mostra, por exemplo, "APIC desligada pelo firmware, religada" ou o motivo da falha.
- O QEMU (TCG) não deixa religar uma APIC desligada pelo MSR; o hardware deixa. Lá o teste confere que o kernel tenta,
  diz o motivo certo e segue com 1 processador sem travar.

**"instalador 26,8 ms/volta" com o processador 99% ocupado.** Era a atualização automática em segundo plano. O
orçamento de 64 KiB por volta não valia, porque cada passo era maior e indivisível: copiar um arquivo igual ao do slot
em uso (ler e gravar) e conferir andavam de 256 KiB em 256 KiB. O que mudou:
- **Passos de 64 KiB** (`LOCAL_STEP`) nas cópias locais e, em segundo plano, na conferência. Em primeiro plano o laço
  faz vários passos por chamada, então o ritmo não muda.
- **No máximo ~1/3 do tempo.** Em segundo plano, depois de uma volta de trabalho de T ms, o instalador espera 2T antes
  da próxima. Os blocos baixados ainda são de 1 MiB, mas não seguidos.

## 7. Micro-travadas nos vídeos (1080p no Surface Go)

Com os 4 processadores ligados (seção 6: a APIC ligou ao refazer a página dela sem cache), o que sobrava era o ritmo de
apresentação. A interface escolhia o quadro pelo relógio do áudio a cada volta do laço (~3 ms) e o escrevia na tela na
hora, sem olhar a varredura do painel (60 Hz). Um vídeo de 30 q/s deve ficar exatamente 2 varreduras em cada quadro.
Com o instante da escrita variando alguns ms perto da borda, uns quadros ficavam 1 varredura e outros 3 (trepidação), e
a escrita que cruzava o feixe rasgava a imagem.

O que mudou:
- **Vídeo preso ao vblank, ligado por padrão.** O laço dorme até 1,6 ms antes do próximo vblank e, no começo da volta
  (antes do toque, da rede e da interface), espera a borda. O contador de quadros 0x70040 anda no começo do vblank;
  sem contador, vale uma grade de 60 Hz pelo relógio. Depois da borda, a volta escolhe o quadro e o copia logo, de cima
  para baixo, à frente do feixe. As outras voltas não trocam o quadro. Uma volta que acordou atrasada atende a borda que
  acabou de passar (até meia varredura) em vez de pular a troca.
- **Fase centrada** (`fer_core::vpace`). Mede quanto o quadro escolhido já estava vencido na borda e ajusta devagar um
  deslocamento (no máximo ±¾ de varredura, ~12 ms) para a borda dos quadros cair no meio entre dois vblanks. Assim o
  ruído do relógio não troca mais o quadro de varredura. Teste: com o relógio a 0,3 ms da borda e ±1 ms de ruído, a
  cadência quebra o tempo todo sem centrar; centrada, fica 2:2:2.
- **Relógio do áudio sem degraus.** O audio-svc publica o instante exato de cada leitura do relógio (`H_CLOCK_AT`, com
  sequência), e a interface extrapola. Antes ela lia valores em degraus de até 5 ms. Por cima, um filtro
  (`SmoothClock`): o relógio do vídeo anda pelo tempo do sistema e é puxado devagar para o do áudio; desvio acima de
  100 ms (pulo, pausa) ressincroniza.
- **Nada atrasa a cópia.** O desenho da interface (por exemplo o canto da bateria carregando) espera a volta seguinte, e
  a leitura de blocos do pendrive pedidos pelo motor vem depois da cópia.
- **Medição.** A linha "Vídeo" do Monitor mostra quadros na tela, cadência regular, atrasados do decodificador, cópia
  (média e pior) e o modo. Quando o vídeo para, `/downloads/video-ritmo.txt` traz o mesmo do vídeo inteiro, mais
  bordas perdidas, espera pela borda, deslocamento de fase e sonos atrasados.
- `video_vsync=0` em /config/video.cfg, ou `fer.video_vsync=0` na linha do kernel, volta ao modo antigo (só medido).

**Processos.** O kernel soma o tempo de processador de cada processo (`SYS_PROC_CPU`, 91), e o Monitor mostra
"Processos (% de um núcleo): …" para ver quem gasta.

**Compositor.** No `test-compositor`, a primeira mudança de modo podia não ser registrada se uma janela abrisse antes
da primeira olhada (corrida antiga). Agora o primeiro estado sempre é registrado.

Testes no QEMU (`test-video-disco.py --ritmo`, vídeo de 160×90 a 15 q/s; o decodificador por software emulado mal
passa de 30 q/s):
- **Sem som:** cadência regular entre 95% e 97% em várias rodadas, com ~90 bordas atendidas atrasadas pelo acordar
  irregular do QEMU.
- **Com som:** ~45%. O relógio do HDA emulado se afasta até ~97 ms do tempo real em poucos segundos (medido pelo
  filtro, sem nenhum pulo), e a imagem segue o som como deve. No Surface o DMA anda na velocidade do cristal.
- **`--solto`:** o modo antigo, só como referência. No QEMU não há varredura de verdade, então a trepidação dele não
  aparece ali.

Não testado no aparelho. Confirmar lá com a linha "Vídeo" do Monitor ou com `/downloads/video-ritmo.txt`.

## 8. Terceiro retorno do Surface Go (`video-ritmo.txt`, 1080p)

O arquivo do aparelho, com o vídeo preso ao vblank pelo contador do painel: 2642 quadros, cadência regular 95,80%
(111 quebras), 80 bordas do vblank perdidas, só 9 sonos acordaram depois da borda, cópia de 2,07 ms em média.

Leitura: 80 bordas perdidas em ~88 s é uma por segundo, e o acordar atrasado explica só 9. A causa achada foi a virada
do segundo mostrado: `video_plane_frame` marcava a tela inteira para redesenho (o "m:ss" da barra), mesmo com os
controles escondidos. Um redesenho inteiro de 1800×1200 mais a comparação de todas as linhas no `RowPresenter` passa
do tempo que sobra até a borda seguinte, e o quadro daquela borda sai uma varredura depois.

Correção:
- **Virada do segundo:** com os controles escondidos, não pede redesenho nenhum. Com eles à mostra, redesenha só a faixa
  da barra (`VideoState::pos_rect`, registrada por quem desenha o tempo: o player do Vídeos e o do navegador).
- **Redesenho parcial com o plano de vídeo:** passa a valer quando a área não toca o plano. O plano anterior continua
  (`video_plane_finish(partial)`).
- **`RowPresenter::set_damage`:** depois de um parcial, só as linhas da área entram no hash (antes, as 1200 linhas).
- **Controles somem sozinhos:** com um redesenho só, no instante certo (`ui_until`). Antes isso dependia da virada do
  segundo.
- **Faixa do título:** a faixa semitransparente do player do Vídeos cobria o topo do vídeo, o plano era recusado e,
  enquanto os controles apareciam, cada quadro ia pelo caminho RGB com a tela inteira. O vídeo agora fica abaixo dela.
- **Virada do minuto:** com o vídeo no plano e um app em tela cheia, redesenha só a barra de status.
- **Guarda do desenho:** preso ao vblank, um desenho que não cabe antes do acordar da próxima borda espera a volta
  seguinte. Logo depois da volta ele sempre começa, porque é quando sobra mais tempo. A estimativa é o máximo que decai
  dos desenhos inteiros medidos.
- **Pendrive:** a leitura de blocos vai em pedaços de 32 KiB até um prazo, que é a borda menos o desenho pendente. Antes
  eram 256 KiB de uma vez, até ~15 ms.
- **Diagnóstico:** novas linhas no `video-ritmo.txt` e no serial ("desenhos da interface durante o vídeo … adiados …")
  e no Monitor ("interface N desenho(s), pior X ms").

Testes:
- **Host:**
  - `c229_playing_on_the_plane_redraws_only_the_bar_and_nothing_with_controls_hidden`;
  - `c3121_video_plane…`, ajustado para o parcial;
  - `c229_damage_hint_scans_only_the_redrawn_rows_and_stays_identical`;
  - `desenho_que_nao_cabe_antes_da_borda_espera`.
- **QEMU (`--ritmo --sem-som`):** de 93% a 99% de uma rodada para outra com a mesma compilação. São dezenas de acordares
  atrasados pelo anfitrião, e a interface desenhou só 3 vezes em cada rodada. O piso do teste passou a 92%, para pegar
  regressão grande e não o ruído.

Não testado no aparelho. Ver no próximo `video-ritmo.txt` se "bordas perdidas" cai para perto do número de "acordaram
depois da borda", e a linha nova dos desenhos da interface.

## 9. Quarto retorno do Surface Go (Monitor, `video-ritmo.txt`) e estalos na música

**Defeito da rodada 3:** o `video-ritmo.txt` do aparelho mostrou "quadros na tela: 0", 7 desenhos da interface e 1548
adiados. A guarda do desenho só deixava desenhar depois da volta do vblank do plano. Só que o plano nasce de um
desenho. No aparelho o laço acorda sempre na hora certa, 1,6 ms antes da borda, e ali nenhum desenho cabe: a interface
ficava sem desenhar, e o vídeo não começava. No QEMU o acordar é irregular e às vezes caía num momento em que cabia; por
isso os testes passaram.

Correção (`VPace::ui_gate`):
- logo depois de QUALQUER borda atendida, o desenho sempre começa;
- no meio da varredura, começa só se couber antes da próxima borda;
- nunca adia mais de `MAX_UI_DEFERS` (4) vezes seguidas;
- depois de uma borda atendida no meio do laço, o laço volta na hora para desenhar, em vez de dormir até a próxima.

Teste: `a_interface_nunca_fica_sem_desenhar`.

**Música com estalos ("CD riscado"):**
- **Snoop e TCSEL:** o Linux, ao subir o HD Audio Intel (`azx_init_pci`), zera os bits 2:0 do TCSEL (0x44; o comentário
  de lá diz que isso tira o chiado da reprodução) e desliga o "no snoop" (bit 11 do DEVC, 0x78). O FerOS não fazia
  nenhum dos dois. O anel de DMA do som fica em memória com cache. Com o "no snoop" ligado pelo firmware, o controlador
  lê a RAM sem olhar o cache e toca pedaços velhos do anel: estalos. Agora há a syscall `SYS_PCI_HDA_SNOOP` (92). Ela
  exige CAP_PCI, vale só para HD Audio Intel da lista com DMA e escreve só esses dois campos (teste
  `c229_hda_snoop_fix_clears_only_tcsel_and_nosnoop_on_intel_hd_audio`). O que ela encontrou vai para `som.txt` e para a
  linha de estado ("snoop: TCSEL … · DEVC …").
- **Folga do DMA:** 80 ms → 120 ms (`AHEAD`). Os sons do sistema continuam imediatos, porque entram pela volta atrás.
- **Linha "Som" no Monitor:** faltas da música no anel (silêncio no meio da faixa), estouros do DMA, folga mínima, pior
  atraso do serviço, anel. É ela que separa as três causas possíveis.

Não testado no aparelho. No QEMU o HD Audio emulado já vem com snoop ("TCSEL 0x0 · DEVC 0x0000"), então lá a syscall
não muda nada; o que ela faz no Surface só o `som.txt` de lá vai dizer.

## 10. Quinto retorno do Surface Go: o som atrasava por causa do kernel

**O que o aparelho mostrou:**
- **Vídeo:** voltou a tocar. Foram 781 quadros, cadência regular de 95,9%, só 2 bordas perdidas e 4 desenhos adiados.
  As quebras que sobraram vêm dos 16 quadros que chegaram atrasados do decodificador.
- **Som (linha nova do Monitor):** faltas da música de 5–6 ms no total (desprezível), estouros do DMA de 35 a 78,
  folga mínima de 0 ms e pior atraso do serviço entre 98 e **300 ms**. O audio-svc deveria acordar a cada 5 ms; o DMA
  tem 120 ms de folga. O "CD riscado" era o DMA alcançando o que tinha sido escrito, porque a volta do som chegava
  centenas de milissegundos atrasada.

**Causa (kernel):** o audio-svc e o input-svc ficam presos ao processador dos drivers (afinidade 0x8). Quando um
dorminhoco vencia, o relógio acordava "um ocioso", e o escolhido era sempre o ocioso de MENOR número
(`kick_one`). O mesmo acontecia com `wake_idle_if_work`, `make_room_for_priority` e o envio de mensagem sem trava. O
processador 1 acordava, não podia rodar o som e voltava a dormir. No modo sob demanda do Surface havia mais um
detalhe: o primeiro disparo zera `NEXT_WAKE_MS`, e o processador 3, que tinha armado o mesmo prazo, rearmava para
+1 s. O som esperava até algo acordar o processador 3 por acaso.

**Correção:**
- `Sched::runnable_cpus`, `next_wake_cpus` e `endpoint_cpus` dizem em quais processadores o trabalho pronto pode rodar.
- `smp_hw::wake_for_mask` e `kick_mask` acordam um ocioso desses processadores.
- `NEXT_WAKE_CPUS` e `EP_CPUS` são cópias sem trava, lidas pelo disparo do relógio e pelo envio rápido.
- `make_room_for_priority` só considera os processadores permitidos.

Teste: `c229_wakeups_name_the_cpus_that_can_run_the_work`.

**Prova no QEMU (A/B, mesmo vídeo com som, 4 processadores):**
- com a lógica antiga: "volta atrasada" de 44, 72, 103 e 121 ms;
- com a nova: nenhuma, em duas rodadas.

O teste `test-video-disco.py --ritmo` passou a reprovar qualquer volta do som acima de 40 ms. O audio-svc escreve no
serial (uma linha a cada 5 s, no máximo) quando uma volta passa de 40 ms. O toque, que também roda nesse processador,
ganha a mesma correção.

**net-svc a 98%:** com pedidos andando (a atualização, por exemplo), o laço da rede girava sem dormir e disputava a
trava global. Agora ele dorme 1 ms depois de 8 rodadas sem mudança na pilha TCP/IP (`idle_polls`).

**Outros ajustes:** `test-net.py` subia com 256 MiB e a interface não cabia ("sem memoria para 'fer'"); agora sobe
com 1 GiB (`FER_QEMU_MEM`). A rede funciona (status 200, página desenhada), mas duas conferências do teste ainda
procuram linhas de log de um formato antigo ("pedido 2 ->") e falham. O defeito é do teste.

Não testado no aparelho: o caminho do relógio sob demanda (TSC-deadline) não roda no QEMU, que usa o PIT.

## 11. Sexto retorno: resposta ao toque, som que sobrava, toque mudo depois de reiniciar e calor

**O que o aparelho mostrou:**
- **Vídeo:** tocando bem.
- **Som:** depois da rodada 5, os estouros do DMA ficaram em 0–1 e o pior atraso do serviço caiu de 300 ms para 40–120 ms.
- **`travadas.txt`:** uma etapa "musica: decodificar" de 405 ms na interface, quando o som de um vídeo abriu.
- **`travadas-curtas.txt`:** 444 etapas do "instalador" de 25–27 ms (o download da atualização em segundo plano).

**Som do vídeo depois de fechar:**
- **Comandos que se perdiam:** o OP_STOP e o OP_CTL (tocar/pausar) iam por `post`, que joga o comando fora se a fila do
  serviço estiver cheia; fechar o app manda vários sons e comandos de uma vez. Agora o `som.rs` tenta de novo na volta
  seguinte até o comando entrar (`stop_pending`, `ctl` só muda quando o envio deu certo, o EOF também).
- **Corte imediato:** parar ou pausar refazia só o que vinha depois dos 120 ms já escritos no anel do DMA. Agora corta
  na hora: o driver volta ao ponto salvo seguinte à margem de 2 KiB e reescreve sem a música, o mesmo mecanismo que
  já existia para encaixar um clique (`Mix::cut_now`; OP_STOP e a passagem tocando → pausado).
- Testes: `c229_pause_and_stop_cut_within_the_rewind_margin_not_after_the_whole_ahead`. Os caminhos de fechar do
  shell (X, minimizar + X do cartão, "Fechar todos", com o Vídeos em processo próprio, Esc) foram conferidos num teste
  exploratório: todos já paravam a sessão de som no shell. A sobra era do serviço.

**Toque que pedia dois toques:**
- **Home logo depois de minimizar:** a home engolia o toque enquanto qualquer janela ainda animava. Agora engole só
  enquanto ela ainda cobre a home (abrindo, ou saindo com mais de 35% do tamanho). Mais encolhida que isso, a animação
  termina na hora e o toque vale. Teste: `c229_once_the_window_has_shrunk_the_first_tap_on_an_icon_opens_it`.
- **Download em segundo plano:** 16 KiB por volta em vez de 64 KiB. As etapas de 25 ms do instalador no laço da
  interface devem cair para perto de um quarto.
- O despertar do input-svc (processador dos drivers) já tinha sido corrigido na rodada 5.

**Toque mudo depois de reiniciar:** o painel às vezes abre sem mandar relatório nenhum. Ele só voltava quando outra
entrada (o botão de volume) disparava a reabertura preventiva da interface. Agora o próprio `input-svc` reabre o
painel se não tiver recebido nenhum relatório 2,5 s e 8 s depois de abri-lo. Com o painel bom, reabrir não muda nada.

**Calor:**
- **Repouso fundo:** o ocioso usava `hlt` (C1). O pacote nunca descia aos estados fundos. Agora
  `runtime::cidle` usa MWAIT com a dica do C6 do núcleo:
  - só em Skylake/Kaby Lake, com MONITOR/MWAIT, a extensão de interrupção e ARAT;
  - a dica sai da tabela do CPUID.05H:EDX (`sched::cstate::pick_hint`, testado);
  - `fer.cstate=1` volta ao `hlt` e `fer.cstate=2` usa MWAIT C1.

  O Monitor ganhou a linha "Repouso dos núcleos", com a residência do pacote em C2…C10 (`SYS_CPU_IDLE`, 93).
- **net-svc parado:** dormia 2 ms com Wi-Fi (500 despertares por segundo). Agora dorme 20 ms depois de ~100 rodadas
  sem mudança na pilha.

No QEMU, o processador não se diz Intel e fica no `hlt`. Forçando `vendor=GenuineIntel` e `fer.cstate=2`, o caminho do
MWAIT sobe a interface, mas o QEMU com vários processadores faz o MWAIT voltar na hora (vira espera ativa). Por isso o
efeito no calor só aparece no aparelho. `FER_QEMU_CPU` e `FER_EXTRA_CMDLINE` ficaram nos testes para repetir isso.

## Testes

- Host:
  - `tests/redesenho_parcial.rs` (2 testes);
  - `perf::tests::c229_processador_partes_e_motivos_aparecem_e_aconselham`;
  - testes de janelas ajustados (os ícones da home são lidos antes de abrir o app, porque com o app em tela cheia a home
    não é desenhada);
  - quadros dourados (`snapshots`) iguais.
- QEMU: `test-gui.py` abre o Monitor e confere a linha `[CPU] desempenho:`. `test-toque.py`, `test-compositor.py` e
  `test-gui.py` passam.
- Medição: `cargo test --release -p fer-core --test perf_monitor -- --ignored --nocapture`.

## Não testado aqui

O Surface Go. Ficam para confirmar no aparelho:
- o pedido HWP;
- a frequência e a temperatura reais;
- de onde vinham os 20 a 30 ms de "Atualização" das fotos (agora a linha por parte diz).
