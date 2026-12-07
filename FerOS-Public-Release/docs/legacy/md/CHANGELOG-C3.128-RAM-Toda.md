# C3.128 — O kernel usa toda a RAM

## O problema

Até a C3.127 o pool de frames do kernel era **uma faixa só**: a maior faixa de RAM livre **abaixo de 1 GiB**. Em
memória, o pool era um vetor de `bool` com 262.144 posições. O resto da RAM ficava parado:

| Surface Go | RAM | Pool do Fer até a C3.127 | Parado |
|---|---|---|---|
| 4 GB | ~3,8 GiB utilizáveis | < 1 GiB | ~3 GiB |
| 8 GB | ~7,8 GiB utilizáveis | < 1 GiB | ~7 GiB |

O kernel só mapeava em identidade o primeiro 1 GiB (páginas de 2 MiB do `boot.S`). Por isso não conseguia tocar RAM
mais alta, nem para zerar uma página nem para montar uma tabela de páginas.

## A mudança

### Pool de várias faixas (`kernel/src/frames.rs`, novo, puro, testado no host)

- **Todas** as faixas de RAM livre do mapa do GRUB, até **32 faixas** e **16 GiB**.
- O mapa de bits usa 1 bit por página de 4 KiB, 512 KiB no total no `.bss`. Ele substitui o vetor de `bool`, que só
  cobria 1 GiB e ocupava 256 KiB.
- **Continuam fora do pool**:
  - a imagem do kernel;
  - os módulos;
  - a estrutura Multiboot;
  - as faixas **EFI Runtime** (C3.95);
  - a faixa do Surface Go que o relatório EFI mandou preservar, `0x8bcde000..0x8bede000` (C3.84).
- **Falha fechada** (como o planejador do C3.96): se aparecer uma reserva vazia ou invertida, ou reservas demais, o pool
  automático é bloqueado e o kernel usa o pool de reserva do `.bss`. Antes, a lista de reservas podia ser truncada em
  silêncio.
- Faixas sobrepostas no mapa do firmware são fundidas. Com mais de 32 faixas, ficam as maiores.

### Política de alocação (como as zonas do Linux)

- **Páginas avulsas** (tabelas de páginas, heap, imagem dos processos) vêm **de cima para baixo**: primeiro a RAM acima
  de 4 GiB. Uma dica por faixa evita varrer de novo o trecho já cheio.
- **Blocos contíguos** (DMA dos drivers via `SYS_DMA_ALLOC`, memória compartilhada da FerMedia via `SYS_SHM_ALLOC`) vêm
  **de baixo para cima** e **só abaixo de 4 GiB**. O motivo é o Wi-Fi QCA6174: o ath10k usa máscara de DMA de 32 bits, e
  outros dispositivos também só enxergam endereços de 32 bits. Sem bloco livre abaixo de 4 GiB, a resposta é `ENOMEM`.
  O kernel nunca entrega um endereço que o hardware não alcança.
- Ficar com as páginas avulsas no alto deixa a RAM baixa livre para os blocos de DMA.

### RAM alta no mapa de identidade do kernel (`mm.rs`, `init_kernel_paging`)

- A RAM do pool acima de 1 GiB é arredondada para dentro, a blocos de 2 MiB. Depois é mapeada em identidade com páginas
  de 2 MiB, nestas condições:
  - leitura e escrita;
  - **NX**;
  - write-back;
  - **só supervisor**.
- O mapa de identidade fica na PDPT compartilhada (PML4[0]), então vale em todos os espaços de endereço. O Ring 3
  continua sem acesso, porque as entradas não têm o bit U.
- O mapa não pisa no framebuffer, que usa write-combining (C3.120). Se o GiB já tem uma PD, o kernel a reaproveita e só
  preenche as entradas vazias. A janela ACPI/MMIO de `map_kernel_2m` continua funcionando como antes.
- **Ordem segura:** até o mapa de identidade alto estar carregado no CR3 (`high_ready`), o pool só entrega páginas abaixo
  de 1 GiB. As próprias tabelas desse mapa saem da RAM baixa.
- O teto de 16 GiB corta do alto e respeita os blocos de 2 MiB.

### Liberação mais segura

