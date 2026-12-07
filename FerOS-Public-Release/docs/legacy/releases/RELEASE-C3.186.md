# FerOS C3.186 — o Wi-Fi fora da interface, e a interface sem esperar a rede

Base: C3.185.2.

## O relato
"Quando seleciono a rede e vou colocar a senha, trava tudo."

## O que a investigação mostrou
- **O Wi-Fi de verdade já rodava fora da interface.** Ligar, procurar redes, conectar e o cálculo da senha WPA2 estão
  no `net-svc`, um processo separado, desde as versões anteriores. Na interface ficavam a sondagem do chip na partida e
  uns 40 diagnósticos dos cartões de Ajustes, que leem e **escrevem** no chip: reset da ROM, etapa 2, testes de arena
  de DMA e auditorias de IOMMU.
- **A tela de senha em si é rápida.** Simulei no PC a sequência Ajustes → Wi-Fi → tocar numa rede WPA2 → digitar: abrir
  a senha leva 1,3 ms e cada tecla no máximo 1,8 ms. A lógica dela não trava.
- **Um defeito que encaixa no relato:**
  - A fila de mensagens de cada processo tem 8 lugares, e o `net-svc` passa segundos sem lê-la enquanto executa um
    comando longo do Wi-Fi (ligar carrega o firmware; conectar espera o ponto de acesso).
  - Com a fila cheia, a interface tentava de novo **50 vezes dentro do laço que desenha a tela**, cedendo o
    processador a cada tentativa. Com o `net-svc` calculando, cada tentativa dá a ele uma fatia inteira: são centenas
    de ms de tela parada **por mensagem**.
  - No fim, a interface ainda desligava a rede para sempre ("net-svc nao responde"). Daí em diante, nenhum pedido de
    Wi-Fi saía mais.

## Correções
1. **A interface nunca espera o `net-svc`.** O que não cabe na fila dele vai para uma fila de saída da interface (até
   512 mensagens) e é reenviado no próximo quadro, sem pausa e sem repetição dentro do quadro.
   - Fila cheia não desliga mais a rede: só desliga se o serviço não existir mais (erro `ESRCH`).
   - Perguntas de estado repetidas não se acumulam.
   - Se a fila do `net-svc` ficar 15 s sem andar, o log diz isso.
   - O navegador separado ganhou a mesma correção, porque ele também desligava a própria rede por fila cheia.
2. **O `net-svc` lê a fila enquanto espera o chip.** Cada pausa do driver (`AthHw::sleep_ms`, 1 ms entre consultas)
   guarda as mensagens que chegaram numa caixa local, de até 1.024. O laço atende na ordem quando o comando longo
   termina, então a fila do kernel não enche mais durante o Wi-Fi.
3. **Todo o código do chip saiu da interface**, para o processo novo **`wifi-diag`** (módulo `wifidiag` do GRUB,
   programa 21).
   - A interface não tem mais `ath.rs`, `wifi.rs`, `athcore` nem `wificore`.
   - Ela lança o `wifi-diag` com o número do diagnóstico, ele grava o resultado em
     `/downloads/wifi-diag-resultado.txt`, avisa e sai. O resultado aparece como notificação, como antes.
   - A sondagem da partida também roda nele, e o resumo em Ajustes chega quando ele termina.
   - **Permissões:** arquivos, IPC, PCI e DMA. Sem tela, toque ou energia.
   - **Prazo:** se o diagnóstico travar, a interface o encerra depois de 2 minutos e continua.
   - **Só com o Wi-Fi desligado:** com ele ligado, o chip é do `net-svc`, e dois processos mexendo no mesmo chip é
     perigoso. O cartão avisa "Desligue o Wi-Fi antes dos diagnósticos".
   - Os diagnósticos agora usam as janelas de MMIO do próprio processo, e não as 8 da interface, que o toque e o
     sensor de rotação também usam.
4. **Kernel: "INTx desligado" no QCA6174.** Ao ligar o bus-master do chip, o kernel liga também o bit 10 do registro
   de comando PCI. O driver trabalha por sondagem, então não perde nada, e um pedido de interrupção numa linha que
   ninguém atende não vira uma tempestade que para o sistema inteiro.
   - Agora só a metade do comando é reescrita: a do status apaga bits de erro quando se escreve 1 nela.
   - O Marvell e os outros dispositivos ficam como estavam.
   - Teste `c3186_qca6174_busmaster_also_disables_intx_and_keeps_status_bits`.

## Testes
- Contrato `test-c3186-wifi-fora-da-interface.py`: 11/11.
- Os contratos antigos dos diagnósticos (C3.40 a C3.94) passaram a ler `ath.rs` em `userland/wifi-diag` e o
  despacho no `main.rs` dele.
- Kernel: 341 testes passam (o teste novo de PCI e o da C3.185 entre eles). A falha antiga
  `tree::tests::revoke_validates_the_mask` continua.
- `athcore`: 82/82. `fer-core`: 304 passam, com as mesmas 12 falhas antigas.
- Todos os programas passam no `cargo check`.

## Limites (honesto)
- **Não consegui confirmar a causa no aparelho.** As correções atacam o mecanismo que encontrei no código, a espera da
  interface pela fila cheia, e fecham dois caminhos de hardware que poderiam parar tudo: o chip mexido por dois
  processos e as interrupções legadas.
- Se o travamento continuar, as próximas suspeitas são o DMA do chip, porque sem IOMMU ele enxerga toda a RAM, e o
  próprio kernel. Nesses dois casos, nenhum isolamento de processo protege, e preciso dos registros do aparelho.
- O código do kernel (catálogo, módulo, PCI) não compila aqui, sem `rust-src`. A regra do PCI está coberta por teste no
  PC.
- O vídeo usa o mesmo padrão de "tentar 50 vezes" para falar com o FerMedia. Não mexi porque ele funciona.
