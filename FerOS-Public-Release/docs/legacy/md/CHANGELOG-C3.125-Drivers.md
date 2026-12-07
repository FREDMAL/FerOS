# C3.125 — Drivers: volume, desligar/reiniciar, auditoria do vídeo e relógio de áudio

Passo 6 feito em camadas, sem tentar levar todos os drivers ao máximo de uma vez: primeiro o que estava quebrado
(volume, desligar, reiniciar), depois o áudio como relógio mestre da reprodução. A GPU continua no caminho de
exibição/composição/plano, e o MFX fica para depois.

## Botão de volume

**Causa mais provável** (não dá para reproduzir sem o Surface Go): no Surface Go, os botões de volume chegam de dois
jeitos. Com o firmware no modo antigo, chegam como **teclas emuladas do 8042** (0x130 vol+, 0x12E vol−). Com o modo
ACPI ligado (`SCI_EN`), o firmware **para de emular as teclas** e os botões só chegam pelos **pinos GPIO** que o AML
declara. O motor ACPI da GUI ligava o modo ACPI mesmo quando não conseguia vigiar os pinos de volume (janela GPIO não
mapeada, ou pinos não encontrados). Resultado: os botões ficavam mudos.

- `amlcore::Engine::volume_pins_ok()`: diz se a janela do GPIO está acessível **e** se há pino de volume vigiado.
- `botoes.rs`: depois de ligar o modo ACPI, se os pinos de volume não estão disponíveis, **desfaz o modo ACPI**
  (`set_acpi_mode(false)`), e o firmware volta a mandar as teclas. Se os pinos estão lá, o volume vem pelo GPIO.
- **Diagnóstico:** `/downloads/botoes-1.txt` agora começa com `volume chega por: ...`. A serial mostra
  `[botoes] volume chega por: ...` e, no kernel, `[ACPI] janela GPIO dos botoes ...: mapeada / NAO mapeada`.
- A parte do shell (`Shell::hw_button`) foi testada de novo no host: vol+/vol− mudam o volume como antes.

## Desligar e reiniciar pelo sistema

**Causa:** o kernel só desligava pelas portas de emulador (QEMU/Bochs/VirtualBox), que não fazem nada num PC de
verdade. E o reinício dependia do 8042 e de um triple fault, que alguns firmwares ignoram ou tratam devagar.

Novo `kernel/src/power.rs` (puro, testado no host) + caminhos em `kernel.rs`:

- **FADT lida no boot:** PM1a/PM1b_CNT, SMI_CMD/ACPI_ENABLE, `RESET_REG` com valor, flags e `SLEEP_CONTROL_REG`
  (máquinas *hardware-reduced*). Tudo aparece na serial em `[ACPI] energia: ...` e `[ACPI] reiniciar: ...`.
- **Desligar (S5):**
  1. A GUI avalia `\_S5_` pelo motor AML e chama `\_PTS(5)` se existir (`Botoes::prepare_s5`). Os tipos S5 vão para o
     kernel junto com a syscall (`nxrt::sys::power_s5`).
  2. Sem motor AML, o kernel usa o `\_S5_` que achou no DSDT durante o boot (varredura do pacote `Name(_S5_, Package)`).
  3. Classic ACPI: liga `SCI_EN` se preciso, limpa os status de despertar e escreve `SLP_TYP`, depois
     `SLP_TYP | SLP_EN`, em PM1a e PM1b (a mesma ordem do Linux). Hardware-reduced: escreve no `SLEEP_CONTROL_REG`.
  4. Se a máquina não desligar, ainda tenta as portas de emulador (QEMU continua desligando).
- **Reiniciar:** `RESET_REG` da FADT (quando o firmware declara) → registrador `0xCF9` do PCH Intel (0x02, 0x06,
  0x0E) → 8042 → triple fault.

## Driver de vídeo: auditoria

Tudo que existe do caminho de vídeo passa no host:

| Parte | Testes |
|---|---|
| `gpucore` (preflight do overlay/planos da HD 615) | 17 ok |
| `present`/`display`/plano C3.121 (framebuffer WC, buraco do plano) | 30 ok |
| `yuvplane` + fila de prontos C3.124 | 6 ok |
| vídeo de ponta a ponta (`video_e2e`, `vids_e2e`) | 3 ok |
| contratos `fer-video-driver` | 6 ok |

