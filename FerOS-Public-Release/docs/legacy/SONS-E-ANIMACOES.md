# Sons do sistema, músicas e animações (v0.24.0) — NÃO testado no aparelho

## Sons
O núcleo (`fer-core::sound`) só diz *qual* som tocar (`Shell::take_sounds()`); o `som.rs` do GUI toca no driver HD Audio
(`hdacore::mix::Mix`: música + até 8 sons de interface, mesmo ganho/`soft_clip` do original). Sem o driver (ou com o som não iniciado) o pedido é descartado.

**Latência:** o driver mantém ~80 ms de áudio à frente do hardware; um som de interface "volta atrás" nesse trecho (pontos de controle),
então o clique sai ~10–35 ms depois do toque, em vez de esperar a fila. O laço principal espera no máximo 8 ms enquanto há áudio saindo.

### Quando cada som toca (os mesmos eventos do Fer original)
| Evento | Som |
|---|---|
| Desbloquear (deslizar, Enter/Espaço/↑) | desbloquear |
| Bloquear (cadeado, Esc na home, ociosidade, botão de energia) | bloquear |
| Abrir app / minimizar ou fechar app | desbloquear / bloquear (como no original) |
| "Fechar todos" no seletor | fechar_todos |
| Abrir/fechar o painel de ajustes, menu de energia | deslizar |
| Arrastar o volume (painel, Música), botões de volume | tique a cada 5 % |
| Wi-Fi/Bluetooth sem driver (tile) | erro |
| Girar a tela (tile) e toques em Configurações | clique |
| Ligar o carregador na tomada (inclusive USB-C) | carregando |
| Tirar o carregador da tomada | dispositivo_removido (do original) |
| Periférico USB conectado/removido | dispositivo_conectado / dispositivo_removido — **só quando existir driver USB** (`Shell::device_plugged(bool)` já está pronto) |
| Bateria cruza 25 % (fora da tomada) | bateria_fraca |
| Driver de som iniciado | inicialização |
| Configurações → Som → "Testar som" ou trocar de tema | teste |

Ainda sem gatilho (a função não existe no Fer): notificação, e-mail, mensagem, lembrete, conectado, wifi_desligado. Os arquivos estão embutidos e prontos.

### Sons do sistema = os do Fer original
Os 21 arquivos de `assets/sons/classico` são cópias exatas de `assets/sounds` do shell original; não há mais tema nem seletor. Abrir/fechar app usam
desbloquear/bloquear (como no original) e "tirou o carregador" usa o de dispositivo removido (o original não tem um próprio). Só o botão "Testar som" ficou em Configurações → Som.

### Músicas SNES (app Música)
O estilo SNES ficou só nas músicas: 5 faixas novas, álbum **Aventuras em 16 bits** (artista "Fer 16-bit"), geradas por `scripts/gen-musicas-snes.py`
(instrumentos e eco estilo SPC700 de `scripts/gen-sons-snes.py`; arranjo com melodia, arpejo de harpa, baixo, cordas e percussão leve; 16 kHz mono como as outras; determinístico):
Campos Verdes (Dó maior, 112 bpm), Vila ao Entardecer (Fá, valsa 100 bpm), Caverna de Cristal (Lá menor, 84 bpm), Castelo nas Nuvens (Ré maior, 132 bpm), Luar no Lago (Mi menor, 72 bpm).
A biblioteca passa de 10 para 15 faixas (~+6 MB na imagem; o limite do módulo da GUI é 24 MiB).

## Papel de parede padrão
Sem escolha salva, o fundo é o **Preto** (`wallpaper::DEFAULT`). Quem já escolheu outro papel (`/downloads/wallpaper.cfg`) mantém a escolha.

## Animações: o que foi igualado ao Fer original
`anim.rs` (molas, Bézier, Fluent) já era idêntico. Agora também:
| Item | Antes | Agora (igual ao original) |
|---|---|---|
| Mola do bloqueio / abas / painel / menu de energia | 190·27 (suave) | 150·22 / 230·26 / 260·27 / 230·24 |
| Desbloquear | mola | Fluent START_FLYOUT 333 ms (proporcional ao que falta ao soltar) |
| Soltar o bloqueio | > 25 % | > 30 % ou deslize > 800 u/s; toque sem arrastar dá o "empurrãozinho" (v = 1,6) |
| Bloquear | cortava direto | a tela de bloqueio desce cobrindo a home (Fluent, 200 ms); apps e painel recolhem junto |
| Home sob o bloqueio | fundo escurecido | a home aparece por baixo enquanto o bloqueio sobe/desce |
| Ícones | cascata só depois de desbloquear | cascata já começa com o bloqueio subindo (zera < 5 %, corre > 20 %) |
| Rolagem da grade | mola sem inércia | arremesso com atrito exponencial, elástico nas bordas (resistência) e mola crítica de volta; dedo parado ao soltar = sem tranco |
| Painel de ajustes | só abria/fechava | acompanha o dedo; solta com Fluent: abre se > 30 % ou puxão > 500 u/s; fecha se < 65 % (367/217 ms) |
| Troca de aba | limiar 12 % / 520 u/s | 90 u (máx. 12 %) / 700 u/s e a velocidade do dedo vira velocidade da mola (±8) |
| Deslizar o app pela borda de baixo | encolhia até 65 % em 45 % da tela | 100 %→0 em 60 % da tela; minimiza abaixo de 80 % ou deslize > 700 u/s |
| Segurar a tela no meio da animação do bloqueio | pulava para 0 | continua de onde estava |

### O que continua diferente (de propósito ou por não existir no Fer)
* **Animação de boot**: o Fer mantém a sua (núcleo + cometas + barra). O original usa os "olhos" (`splash.rs`). Posso trocar se você quiser.
* **Notificações/avisos (toasts) e aba Feed**, **widget de música na tela de bloqueio**, **PIN/padrão/senha**: não existem no Fer (sem animação para igualar).
* **Tiles do painel com estado (`tile_anim`)**: os tiles do Fer são botões de ação, sem estado ligado/desligado.
* **Paralaxe do papel de parede ao trocar de aba** (o original desloca o fundo 10 %): o fundo do Fer não é mais largo que a tela.
* O fundo da home continua escurecido a 35 % (Fer original não escurece); com o papel Preto não faz diferença.