`free_frame` agora para o kernel, em vez de corromper a contagem, nestes casos:
- endereço fora do pool;
- endereço desalinhado;
- página liberada duas vezes.

### Efeito para os apps

`process::heap_pages_for` já dava a cada processo o heap que coubesse na RAM livre. Com o pool cheio, a GUI e o
navegador recebem o heap pedido inteiro mesmo com outros serviços rodando: até 512 MiB, o teto do formato de imagem.
Antes, esse heap era cortado quando o pool de menos de 1 GiB apertava.

## Correções que vieram junto

- **Testes do kernel no host voltaram a rodar** (`make test` / `cargo test` no `kernel/`): 238 passam, 0 falham. Antes
  não compilavam. Os ajustes:
  - `mod arch` agora compila nos testes;
  - o C3.126 deixou `mod shm` incondicional, o que quebrava o build do host-demo; agora tem o mesmo `cfg` dos outros
    módulos;
  - `ipc::send` passou a `pub(crate)`;
  - o helper de teste de syscalls ganhou o braço `ShmAlloc`.
- O teste `rejects_images_that_are_too_big_to_load` ainda usava o teto antigo de 6.144 páginas. O C3.107.2 subiu esse
  teto para 24.576 páginas, então o teste falhava por sobreposição em vez de tamanho. Agora usa o teto atual.
- Novos testes de `SYS_SHM_ALLOC`: exige `CAP_DMA`, recusa ponteiro de saída inválido e recusa tamanho fora de `u32`.
- O contrato `test-c396` passou a reconhecer o planejador novo (`frames::plan`). Ele continua exigindo que as reservas
  EFI Runtime entrem no planejador.

## Testes

- `kernel/src/frames.rs`, 5 testes:
  - mapa parecido com o de um Surface Go de 8 GB (total acima de 7 GiB, faixas acima de 4 GiB, reservas respeitadas,
    alinhamento de 2 MiB);
  - política alto/baixo e nada alto antes do mapa de identidade;
  - DMA nunca acima de 4 GiB;
  - teto de faixas e de páginas, com corte em 2 MiB;
  - falha fechada com reservas ruins.
- Kernel no host: 238/238.
- Contratos: `scripts/test-c3128-ram-toda.py` (21 contratos, ligado ao `make test-c3-contracts`) e todos os anteriores
  passam. Só falham `test-gui`, `test-net` e `test-tls`, porque precisam de QEMU e do build bare-metal, que este ambiente
  não tem.
- Userland: 869 passam e 4 falham. As 4 falhas já existiam: o código do userland é **idêntico** ao da C3.127, e esta
  etapa não mexeu nele. São elas:
  - `css_box_model_parses_shorthands_sides_and_inline_overrides` (netcore);
  - dois testes do shell (`music` e `win`);
  - `golden_frames`.

## O que conferir no Surface Go

O binário bare-metal do kernel **não foi compilado aqui**: o ambiente não tem o toolchain `x86_64-fer`. Na serial, o boot
deve mostrar:

```
[MM-C395] EFI_RUNTIME_RESERVED #0 ...
[MM-C3128] faixa #0 0x100000..0x... (... MiB)
...
[MM-C3128] faixa #N 0x100000000..0x27f800000 (... MiB) — acima de 1 GiB, identidade em paginas de 2 MiB
[MM-C3128] pool: N faixas, ~7800 MiB (~6800 MiB acima de 1 GiB); EFI Runtime excluido; kernel, modulos e MBI tambem
```

Os números são para o modelo de 8 GB; no de 4 GB, o total fica perto de 3.800 MiB. Se aparecer
`pool automatico BLOQUEADO`, o kernel caiu no pool de reserva de 48 MiB: mande a serial.

## Limites

- Os módulos do GRUB (disco, GUI, rede, mídia) ainda precisam ficar abaixo de 1 GiB. O GRUB já os põe lá.
- O teto de heap por processo continua 512 MiB, porque o formato de imagem e o mapeamento antecipado do heap limitam.
  Subir esse teto (heap preguiçoso, por page fault) é o próximo passo natural para o navegador aproveitar mais RAM.
- O kernel continua usando **um núcleo** dos 4 threads do Pentium 4415Y. SMP é a próxima frente para usar a máquina
  inteira.
