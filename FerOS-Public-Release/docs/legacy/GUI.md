# Fer — Interface gráfica Fer (v0.5.0)

Porte parcial do shell **Fer** (pacote `fer-shell_16.zip`) para o Fer. Escopo honesto:

| Portado | NÃO portado |
|---|---|
| Tela de bloqueio (hora/data reais do RTC, deslizar para cima, Enter/Espaço/↑) | Conteúdo dos apps (só o Relógio), Terminal |
| Tela inicial: grade de ícones com animação, busca com acentos, rolagem | Wi-Fi e Bluetooth **reais** (o botão existe, mas o toast diz que não há driver), bateria, áudio |
| Cursor por software, teclado US, mouse PS/2 | Layout ABNT2, fuso horário, fontes completas (só subconjuntos) |

O zip enviado estava **incompleto** (faltava `src/guest.rs`), então o porte parte do que existia; não são as ~26k linhas originais.

## Pipeline

```text
GRUB (gfxmode 1024x768x32, module2 /boot/gui.nximg gui)
  └▶ kernel: mbinfo (fb + módulo) → image::parse (valida NXIMG1) → process::build_image_space
        └▶ Root Manager (Ring 3, endpoint 1; FS|IPC|SPAWN|FB|INPUT|POWER)
              └▶ spawn(16, caps=FS|IPC|FB|INPUT|POWER (47), mask=1) → fer (filho, profundidade 1)
                    fb_info → loop { input_poll; update; render; present_ex(rot, brilho); sleep_ms }
```

## Userland (`userland/`, workspace separado)

* `nxrt`: runtime `no_std` (entrada, alocador por classes de tamanho, wrappers das syscalls 14–20).
* `fer-core`: lógica e desenho (`gfx`, `anim`, `icons`, `shell`, `calendar`, `keymap`, `wallpaper`), testável no host; usa `fontdue`.
* `fer-gui`: binário. Alvo `x86_64-fer-user.json` (SSE/SSE2, PIC — a imagem fica em 512 GiB, fora do alcance de relocação estática), `link.ld` com 3 PT_LOAD, `build-std`.
* `scripts/build-userland.sh` compila e empacota em `build/gui.nximg` (~370 KiB); `scripts/build-iso.sh` o inclui na ISO.

## Animação de boot (v0.8.0)

`bootanim.rs`: núcleo pulsante, dois cometas com rastro, barra e porcentagem (porte do exemplo `minifb` enviado). A barra é **um relógio**
(~6,7 s), não o progresso real; tecla ou clique pula. Roda quando a GUI inicia.

## Janelas, abas e apps abertos (v0.7.0)

| Gesto | Efeito |
|---|---|
| Tocar num ícone / Enter na busca | abre o app numa janela que cresce do ícone |
| `<` no cabeçalho, Esc, borda esquerda → direita, arrinha para cima | minimiza (o app continua aberto) |
| X no cabeçalho | fecha o app |
| Deslizar para os lados na tela inicial | Hoje ⟷ apps ⟷ apps abertos |
| Aba "Aplicativos abertos": cartão / X / Fechar todos | reabre / fecha / fecha todos |

Só o **Relógio** tem conteúdo; os outros apps mostram "ainda não foi portado". Código: `userland/fer-core/src/shell/win.rs`.

## Configurações rápidas (v0.5.0)

Arraste a barra de status para baixo (ou Tab); Esc/Tab fecha. Botões: Wi-Fi, Bluetooth, Rotação, Bloquear, Reiniciar, Desligar + Brilho.

| Controle | O que faz de verdade |
|---|---|
| Desligar / Reiniciar | syscall 24 `power` (precisa de `CAP_POWER`); confirmação com cancelar. Desliga em QEMU/Bochs/VirtualBox; em hardware real só para a CPU (sem ACPI) |
| Brilho | escurece o quadro por **software** (10–100 %); não controla o backlight |
| Rotação | gira o quadro e o mouse por **software** (0/90/180/270); a saída física continua 1024x768 |
| Bloquear | volta à tela de bloqueio |
| Wi-Fi, Bluetooth | **só interface**: toast "o Fer ainda não tem driver…" |

## Testes

* `make test-userland`: 42 testes de unidade + 1 de snapshot (hash FNV de 7 quadros; `FER_BLESS=1` regenera) em `fer-core`; 7 em `nxrt`.
* `make test-gui` (`scripts/test-gui.py`): QEMU headless; `screendump`, `sendkey`, `mouse_*`; confere bloqueio → desbloqueio → busca → mouse → delegação RM→Fer → painel → Wi-Fi → brilho → 4 rotações → cancelar → REINICIAR; 2º boot: DESLIGAR (status `paused (shutdown)`).
* Memória medida: heap ~13,5 MiB vivo, pico 15,2 MiB (limite 32 MiB). Primeiro quadro em ~20 ms (TCG).

## Limites

