# C3.132 — O botão de energia volta a bloquear; menos picos na "Atualização"

## Botão de energia

**A causa provável:** no Surface, a mesma pressão do botão chega por **dois caminhos**:
- a tecla `E0 5E` que o firmware manda pelo 8042;
- o evento ACPI/GPIO do motor de botões, que o lê a cada 25 ms, então chega dezenas de ms depois.

O primeiro evento bloqueava e apagava a tela. O segundo achava a tela apagada e a **acordava**. Para quem segurava o
tablet, o botão "não bloqueava". Com a GUI dando mais voltas por segundo desde a C3.130, o segundo evento passou a
chegar sempre depois do primeiro.

**A correção** (`fer-core/src/shell.rs`):
- Cada evento de energia leva a origem (tecla do firmware ou motor ACPI). Energia pelo **outro** caminho em menos de
  0,3 s é a mesma pressão e é descartada. Três pressões seguidas pelo mesmo caminho continuam abrindo o menu de
  energia.
- Logo depois de o botão apagar a tela, por 0,5 s, o "eco" da mesma pressão (a tecla soltando, um toque ou movimento
  no vidro) não acende a tela. Só o próprio botão acorda.
- Teste novo: tecla `E0 5E` e, 25 ms depois, o motor ACPI → bloqueia uma vez; soltar a tecla, Enter e um movimento do
  ponteiro logo depois não acordam; uma nova pressão, mais tarde, acorda.

## Picos da "Atualização (rede + animação)"

Desde a C3.130, a GUI dá muitas voltas por segundo (dorme 3 ms com vídeo). O trabalho que é por **tempo**
(varreduras de 100 ms, 25 ms) cai inteiro em uma volta de vez em quando, e essa volta vira um pico. Mudanças:

- **Detector passivo de GPIO** (motor ACPI): lia **todos os ~480 pinos a cada 100 ms**, e cada leitura é uma syscall
  de MMIO. Agora lê uma comunidade de GPIO por segundo, num ciclo de 3 s. Os pinos dos botões conhecidos continuam
  vigiados a cada rodada de 25 ms. O detector só serve para achar botões desconhecidos.
- **Bateria:** montava o relatório inteiro do EC (dezenas de linhas formatadas) **a cada volta** do laço, só para
  contar quantos despejos havia. Agora só conta.
- **Diagnóstico fino:** toda etapa do laço que passa de **25 ms** vai para `/downloads/travadas-curtas.txt`, com as
  30 mais recentes, o nome da etapa e quanto durou. Antes só passava para `travadas.txt` o que passasse de 120 ms. A
  rede e a animação ganharam medição própria ("rede: mensagens", "interface: animacao").

## Testes

- **fer-core:** o teste novo do botão e os testes antigos do botão (três toques abrem o menu, segundo toque acorda,
  E0 5E apaga) passam.
- **amlcore:** 38 de 38, com o teste do detector de GPIO ajustado ao rodízio.
- **Userland:** 871 passam; as mesmas 4 falhas antigas.
- **QEMU:**
  - `make test-qemu`: os 4 boots passam (71 a 72 autotestes).
  - `test-gui.py` com 4 processadores: as mesmas 7 falhas antigas do ambiente, sem pânico. Os testes de bloqueio pelo
    teclado e de energia (cancelar, reiniciar, desligar) passam.
- **Contratos:** `scripts/test-c3132-botao-e-picos.py` (9 contratos) e todos os anteriores. O `test-c3120` foi
  atualizado: a chamada da rede é a mesma, agora medida pelo registro fino.

## Para conferir no Surface

1. **Botão de energia:** uma pressão bloqueia e apaga; outra, depois, acorda.
2. **Monitor com vídeo 1080p:** a "Atualização" deve oscilar menos.
3. **Se ainda houver picos:** me mande `/downloads/travadas-curtas.txt`. Ele diz exatamente qual etapa passou de 25 ms
   e quando.
