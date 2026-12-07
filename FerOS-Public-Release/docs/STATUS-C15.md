# FerOS C15 — Falhas herdadas corrigidas + ABI única + runtime dividido

Base: C14 (estrutura própria com todo o sistema da C3.201).

## Falhas corrigidas
Todas as falhas conhecidas da C14 (que já vinham da C3.201) foram resolvidas.

### Defeitos reais no código
- **Disco ATA não gravava (raiz caía para RamFs).** `disk-svc` esperava uma IRQ14
  logo depois do comando WRITE SECTORS. No protocolo PIO data-out o dispositivo
  NÃO gera interrupção antes do primeiro bloco, só levanta DRQ; o driver ficava
  parado até o prazo de 3 s e o kernel o encerrava. Agora espera DRQ por polling,
  transfere o setor e aí sim espera a IRQ do setor e a do FLUSH CACHE. Não era
  "lentidão do QEMU/TCG": o erro valeria para qualquer controlador ATA real.
  Resultado no QEMU: NextFS formata, `/` monta em NextFS, e o arquivo gravado no
  boot 1 persiste no boot 2 (77/77 e 78/78 autotestes).
- **Pânico do shell em Configurações.** A barra lateral tinha 10 linhas para 9
  páginas; tocar a 10ª (invisível) levava a `page = 9` e o desenho estourava
  `PAGES[9]`. As linhas agora são `PAGES.len()`.
- **Tela errada em Configurações → Tela.** "Resolução" e "Informações do display"
  mostravam a resolução INTERNA do shell (menor quando a heap limita) como se
  fosse a do painel. Agora mostram `DisplayEnv::panel` (o framebuffer do
  GRUB/UEFI), como a C3.167 pedia.
- **Relógio de áudio podia perder o sincronismo.** O relógio do HDA (mestre desde
  a C3.125) só era aceito se estivesse a menos de 0,4 s da estimativa; uma
  deriva maior (quadro longo, decodificador atrasado) travava a correção para
  sempre. Agora o relógio do som sempre manda, exceto enquanto um pulo (seek) ou
  troca de faixa ainda não chegou ao mixer (`seek_lock`).
- **CSS do navegador somava lados errado.** `margin-left` de uma regra e
  `margin-top` do `style=""` se apagavam (cada propriedade de lado gravava os
  quatro lados). Margem, preenchimento e borda agora são lado a lado.

### Testes e contratos desatualizados (o código tinha evoluído)
- `fer-core`: ordem de `open_windows` (mais recente primeiro), seletor de abertos
  que mantém a aba atrás da janela, janela que recolhe junto com o bloqueio,
  handoff ao fechar (o Arquivos volta vivo), áudio do vídeo que segue tocando com
  outro app na frente (C3.190), faixas de teste curtas demais, pedido de áudio
  não atendido no teste, cartões que saíram da página Tela na C3.167 (as ações
  continuam e são testadas por `settings_card_action`). Quadros dourados
  regravados depois de conferidos visualmente.
- Contratos `c3153` (watchdog assíncrono da GPU, C3.197), `c3175` (nomes da C14
  e `flush_pool`), `c3181` (seek da GPU adiado, C3.199), `c372` (Root Manager
  passa 1983 = 959 + APP_SURFACE), `c3167` (painel físico), `c3148` (fluxo ATA
  corrigido). `c3169` (revertido pela C3.170) foi para
  `tools/contracts/superseded/` com o motivo.

## Próximo passo de unificação
- **ABI de syscalls com fonte única:** `sdk/fer-abi/src/syscall.rs` (`nr` com os
  82 números, `cap` com as capabilities). O kernel reexporta, o `fer-rt`
  reexporta (capabilities em u64 derivadas do catálogo), e um teste do kernel
  confere cada `.equ SYS_*` do `user.S` (achou `SYS_REVOKE`, que agora usa o nome
  do catálogo `SYS_CAP_REVOKE`).
- **`runtime/mod.rs` dividido:** de 2.681 linhas para `mod.rs` (estado
  compartilhado) + `platform`, `disk`, `process`, `kobj_calls`, `group`, `power`,
  `syscall_entry`, `exceptions`. Os caminhos públicos `crate::runtime::*` não
  mudaram. Os contratos leem o módulo inteiro por `tools/contracts/_feros_tree.py`.

## Verificação (QEMU 8.2, TCG, `-machine pc -smp 4`, disco IDE de 16 MiB, e1000)
- `cargo test --release`: **1467 passam, 0 falham** (24 ignorados de propósito).
  Kernel 383, `fer-core` 333 + integrações, `netcore` 88, `fer-abi` 4.
- Contratos: **119/119** (`make contracts` termina sem erro). `make validate`: 18/18.
- ISO: 77/77 autotestes no disco novo, 78/78 no segundo boot (persistência),
  rede por DHCP e a tela inicial depois de desbloquear.

## Ainda pendente
- Ligar os tipos de modelo C3–C7 (`sched::scheduler`, `proc::process`,
  `mem::pmm`/`buddy`) ao mecanismo em execução (`sched::engine`, `proc::task`,
  `mem::frames`).
- Hardware real (Surface Go) não testado nesta etapa.