Não testado em hardware real nem KVM. Mapeamento do framebuffer write-back (sem write-combining). Menu de boot padrão roda os autotestes antes da GUI; há entradas "rápida" e "só testes".

## Arquivos (v0.10.0)

Estilo do "Files" da foto: abas (até 4, com X e +), barra lateral (Início, as pastas REAIS da raiz, Unidades, Configurações), caminho clicável,
voltar/avançar/subir/atualizar, grade de pastas e arquivos (tamanho nos arquivos), barra de status e arrastar para rolar.

* **Listagem real**: o núcleo gráfico PEDE (`take_fs_request`) e o `fer-gui` lê pelo kernel (`readdir` + `stat`, até 256 entradas) e devolve (`fs_listing`).
* **Capability**: o Root Manager agora delega `CAP_FS` ao Fer (caps 47). O kernel ainda não tem política por caminho: a GUI só LÊ, por escolha do app,
  mas a capacidade em si é ampla. Isolar isso (RM como único cliente do NextFS) é a etapa 3b, ainda não feita.
* **Entrada**: 1º toque seleciona, 2º abre a pasta (arquivo: mostra tamanho e avisa que abrir ainda não existe); setas, Enter, Backspace (sobe).
* **Honesto**: só leitura (sem criar/copiar/apagar/abrir); sem Lixeira, OneDrive nem "Downloads" inventados; busca e "…" só avisam.

## Configurações (v0.9.0)

Barra lateral (8 páginas) + cartões, como o app do shell original / da foto. Geometria única (`settings::layout`) usada pelo desenho e pelo toque.

| Página | O que é de verdade |
|---|---|
| Rede e Internet, Bluetooth, Som, Notificações | (Som: o app Música toca pelo driver HDA, ver `docs/SOM.md`; a chave em Ajustes segue travada) NADA: sem drivers/apps. Chaves desligadas e travadas; tocar mostra um aviso com o motivo. |
| Tela | Brilho (software, 10–100%) e rotação (0/90/180/270°) funcionam; resolução = framebuffer do GRUB. |
| Armazenamento | Só texto (disco gerenciado pelo Root Manager; gerenciador de arquivos não portado). |
| Privacidade | Lista as 7 capabilities e se o Root Manager concedeu cada uma a este processo (`sys::caps`). |
| Atualização | Versão do Fer; sem atualização automática (sem rede). |

Entrada: toque/clique na linha ou ↑/↓; arrastar a barra de brilho (`Drag::AppSlider`); Esc minimiza como nos outros apps.

## Navegador (v0.12.0)
Casca visual escura (`shell/browser.rs`): até 6 abas, voltar/avançar/recarregar, barra de endereço editável (digitar sem focar já edita;
Enter navega; Esc cancela; Backspace fora da edição = voltar). Só existem as páginas `fer://inicio`, `sobre` e `rede`; qualquer
outro endereço mostra "Não foi possível acessar este site" porque **não há rede nem motor HTML/CSS/JS**. Não contém código do
Chromium. O ícone "Chrome" foi removido; o Navegador mantém o ícone escuro.

## Navegador com rede (v0.14.0)
O navegador carrega `http://` pelo serviço `net-svc` e desenha o HTML com um motor mínimo: CSS básico, links clicáveis, listas (ver `docs/REDE.md`). `https://` funciona (TLS 1.2/1.3, certificado validado) quando há RDRAND e relógio; senão mostra o motivo. Não há JavaScript, imagens nem formulários: sites modernos aparecem de forma pobre. Rolagem: ↑/↓/espaço ou as setas na borda direita. Conteúdo que não é texto é salvo em `/downloads` (menu ⋮ também tem "Baixar esta página"). Estado real da rede em `fer://rede`.

## Ícones do Explorador (v0.17.0)
Definidos uma única vez em `userland/fer-core/src/fileicons.rs` (traço 1,4–1,7 numa grade de 24 unidades, pontas arredondadas, preenchimento a 14 %). O mesmo código desenha na tela e gera `assets/icons/files/*.svg`; `FER_BLESS=1 cargo test -p fer-core --test fileicons` regrava os SVGs e `FER_ICON_DIR=/pasta` grava uma folha PNG para conferir. Categorias por extensão: texto, código, imagem, áudio, vídeo, compactado, outros.


## Multitarefa de desktop (v0.11.0 / C3.27)

O player de música agora continua tocando quando sua janela é minimizada ou quando outro app é aberto. O estado da faixa e a posição continuam ativos em segundo plano; a interface do player pode ser reaberta pelo seletor de apps abertos. Pausa explícita, falha de reprodução, fechar a janela do player ou “Fechar todos” continuam interrompendo a música. Isso separa o ciclo de vida da janela do ciclo de vida do serviço de áudio, comportamento esperado em um desktop multitarefa.

Validação automatizada no `fer-core`: minimizar mantém `music_playing` e avança a posição; alternar para Texto mantém a reprodução; fechar o player e fechar todas as janelas interrompem a reprodução. A validação de áudio físico continua dependendo do teste no equipamento.
