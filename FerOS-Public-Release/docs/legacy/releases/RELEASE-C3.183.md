# FerOS C3.183 — o navegador não trava mais a interface; a interface que cai volta sozinha

Base: C3.182.

## O que estava acontecendo
- **O navegador e o teclado de toque já rodam em Ring 3.** Os dois fazem parte do programa da interface (`fer-gui`),
  um processo de usuário. Nada deles roda no kernel, e uma falha deles não derruba o kernel.
- **O travamento era a interface parada.** Com o foco num campo de uma página com scripts (a busca do Google, por
  exemplo), **cada tecla rodava o JavaScript da página na hora**, dentro do laço que desenha a tela e lê o toque. O
  teto era de 15 milhões de passos por tecla: até perto de 1 s no Surface. Cada mudança no DOM ainda refazia a página
  inteira, e os timers da página rodavam a cada quadro, até 4 milhões de passos cada. Com o laço parado, tela e toque
  param juntos: parece que a máquina travou.
- **E se a interface morresse, ninguém a trazia de volta.** Um pânico (sai com 101) ou o watchdog do kernel (30 s sem
  ceder o processador) encerravam o processo, e a tela ficava congelada no último quadro, sem aviso nenhum.

## Correções
- **Prazo em tempo real para o JavaScript** (`jscore`). A GUI injeta o relógio, e cada fase tem um limite em
  milissegundos, além do de passos:
  - uma tecla: 50 ms;
  - um toque, clique, envio ou mudança: 400 ms;
  - resposta de `fetch`/XHR: 120 ms;
  - timers: 12 ms por quadro;
  - cada script da carga: 1,5 s.

  O que passa disso é parado ("a página demorou demais e o script foi parado para a tela não travar") e a página
  continua respondendo (testado com um `for (;;) {}` no `input`).
- **Carga em fatias.** Entre um script e outro a carga devolve a tela a cada 60 ms (`Step::Yield`) e continua no
  próximo quadro.
- **Digitação agrupada.** A letra aparece no campo na hora. O script da página só recebe o `input` quando a digitação
  pausa (0,15 s), ou no máximo a cada 0,5 s digitando sem parar. Enter, Esc e qualquer toque mandam antes o que
  faltava.
- **A interface que cai volta sozinha.**
  - O pânico grava o motivo em `/downloads/panico.txt` (sem alocar memória).
  - O kernel recria a interface (até 3 vezes) e passa o motivo no registrador de partida.
  - A interface nova grava `/downloads/gui-reinicio.txt` (vez, motivo e o pânico, se foi um) e mostra um aviso.
  - Os serviços que ela tinha lançado (rede, vídeo, App Server) morrem junto como órfãos, e ela sobe tudo de novo
    como na partida.
- **"Fechar todos" sem animação.** Na tela de apps abertos, todas as janelas somem na hora. Antes cada uma abria e
  saía pela lateral, uma depois da outra. A música, o filme e o vídeo do navegador param, como no X de cada app.

## Validação
- jscore: 24 testes, 2 novos: laço sem fim no `input` parado pelo prazo e a página segue respondendo; carga pesada
  cede a vez e roda todos os scripts. fer-core: navegador (letra na hora, um `input` por pausa, Enter manda o resto)
  e "Fechar todos" sem nenhum quadro de animação. Kernel: codificação do motivo do reinício.
- `cargo check` da GUI, media-svc e net-svc. Contrato C3.183 10/10. O C3.157 foi ajustado: ele exigia a fila animada.
- O reinício da interface (`Ke/kernel.rs`) só compila para o alvo do aparelho, que não deu para gerar aqui: foi
  revisado contra os tipos, mas **não compilado nem testado**. Compile e confira primeiro.
- Falhas antigas inalteradas: fer-core 12, netcore 1, kernel `revoke_validates_the_mask`, contratos
  c3169/c372–c376/c381/c392.
- Não validado no Surface Go.
