# FerOS C11 — x86_64 IDT, Exceptions & Memory Discovery

## Entregue

- IDT x86_64 real: 256 gates de interrupção, carregadas com `lidt`.
- Stubs Assembly para vetores de exceção 0..31.
- Tratamento dos vetores com error code da CPU, com layout padronizado no frame.
- Preservação dos registradores gerais antes de chamar o dispatcher Rust.
- Dispatcher fatal com diagnóstico de vetor, error code e RIP pela COM1.
- Handler fallback para vetores não configurados.
- Parser Multiboot2 limitado, sem heap, com validação de tamanho e limites.
- Extração das entradas do memory map (base, tamanho e tipo).
- Soma e impressão das regiões de RAM disponíveis.
- Scripts únicos na raiz:
  - `make-iso.sh`: compila e gera a ISO.
  - `make-run.sh`: executa a ISO no QEMU e chama o primeiro script se necessário.

## Limitações e validação pendente

- Compilação, validação `grub-file`, geração ISO e execução QEMU não foram
  executadas neste ambiente: Rust, GRUB, xorriso e QEMU não estão disponíveis.
- A IDT é instalada, mas IF permanece desabilitado; IRQs externas não são ativadas.
- O parser só acessa informação Multiboot2 dentro do primeiro 1 GiB mapeado.
- Não há PIC/APIC, timer, page-fault recovery, allocator PMM ligado ao mapa,
  proteção de memória ou multitarefa.
- O frame de exceção cobre o caminho atual de exceções no mesmo CPL; não é
  ainda um mecanismo completo de retorno entre níveis de privilégio.
- Double fault/NMI ainda não possuem IST dedicado.

## Critério de validação no host

Executar `./make-iso.sh` e depois `./make-run.sh`. O serial deve mostrar:
- `Multiboot2 magic`
- `IDT carregada`
- `Memory map entries`
- `Memory Discovery concluida`
- `FerOS C11 inicializado`

Uma exceção fatal deve imprimir vetor, error code e RIP, e então parar a CPU.
