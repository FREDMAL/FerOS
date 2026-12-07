# C3.133 — 32 processadores, 32 GiB e relógio sob demanda (TSC-deadline)

Primeira das três etapas pedidas. As próximas: threads no kernel (C3.134) e travas finas com filas por CPU (C3.135).

## Tetos

- **Processadores:** 32 (eram 8). As máscaras por processador são `u32`, e 32 cabe exato. Pilhas, TSS, GDT, IST e
  estado por CPU crescem junto (~2 MiB a mais no `.bss`). `fer.smp=` agora aceita também 12, 16, 24 e 32.
- **RAM:** 32 GiB no pool de frames (eram 16). O mapa de bits passa a ter 1 MiB.

## Relógio sob demanda

**Antes:** um tique fixo de 1 ms (o PIT), que acordava o BSP mil vezes por segundo mesmo parado. Um despertar caía no
próximo tique.

**Agora:**
- **Relógio pelo TSC:** o TSC é medido contra o PIT no boot, e `time_ms` e os prazos vêm dele.
- **Um disparo único por processador**, no modo **TSC-deadline** da APIC (MSR `0x6E0`), programado para o próximo
  evento que importa:
  - fim do quantum do processo que roda ali;
  - prazo do watchdog;
  - primeiro dorminhoco do grupo (e da interface);
  - no BSP, uma conferência a cada 10 ms com a GUI ativa (drena o 8042), ou a cada 100 ms sem ela;
  - teto de 1 s.
- **Onde se arma:** antes de cada `hlt`, antes de cada entrada em Ring 3 e no fim do tratador do disparo. Processador
  ocioso dorme até precisar, e o despertar cai no instante certo.
- O **PIT fica mascarado.** O quantum vira um instante, não uma contagem de tiques.
- **Sem TSC-deadline** (QEMU sem KVM): com `fer.tickless=1`, o timer da APIC em disparo único faz o mesmo papel. Sem
  isso, o PIT de 1000 Hz continua, como na C3.130.
- **No Surface** (Kaby Lake: TSC-deadline e TSC invariante), liga sozinho. A serial diz qual modo está valendo:
  ```
  [TEMPO] relogio sob demanda: TSC (... kHz) + disparo unico por processador (TSC-deadline); PIT desligado
  ```
- **Diagnóstico:** a linha `[SMP] ate aqui` (fim de grupo e a cada 30 s) agora mostra o modo do relógio, quantos
  disparos houve e o maior atraso de um disparo.
- **Saída de emergência:** a entrada nova do GRUB "relógio de tique fixo (fer.tickless=0)".

## Testes (QEMU, kernel e userland compilados de verdade)

- **Kernel no host:** 253 de 253.
- **`make test-qemu`:** os 4 boots passam. O QEMU sem KVM não anuncia TSC-deadline, então ali roda o PIT.
- **Relógio sob demanda** (`fer.tickless=1`, timer da APIC em disparo único):

  | processadores | autotestes | pior sono de 5 ms da interface com um processo girando | MSI | maior atraso do disparo |
  |---|---|---|---|---|
  | 1 | 69/69 | 6 ms | ok | 2 ms |
  | 2 | 69/69 | 7 ms | ok | 2 ms |

  Com 4 processadores simulados num computador de 2 núcleos, o pior sono oscilou entre 7 e 22 ms. O disparo em si
  chegou no máximo 5 ms atrasado; a sobra é a vez dos processadores virtuais no computador real (com o PIT, o BSP
  fica sempre "quente"). No aparelho isso não existe.
- **32 GiB:** QEMU com 20 GiB → pool de 20.356 MiB; com 36 GiB → pool de 32.766 MiB (teto de 32 GiB respeitado).
  69 de 69 autotestes nos dois.
- **32 processadores:** QEMU com 16 e com 32 processadores → `[SMP] 32 de 32 processador(es) trabalhando`, 69 de 69
  autotestes, sem pânico.
- **Contratos:** `scripts/test-c3133-tetos-relogio.py` (15 contratos) e todos os anteriores. `test-c3128` e
  `test-c3129` foram atualizados para os tetos novos.

## O que não deu para testar aqui

**O modo TSC-deadline em si.** O QEMU sem KVM não o emula. A lógica (quando armar, o que conferir no disparo, o
quantum por instante) é a mesma do modo de disparo único testado acima; muda só a escrita no MSR. Se no Surface algo
ficar estranho com o tempo, use a entrada `fer.tickless=0` e me mande a serial.