O driver **em uso** é: `fer-gui/src/gpu.rs` + `gpucore` + framebuffer linear (WC) + plano de vídeo. O crate
`drivers/video_driver` é antigo e não é usado. **O que não existe, de propósito:** decodificação por hardware (MFX)
e modeset próprio. A ordem do passo 6 é exibir/compor bem primeiro. Modeset, decode e áudio continuam em módulos
separados.

"100% funcional" aqui quer dizer: todo o caminho que existe está testado e passando. Só o Surface Go confirma a
imagem de verdade (`make c3-build` e o checklist da C3.121).

## Áudio como relógio mestre

Antes, a posição da faixa (e, com ela, o relógio do vídeo com som) andava pelo `dt` dos quadros. Ela só era corrigida
pela posição do mixer quando passava de 0,8 s de diferença. O mixer, além disso, fica ~80 ms **à frente** do que sai
no alto-falante, porque essa parte ainda está no anel do HDA.

- `hdacore::Driver::queued_secs()`: quanto áudio ainda está no anel, pela posição real do DMA (LPIB).
- `Som::audio_clock()` = posição do mixer − o que ainda está no anel = **o que de fato já tocou**.
- `Shell::music_audio_clock()`: a posição da faixa segue esse relógio a cada volta. Não segue com a faixa pausada,
  durante um arraste da barra, nem logo depois de um pulo (diferença > 0,4 s), para não desfazer o pulo.
- O vídeo com som já usa a posição da faixa como relógio (`Shell::video_clock`). Então o caminho completo é:
  **DMA do HDA → mixer → faixa → quadro de vídeo**. O resync grosso caiu de 0,8 s para 0,45 s.

## Wi-Fi, toque e energia

Não mudaram nesta etapa. Já ganham com a preempção da C3.123: `net-svc` e o driver do QCA6174 são outros processos,
preemptados pelo timer, e a leitura do toque vem antes de qualquer trabalho pesado (pacer). O SMP de verdade (APs
rodando tarefas) continua para uma etapa própria. Hoje o kernel roda as tarefas num núcleo e os APs só sobem.

## Validação feita aqui

- `power.rs` (FADT, `\_S5_`, valores de PM1/SLEEP_CONTROL, aviso da GUI × DSDT): 3 testes isolados ok.
  `sched.rs`: 25 ok.
- `amlcore`: `prepare_s5` avalia o pacote e chama `\_PTS(5)` (38 ok). `hdacore`: o relógio de áudio bate com as
  amostras que saíram de fato, com erro < 10 ms (28 ok). `fer-core`: a faixa segue o áudio real, não desfaz um
  pulo e não anda pausada.
- As 37 telas de referência dão os mesmos hashes de antes. Só as mesmas falhas antigas, que já falham no zip original
  C3.119.2 (música/janelas/snapshot `02_lock_dragging`).
- `fer-gui` compila sem aviso novo. `scripts/test-c3125-drivers.py` (12 contratos) ligado em
  `make test-c3-contracts`. Todos os anteriores passam.
- **Não compilado aqui:** o kernel bare-metal (sem `rust-src`/`x86_64-unknown-none` neste ambiente). Rode
  `make c3-build` e `make test-qemu`. No QEMU, desligar deve funcionar pelo S5 da FADT do QEMU antes de chegar às
  portas de emulador.

## Para conferir no Surface Go

1. Serial no boot: `[ACPI] energia: ...`, `[ACPI] desligar: S5 ...`, `[ACPI] janela GPIO dos botoes ...`.
2. Volume: apertar vol+/vol− e ver `volume chega por:` em `/downloads/botoes-1.txt`.
3. Desligar pelo menu: a serial mostra `[POWER] desligar: S5 SLP_TYPa=...` e a máquina apaga. Se aparecer
   `o S5 nao desligou`, me mande o `botoes-1.txt` e a serial.
4. Reiniciar pelo menu: `[POWER] reiniciar: RESET_REG ...` e a máquina volta ao GRUB.
5. Vídeo com som: a boca e a voz devem continuar juntas mesmo arrastando o dedo (relógio de áudio + fila de prontos).
