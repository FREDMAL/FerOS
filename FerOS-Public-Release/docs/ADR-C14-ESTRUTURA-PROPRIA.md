# ADR-C14 — Estrutura própria do FerOS e migração da árvore C3.201

## Contexto
A árvore C3.201 funcionava (kernel SMP com Ring 3, GUI, rede, mídia), mas
estava organizada segundo o kernel NT (`Ke/Mm/Ps/Ob/Ex/HAL/Io/Fs/nt`) com uma
fachada BeOS (`architecture/`, Kernel Kit, Team, App Server, Media Kit) e um
workspace `userland/` separado. As etapas C1..C13.15 criaram uma árvore nova
(boot/kernel/sdk/system/apps/tools) com um kernel de bring-up, ainda sem
processos, syscalls ou drivers.

## Decisão
1. Uma única árvore: a nova. Todo o código legado entra nela por mapas
   explícitos (`docs/MIGRATION-MAP-*.tsv`), sem cópias paralelas.
2. O kernel é um crate só (`fer-kernel`). Os subsistemas em execução ficam em
   módulos nomeados pela responsabilidade; os tipos de modelo C3–C7 continuam
   ao lado até a unificação.
3. `boot/x86_64` é a imagem do kernel: roda o preflight C13 e entrega para
   `init::kernel_main`. O preflight devolve a APIC ao estado do firmware.
4. Nomes BeOS/NT saem dos caminhos e dos crates (kkit→kobj, Team→Group,
   appserver→fer-window, mediakit→fer-mediagraph, app-server→display-svc,
   nxrt→fer-rt). ABI binária e strings de execução não mudam.
5. Workspace Cargo único; o userland usa o perfil `userland` e o alvo
   `x86_64-fer-user` com `-Z build-std`.

## Consequências
- Um só lugar para cada subsistema e um só comando de build (`make iso`).
- Os contratos estáticos da C3 continuam valendo, com caminhos reescritos;
  os que verificavam a fachada `architecture/` passaram a verificar a
  estrutura própria.
- O LTO entre kernel e imagem de boot exige `#[inline(never)]` nas fases
  pesadas de inicialização e nomes de símbolos de assembly únicos.
