# C30 — GRID8 como app `.fer` nativo (e o que a plataforma de apps ganhou com ele)

O GRID8 (sinuca 8-ball feita no Godot 4.7, GDScript + shaders) agora é um aplicativo do FerOS: ícone verde na grade de
apps, processo próprio em sandbox, tela cheia, toque, teclado, som e salvamento. Não há motor de jogo por baixo: o
jogo inteiro foi reescrito em Rust `no_std`.

## O jogo (`apps/grid8/core`, crate `grid8core`, testável no PC)

| Godot | FerOS |
|---|---|
| `pool_physics.gd` | `physics.rs`: a mesma física (60 Hz, 8 subpassos, atrito, tabelas, bocas com "mandíbulas", varredura da mira) |
| `pool_ai.gd` | `ai.rs`: IA com 3 níveis (alvos, candidatas, melhor posição com bola na mão) |
| `game.gd` (1687 linhas) | `game.rs`: regras 8-ball, faltas, bola na mão, desfazer, vez da IA, mira por arrasto/alavanca/roda, pausa, fim |
| `menu`/`intro`/`skins`/`options.gd` | `app.rs`: abertura, menu, dificuldade, 2 jogadores, treino, skins (mesa/taco/bolas), opções, transições |
| `global.gd` | `skins.rs` + `settings.rs`: as 24 skins e as opções (gravadas em `/cache/grid8.cfg`) |
| `pixel_font.gd`, `art.gd` | `font.rs`, `art.rs`: a fonte de pixels (com acentos), logo, ícones e botões |
| `sfx.gd` | `sound.rs`: os 15 efeitos e a música sintetizados no próprio app (nenhum arquivo de áudio) |
| `pool3d.gd`, `ball.gdshader`, `cue.gdshader` | `ball3d.rs`, `cue3d.rs`, `table.rs`: **3D por software, visto de cima** |

- **3D por software:** cada bola é uma esfera com matriz de rotação própria que rola pelo deslocamento (eixo
  perpendicular, ângulo = distância / raio); faixa, número e brilho saem por pixel com o material do `ball.gdshader`.
  O taco é um cilindro afinado com o material do `cue.gdshader`. A mesa (madeira, metal, laca, neon) é desenhada uma vez
  por skin e tamanho de tela. No PC, um quadro de 1800×1200 leva ~3,6 ms; a mesa, ~65 ms (só quando muda).
- O layout é o do Godot (960×540 lógicos, esticado mantendo a proporção): os mesmos lugares em qualquer tela.
- **Ficou para depois:** o modo online (o menu mostra "ONLINE (EM BREVE)", desativado).

## A cola com o sistema (`apps/grid8/src/main.rs`)

- Superfície única de 2048×2048 (o kernel dá uma por processo); cada tamanho usa o começo dela. O jogo desenha num
  buffer do próprio processo e copia o quadro pronto (a interface nunca vê meio quadro).
- Teclado e toque pelo protocolo de apps; o quadro sai ~60 por segundo.
- Opções, skins e vitórias: `/cache/grid8.cfg` (o app tem `CAP_SANDBOX`: só alcança `/cache`).

## O que a plataforma `.fer` ganhou (vale para qualquer app)

- **Tela cheia e tamanho certo:** `KIND_WINDOW` (o app pede tela cheia ou janela) e `KIND_RESIZE` (a interface diz o
  tamanho exato a desenhar). Em tela cheia o app ocupa a tela inteira, sem barra de status, e recebe o toque da tela
  toda. A tecla **Windows/Super** sempre devolve a interface (tira da tela cheia; o app recebe o tamanho da janela).
- **Som de app:** `KIND_SOUND_BANK` entrega ao serviço de áudio uma área clonável (só leitura) com os sons (`G8BK`);
  `KIND_SOUND` toca, repete em loop ou para um som pelo número, com volume. O mixer (`hdacore::mix`) ganhou volume por
  voz, loop e parada por app; um som em loop nunca é cortado para dar lugar a um clique. Quando o app fecha ou morre, os
  sons dele param.
- **Sandbox:** apps `.fer` genéricos nascem com `CAP_IPC | CAP_APP_SURFACE | CAP_SANDBOX`.
- O roteador de mensagens da interface (`apps/shell/src/ipc.rs`) passou a aceitar os tipos novos (0xA169, 0xA16B, 0xA16C).

## Onde o GRID8 mora

- Módulo de boot `grid8` (`build/grid8.nximg`, PROG 29), em todas as entradas do GRUB com interface; a ISO, o Instalador
  e as atualizações levam todos os `*.nximg`, então ele vai junto. Um `/apps/grid8.fer` instalado por cima tem preferência.
- Já aberto: tocar no ícone traz a janela para a frente (um jogo só por vez).

## Testes

- `cargo test -p grid8core` (8 testes + 3 para olhar quadros: `-- --ignored`, PPM em `/tmp/grid8_*.ppm`), inclusive uma
  partida IA contra IA até o fim e o redimensionamento no meio do menu.
- `make test-grid8` (QEMU, com placa HD Audio): abre pela busca, tela cheia no tamanho da tela, banco de 16 sons aceito
  pelo serviço de áudio, 120 quadros, menu → dificuldade → partida, Super → janela, SAIR fecha o processo.
- Contrato: `tools/contracts/test-c30-grid8.py`.

**Não testado no Surface Go.** No QEMU tudo passa; no aparelho falta ver o ritmo dos quadros a 1800×1200 no Pentium
4415Y e o som pelo DSP.
