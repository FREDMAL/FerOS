# C3.135 — filas por processador e travas finas

Terceira das três etapas pedidas (C3.133: tetos e relógio sob demanda; C3.134: threads no kernel).

## Filas por processador, com roubo de trabalho

**Antes:** uma fila só para todos os processadores. Quem estava livre pegava o próximo da fila, então um processo
pulava de núcleo em núcleo e encontrava os caches frios.

**Agora:** cada entrada do escalonador tem um processador dono (a "fila" dela), e cada processador gira a sua fila.
- **Ordem da escolha:**
  1. A interface, quando ganhou a vez por um evento, roda no primeiro processador livre, como na C3.131.
  2. Depois, a fila do próprio processador: os processos que rodaram ali por último e os ainda sem dono.
  3. Com a própria fila vazia, o processador **rouba** da fila de outro, e o processo passa a ser dele.
- **Efeito:** cada processo tende a ficar no mesmo núcleo enquanto há trabalho, e nenhum núcleo fica parado com
  trabalho esperando na fila de outro. Quem está rodando nunca é roubado.
- **Diagnóstico:** a linha `[SMP] ate aqui` passou a contar as **migrações entre filas**.
- **Testes no host:** a afinidade e o roubo têm testes próprios: duas CPUs ficam cada uma com o seu processo por 10
  rodadas sem migrar, e só roubam quando a própria fila esvazia.

## Travas finas

**Antes:** a trava global protegia tudo, então até um `write` no console ou um `send` de IPC esperava por ela.

**Agora:** cada estrutura muito usada tem a sua trava curta (`smp::Spin`, que conta as esperas):

| estrutura | trava |
|---|---|
| serial (`kprintln!` e o console dos processos) | própria, com espera limitada: um pânico não deixa a serial muda |
| pool de frames | própria (alocar e liberar páginas) |
| fila de entrada (teclado, mouse, toque) | própria |
| IPC | a trava curta que ele já tinha |

### Syscalls sem a trava global

Estas syscalls agora são atendidas **sem pegar a trava global**:
- `write` no console;
- `send`;
- `recv` que não bloqueia;
- `input_poll`;
- `fb_info`;
- `time_ms`.

São as que a GUI, o `net-svc` e o `media-svc` fazem o tempo todo. Elas usam o mesmo código do caminho completo
(funções comuns aos dois), e um teste no host confere, passo a passo e em dois mundos idênticos, que os dois caminhos
devolvem o mesmo resultado e deixam os mesmos efeitos (console, fila de IPC, eventos).

O caminho volta para a trava só quando precisa dela:
- o `recv` vai bloquear: é repetido no caminho completo, sem perder a mensagem;
- chegou um pedido de morte;
- a interface pediu este processador.

Uma mensagem para a interface ainda toma um processador na hora: os endpoints dela ficam publicados num atômico.

## O que ainda passa pela trava global

- **O escalonador:** a escolha, a volta de cada processo e o dormir.
- **As syscalls pesadas:** arquivos, criar processos e threads, memória de dispositivo, PCI e energia.

Tirar o escalonador da trava (uma trava só dele, com a trava global apenas para arquivos, árvore e morte) é o próximo
passo natural, se você quiser seguir.

## Testes (QEMU, kernel compilado de verdade)

- **Kernel no host:** 257 de 257 (novos: filas por CPU, interface em qualquer CPU, equivalência leve × completo).
- **Autotestes:** com 1, 2, 4 e 16 processadores, por BIOS e UEFI, e com o relógio sob demanda: todos passam (75 a 78,
  conforme o boot). Novo: console e IPC dos processos atendidos sem a trava global.
- **`make test-qemu`:** os 4 boots passam (77/78/78/78).
- **GUI no QEMU** (1 e 4 processadores): as mesmas 7 falhas de antes, sem pânico. Com 4 processadores, depois de uns
  minutos:
  ```
  syscalls sem trava 12485986 (rapidas 12211486 + leves 274500); travas finas: esperas serial 0 frames 0 entrada 243;
  migracoes entre filas 3588
  ```
- **Contratos:** `scripts/test-c3135-travas-finas.py` (18 contratos) e todos os anteriores. `test-c3-contracts`
  (envio autorizado numa função comum) e `test-c3129` (escolha por fila) foram atualizados; o comportamento é o mesmo.
- **Userland:** sem mudanças nesta etapa; os resultados são os mesmos da C3.134.

## O que não deu para testar aqui

O ganho real no Surface: no QEMU sem KVM, os 4 processadores virtuais disputam 2 núcleos reais, e os números de
espera não representam o aparelho. Compare a linha `[SMP] ate aqui` da serial entre a C3.134 e a C3.135.
