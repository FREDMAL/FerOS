# C3.101 — teclado mais esperto, tela de bloqueio nas Configurações e Opus

## Teclado na tela
- **Começa oculto em cada janela:** abrir outra janela, trocar de janela pelo alternador ou minimizar esconde o teclado
  na hora, sem animação. Ele só volta tocando no ícone de novo naquela janela.
- **Enter recolhe:** depois de digitar (endereço, busca, senha…), o Enter do teclado na tela envia e o teclado se recolhe
  sozinho, com a animação de volta para a barra.

## Configurações → Privacidade e segurança → Tela de bloqueio
- A página "Privacidade" virou **"Privacidade e segurança"**. No topo fica a seção **Tela de bloqueio**, como na captura
  enviada; as permissões do app continuam embaixo.
- **Atraso para apagar a tela:** menu suspenso com 1, 2, 3, 4, 5, 8, 10, 12 e 15 minutos, ou Nunca.
- **Bloqueio de tela automático:** chave liga/desliga. Desligado, a tela só apaga, e tocar volta direto para onde estava.
- **Atraso ao bloqueio de tela automático:** "Ao desligar a tela", 30 segundos, 1, 2, 3 ou 5 minutos, 30 minutos ou 1 hora.
  Acordar antes desse tempo volta sem a tela de bloqueio. Fica apagado enquanto o bloqueio automático está desligado,
  como no GNOME.
- **Notificações na tela de bloqueio:** mostra cartões com a música tocando agora e as notificações recentes. Desligado,
  a tela de bloqueio não mostra nada.
- **As notificações são reais:** download concluído pelo navegador e Wi-Fi conectado ou desconectado (o sistema guarda as
  últimas 5). A página Notificações mostra quantas há e também tem a chave da tela de bloqueio.
- **Padrões:**

  | Opção | Padrão |
  |---|---|
  | Apagar | 2 minutos |
  | Bloqueio automático | ligado, ao desligar a tela |
  | Notificações | ligadas |

- **Arquivo e compatibilidade:** tudo é salvo em `/downloads/sleep.cfg` (`blank=… lock=… delay=… notif=…`). O formato
  antigo, só o índice da suspensão, continua sendo lido.
- **Página Tela:** o antigo cartão "Bloquear e apagar a tela" virou um atalho para esta página.

## Opus (RFC 6716) — no app Música, no Arquivos e no navegador
- **Codec:** vem da crate `opus1` 0.3.0, uma tradução para Rust da libopus 1.6.1 (a implementação de referência), com
  licença BSD-3-Clause como a libopus e sem `std`. É o mesmo arranjo do MP3, que usa a `nanomp3`. Escrever SILK, CELT e
  híbrido do zero seria uma etapa inteira e daria um resultado pior que a referência.
- **Contêiner Ogg Opus (RFC 7845, `userland/mp3core/src/opus.rs`), escrito para o Fer:**
  - `OpusHead`: canais, pre-skip, ganho de saída e mapeamento das famílias 0 e 1, até 8 canais.
  - `OpusTags`: título, artista e álbum.
  - Duração pelo granule e corte exato do fim.
  - Seek por busca binária, com os 80 ms de pré-rolagem da RFC. A posição de cada pacote vem da duração indicada no TOC.
  - 3 a 8 canais mixados para estéreo.
  - Forma de onda.
  - Páginas estragadas são puladas e arquivos cortados tocam até onde houver.
- **Onde funciona:** `.opus` toca no app Música, abre pelo Arquivos e abre o player do navegador. `<audio>`/`<source>`
  com Opus agora conta como formato que toca.
- **Verificação contra a libopus (via ffmpeg)**, com arquivos gerados pelo `tools/audio-vectors.sh`:
  - os vetores cobrem CELT (música), SILK em banda estreita (8 kHz) e larga (16 kHz), híbrido (os 151 pacotes) e CELT de
    baixa latência em quadros de 10 ms;
  - em todos, diferença máxima de **2 unidades** em 32768 e relação sinal/erro acima de **80 dB**;
  - o 5.1 (família 1) mixado fica acima de 40 dB contra a mixagem do ffmpeg;
  - depois de um seek, o áudio fica a mais de 40 dB do decodificado desde o começo.

## Testes
- **Contagens:**

  | Pacote | Resultado |
  |---|---|
  | `mp3core` | 43 testes passam |
  | `netcore` | 38 passam |
  | `fer-core` | 242 passam; as 2 falhas antigas continuam as mesmas |
  | `athcore` | 78 passam |
  | `hdacore` | 27 passam |
  | Contratos C3 | OK |

- **Testes novos:**
  - teclado: Enter recolhe e outra janela abre com o teclado oculto;
  - tela de bloqueio: menus, chaves, atalho da página Tela, atraso do bloqueio, bloqueio automático desligado,
    leitura/gravação da configuração, notificações só com a chave ligada;
  - Opus no contêiner, na fachada do player e no navegador.
- **Quadros visuais novos:** `14a_settings_tela_bloqueio_menu` e `28_bloqueio_notificacoes`.
- `fer-gui` e `net-svc` compilam para o alvo do Fer.

## Observações
- **Versão do Rust:** a crate `opus1` declara `rust-version = 1.98`. O nightly oficial atende; com o stable 1.97 compila
  igual, e por isso `scripts/build-userland.sh` e o `Makefile` passam `--ignore-rust-version`.
- Na primeira compilação a máquina baixa a crate do crates.io, como já acontece com `libm` e `nanomp3`.
- Testado só no host, ainda não no Surface Go.
