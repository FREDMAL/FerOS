# FerOS C17 — Instalador + atualização (A/B, assinada, pela rede) e as três pendências da C16

Base: C16 (modelos C3–C7 ligados ao mecanismo, Configurações reorganizadas).

## 1. Pendências herdadas

### IRQ14 perdida pelo driver de disco (1 boot em 4 do `test-qemu`)
Causa encontrada: na gravação com `FLUSH CACHE`, o controlador às vezes
termina e levanta a IRQ14 **antes** de o driver em Ring 3 voltar a
`drv_irq_wait`. O kernel só aceitava a interrupção na fase `COMMAND`; na fase
`TRANSFERRED` ela era descartada e o driver esperava até o prazo de 3 s, era
encerrado e a raiz caía para RamFs. Agora `on_irq14` aceita as duas fases
(`kernel/src/io/ata_pio.rs`); teste `early_irq_of_the_next_stage_is_not_lost`.

Achado junto: o disco "escravo" fantasma (`disco ATA 1 (escravo): 1 setores`).
O driver respondia ao INFO de um disco ausente com `S_NOT_READY`, que vale 1, e
o kernel lia "1 setor". O INFO de disco ausente agora responde 0, o kernel exige
pelo menos 1 MiB e o IDENTIFY recusa resposta sem modelo ou com menos de 2048
setores. O Instalador deixou de mostrar um "sdb · 1 KB".

### `make test-gui` reescrito
O script esperava mensagens da C3.201 e coordenadas de mouse de telas que
mudaram. O novo (`tools/qemu/test-gui.py`) dirige a interface **pelo teclado**
(o mouse relativo do QEMU perde passos) e se apoia numa linha nova que o Fer
imprime a cada mudança: `[fer] estado: tela Home, app Some(Settings), pagina 2`.
Cobre boot, árvore Root Manager → Fer (caps 0xfbf, com `CAP_BLOCK`), bloqueio,
busca, Relógio, Configurações (páginas pelo teclado), Arquivos (processo
próprio), Instalador live (abas), Navegador, bloquear/desbloquear com o mouse,
painel rápido, menu Energia (Cancelar não faz nada), REINICIAR e, num segundo
boot, DESLIGAR.

Para isso a interface ganhou teclado onde só tinha toque:
- menu **Energia**: setas escolhem, Enter confirma; abre com o foco em
  **Cancelar** (Enter sozinho nunca desliga); com o painel rápido aberto, Enter
  abre o menu;
- tecla **Windows/Super** = início: minimiza o app da frente mesmo quando ele
  roda em processo próprio (Arquivos, Navegador) e fica com todas as outras
  teclas, Esc inclusive;
- **Instalador**: setas/Tab com contorno azul, Enter aciona, Esquerda/Direita
  trocam de aba.

### Surface Go real
**Não testado.** Nada desta etapa rodou no aparelho; não há hardware aqui. O
caminho de instalação no disco interno (NVMe/eMMC) do Surface também não existe
ainda: sem driver, o Instalador mostra o disco (pela PCI) e só faz o **modo de
teste** (instala num disco em memória e confere, sem gravar nada).

## 2. Instalador e atualização

Detalhes em `docs/INSTALADOR.md`. Resumo:

- App **Instalador** com as telas das fotos: abas Instalar | Atualizar no boot
  pela ISO (`fer.live=1`), **só Atualizar** no sistema instalado.
- Instala num disco ATA ou USB: GPT, ESP FAT32 de 300 MiB com GRUB EFI, slots
  `feros/A` e `feros/B`, `grubenv` e uma partição NextFS para os dados.
- Atualiza pela rede (HTTP pelo `net-svc`; qualquer placa que o Fer dirija) ou
  pela mídia, **sem formatar**: manifesto Ed25519, SHA-256 por arquivo e por
  pedaço de 1 MiB; arquivos iguais e pedaços iguais dos arquivos que mudaram
  vêm do slot ativo, só os pedaços diferentes são baixados; gravação no slot
  livre e conferência no fim.
- Cão de guarda de boot no GRUB: boot de teste, confirmação depois de 15 s de
  interface, volta automática ao slot bom e quarentena do que falhou; pânico no
  boot de teste reinicia sozinho.

Peças novas:

| Onde | O quê |
|---|---|
| `sdk/fer-install` | biblioteca sem `std`: GPT, FAT32 (`fatcore::mkfs`), NextFS, manifesto/assinatura, `grub.cfg`/`grubenv`, `Installer`, `Updater`, descrição de discos |
| kernel | `SYS_BLK_INFO`/`SYS_BLK_IO` (discos inteiros, recusa gravar na faixa da raiz montada), `SYS_BOOT_INFO`, `SYS_MODULE_INFO`/`SYS_MODULE_READ`, `CAP_BLOCK` (bit 11), `runtime::bootinfo`, montagem da partição FerOS do GPT |
| `disk-svc` | mestre **e escravo**, INFO (setores + modelo), gravação sem flush + FLUSH separado |
| `fer-core` | `shell/installer.rs` (telas, lógica, teclado), cartão "Atualização do sistema" em Sobre o Fer |
| `apps/shell` | `instalador.rs`: discos ATA/USB/NVMe, mídia pelos módulos do GRUB, rede |
| build | `make update`, `make serve-update`, `make test-install`; a ISO leva `efiboot.img` (GRUB EFI) e `manifest.txt` |

O que **não** foi feito da arquitetura proposta: troca a quente de serviços,
diff binário dentro do pedaço, pacotes com atualização própria, e Wi-Fi no
Surface (o driver do QCA6174 ainda não transmite; a atualização no Surface vai
pela mídia até lá).

## Resultados (QEMU 8.2, TCG; evidências em `docs/evidencias/C17`)
- `cargo test --release`: **1511 passam, 0 falham** (24 ignorados de propósito).
  Novos: `fer-install` (19), instalador na interface (7), menu Energia pelo
  teclado, tecla Windows, IRQ adiantada do ATA, NextFS formatado pelo
  instalador montado pelo kernel. Quadros de referência regravados só onde a
  mudança é intencional (menu Energia com o foco em Cancelar; tela "versão
  disponível" sem a lista de apps por cima).
- Contratos: **119/119**; `make contracts` e `make validate` (18/18) sem erro.
  Atualizados com o motivo: `c3148` (FLUSH virou função própria), `c3160` (a
  lista de pacotes passou para `installer.rs`), `c3163`/`c31654` (bit 11 agora
  é `CAP_BLOCK`).
- `make test-qemu` três vezes (12 boots, `-cpu qemu64` e `-cpu max`): todos
  passam (77/77 no disco novo, 78/78 nos seguintes), **nenhuma** IRQ14 perdida
  nem queda para RamFs. Antes da correção: 1 em 4 execuções.
- `make test-gui` (novo): **59/59**, inclusive REINICIAR e DESLIGAR.
- `test-install.py --update` (ISO velha → disco de 2 GiB → UEFI → rede →
  teste → volta): **26/26**. A versão nova só mudou o `gui.nximg` (25 MB) e,
  dele, 2 pedaços de 1 MiB: **2 097 152 bytes baixados** de um sistema de
  47,5 MB (antes desta etapa terminar baixava o arquivo inteiro, 25 MB).

## Limites conhecidos
- Com 768 MiB de RAM a interface reserva 512 MiB de heap e o navegador em
  processo próprio não cabe (`[TREE] sem memoria para 'web-app'`); o
  `test-gui` usa 1 GiB. O Surface Go tem 4–8 GiB.
- A partição de dados é NextFS v2, limitada a 16 MiB.
- O `grubenv` é gravado pelo Fer no ESP (FAT32) no mesmo lugar, sem cópia
  dupla. Se um desligamento no meio dessa gravação de 1 KiB estragar o bloco, o
  GRUB não lê variável nenhuma e sobe o slot A (sem teste pendente), mesmo que o
  sistema já estivesse no B.
