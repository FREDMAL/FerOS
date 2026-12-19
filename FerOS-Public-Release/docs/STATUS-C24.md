# C24 — Navegador N2 e N2½, e o toque que parava de responder

Pedido:
- N2: conexão mantida, resposta lida em fluxo, `Range`, cache, cookies no disco e HTTP/2;
- N2½: um analisador HTML5 e um DOM só, com `requestAnimationFrame` preso ao Compasso;
- o toque que para de responder depois de um tempo: o sistema bloqueia sozinho, e o botão liga/desliga traz o toque de
  volta.

O mapa inteiro continua em `docs/ROADMAP-NAVEGADOR.md`.

## 1. Toque: a tela apaga sozinha e o painel é reaberto

**Causa achada.** Com um app aberto ou música tocando, a tela nunca apagava (`display_activity_inhibits_idle`). O
painel ELAN às vezes fica calado sem dar erro. A recuperação dele dependia de outra entrada, então a pessoa ficava com
a tela acesa e o toque morto, sem caminho de volta.

**O que mudou:**
- **Só vídeo tocando segura a tela acesa** (`shell.rs`, `idle_limit`).
  - App na frente ou música: o prazo de apagar estica para pelo menos 5 min (`APP_IDLE_S`), mas a tela apaga.
  - "Nunca apagar" com painel de toque presente vira 10 min (`TOUCH_GUARD_S`). Sem painel, continua "nunca".
- **Ao apagar, o painel é reaberto** (`touchcore::watch::on_blank`, no máximo a cada 10 s; `apps/shell`).
- **Ao acordar pelo botão, se o painel está calado há mais de 3 s, é reaberto** (antes 30 s; limite de repetição 2 s,
  antes 10 s).
- Resultado: o toque calou, a tela apaga e bloqueia sozinha; um toque no botão liga/desliga reabre o painel e o toque
  volta.

**O que ainda não se sabe:** por que o painel cala. Para achar, precisa do serial do aparelho no momento em que acontece:
as linhas `reabertura preventiva`, `reabertura ao apagar` e `[toque]`.

**Testes:**
- `c24_app_aberto_estica_o_prazo_para_5_min_mas_nao_segura_a_tela_para_sempre`;
- `c24_nunca_apagar_com_painel_de_toque_vira_10_min_e_sem_painel_continua_nunca`;
- os do navegador e da música, que agora esperam a tela apagar;
- `touchcore`: reabertura ao apagar e ao acordar.

## 2. N2 — rede de navegador

- **Conexão mantida.**
  - *Pool* de até 8 conexões paradas por 15 s, por servidor (host, porta, TLS). O pedido sai sem `Connection: close`.
  - A conexão só volta ao *pool* quando o fim da resposta é conhecido (`chunked`, `Content-Length`, `204`/`304`).
    HTTP/1.0 e `Connection: close` fecham.
  - Uma conexão reaproveitada que morre antes do primeiro byte da resposta é refeita uma vez numa conexão nova (só
    `GET`/`HEAD`).
  - Trocou a pilha de rede (Wi-Fi), as conexões da pilha velha não são usadas.
  - Respostas sem corpo (`HEAD`, `1xx`, `204`, `304`) terminam na hora; antes ficariam 15 s esperando.
- **Cache HTTP** (`netcore::cache`, o pedaço da RFC 9111 que um navegador de uma pessoa precisa).
  - Guarda `GET` 200, sem `no-store`, sem `Vary` além de `Accept-Encoding`, até 8 MiB por entrada.
  - Teto de 48 MiB em `/cache/http`; sai o mais antigo.
  - Frescor por `max-age` (menos o `Age`), senão `Expires − Date`, senão 10% da idade do `Last-Modified` (até 1 dia).
  - Fresco: sai do disco sem rede. Velho com `ETag`/`Last-Modified`: o pedido vai condicional; `304` serve o guardado
    e renova o frescor.
  - O índice é relido do disco quando o `net-svc` nasce (boot ou auto-recuperação). Arquivo sem par ou estragado é
    apagado.
- **Cookies no disco** (`/config/cookies.txt`).
  - Só as persistentes; as de sessão morrem com o sistema, como num navegador.
  - Gravação no máximo a cada 5 s, e só se mudaram.
  - Só o `net-svc` lê o arquivo; o navegador em sandbox não alcança `/config`.
- **Cabeçalhos da página** (`Range`, `Accept`...).
  - `fetch` e `XMLHttpRequest` passam os cabeçalhos ao `net-svc` (`FetchSpec.headers`).
  - `netcore::header_allowed` barra a lista proibida da especificação Fetch (`Host`, `Cookie`, `Origin`, `Referer`,
    `Connection`...), `Sec-*`, `Proxy-*`, quebra de linha e valor de mais de 2 KiB.
  - Com isso `Range` funciona, e a resposta `206` com `Content-Range` passa inteira.
- **Resposta em fluxo** (`MODE_STREAM` e a mensagem `K_PROG`).
  - O corpo vai sendo gravado enquanto baixa, e a cada 256 KiB sai um aviso de progresso com bytes e total
    (`Content-Length` ou `Content-Range`). Os downloads também mandam o aviso.
  - Ainda é arquivo crescendo, não memória compartilhada (ver o que falta).
- **HTTP/2: o codec está pronto; a ligação na rede ainda não** (`netcore::h2`).
  - HPACK completo (Huffman, tabela dinâmica, mudança de tamanho) e um codificador simples.
  - Quadros, controle de fluxo, `SETTINGS`, `PING`, `GOAWAY`, `RST_STREAM`, `WINDOW_UPDATE`, `CONTINUATION` e
    *padding*.
  - Conferido com 29 listas geradas pela biblioteca `hpack` do Python (Huffman, tabela de 256 bytes,
    *never-indexed*), mais o exemplo C.4 da RFC 7541. Teste de ponta a ponta contra um servidor `h2` do Python
    (`tests/h2_servidor.rs`, h2c).
  - Falta o ALPN `h2` no rustls e uma conexão multiplexada por servidor no `net-svc`.
- **Identificação:** `Mozilla/5.0 (X11; FerOS x86_64) Fer/0.24`.

## 3. N2½ — um analisador HTML5 e um DOM só

- **Crate novo `html5`** (`system/runtime/web-engine/html5`, `no_std`).
  - Tokenizador com todos os estados da especificação e as 2231 referências de caractere.
  - Construtor da árvore com todos os modos de inserção, formatação ativa (regra da arca de Noé e algoritmo de
    adoção), *foster parenting*, escopos, SVG e MathML (nomes ajustados, pontos de integração, saída do conteúdo
    estrangeiro), `<template>`, modo *quirks*, análise de fragmento (`innerHTML`) no contexto certo.
  - Já com a regra de 2025 do `<select>` personalizável: o modo "in select" saiu, `<select>` entrou nos limites de
    escopo e `<selectedcontent>` copia a opção escolhida.
- **Régua:** a suíte `tree-construction` do html5lib vai junto (`tests/dados`, licença MIT).
  - **1792 de 1792 casos**: 1765 com scripts ligados e os 27 `#script-off` com eles desligados.
  - O piso do teste é 100%: qualquer regressão quebra o `cargo test`.
- **Robustez** (`tests/robustez.rs`):
  - 4000 documentos aleatórios, cada um também como fragmento em 8 contextos (`table`, `select`, `template`, `svg`...),
    sem pânico e com pai e filhos sempre de acordo;
  - uma página de 4,3 MB vira 400 mil nós (o teto) em cerca de 190 ms no host;
  - 5000 formatações mal aninhadas sem explosão quadrática.
- **As duas árvores saem dele.**
  - O DOM dos scripts (`jscore`) monta o documento e cada `innerHTML` (no contexto do pai: um `<tr>` recebe `<td>`, um
    `<template>` recebe qualquer coisa, um `<svg>` recebe SVG). O conteúdo de `<template>` é um fragmento de
    verdade desde a análise.
  - A árvore do desenho (`netcore::web::dom`) é uma cópia enxuta da mesma árvore. Os dois analisadores antigos, cada
    um com suas regras de fechamento, saíram.
- **Um DOM só até o desenho.**
  - Com scripts, o motor de CSS recebe a árvore do script direto (`Dom::to_tree` → `web::prepare_tree`).
  - Antes o DOM virava HTML e era analisado de novo, o que gastava tempo e mudava a árvore quando o script montava algo
    que o HTML não representa (um `<p>` dentro de `<p>`, uma célula fora de tabela).
- **`requestAnimationFrame` preso ao Compasso.**
  - Não é mais um `setTimeout` de 16 ms fora de fase com a tela. Roda só na volta que desenha um quadro, uma vez por
    quadro, com a hora em que o quadro aparece na tela (a mesma das animações do sistema).
  - Pedidos feitos dentro de um rAF ficam para o quadro seguinte; um cancelado no mesmo quadro não roda.
    `performance.now()` não fica atrás do carimbo.
  - Enquanto a página pede quadros, a interface pede ao Compasso (`is_animating`). Quando para, a interface volta a
    dormir.
  - No navegador em processo próprio, o rAF segue a cadência de quadros desse processo (`FRAME_MS`); a hora do
    Compasso ainda não atravessa o IPC.

## 4. Testes

| Pacote | Resultado |
|---|---|
| `html5` | html5lib 1792/1792; robustez 3/3 |
| `netcore` | 106, mais o de ponta a ponta HTTP/2 (`h2_servidor`) |
| `jscore` | 27 (3 ignorados, os de medição), mais a linha de base |
| `fer-core` | 394 (5 ignorados), fotos de tela iguais, `js_e2e` 2/2, `compasso_sim`, `redesenho_parcial`, vídeo |
| `gpucore`, `touchcore` | 51 e 21 |

Novos nesta versão, além dos do toque:
- cache (frescor, guardar, condicional, `304`), cookies no disco, `Range` e cabeçalhos proibidos;
- HPACK (vetores do Python e da RFC) e HTTP/2 de ponta a ponta;
- `c24_raf_roda_no_quadro_com_a_hora_dele_e_o_seguinte_fica_para_o_proximo`;
- `c24_innerhtml_usa_o_analisador_html5_no_contexto_do_pai`;
- `c24_arvore_direta_igual_a_do_html_para_o_desenho`;
- `request_animation_frame_runs_once_per_planned_frame_with_the_frame_time` (navegador inteiro: 30 quadros, 30 rAF,
  nenhuma hora repetida, e a interface volta a dormir).

`cargo check` da área de trabalho sem avisos (fora o `feros-x86_64-boot`, que só compila para o alvo bare-metal).

## O que falta (e entra no mapa)

- **HTTP/2 na rede:** ALPN e conexão multiplexada no `net-svc`. O codec está pronto e conferido.
- **Fluxo por memória compartilhada** em vez de arquivo crescendo: é o que o MSE e o vídeo da N4 vão usar.
- **Brotli, IPv6 e retomada de sessão TLS**, que estavam na lista da N2.
- **Redesenho a 60 Hz de mudanças no DOM.** O rAF roda a cada quadro, mas o desenho de um DOM mudado continua no
  máximo a cada 0,25 s (`RENDER_GAP`), porque cada redesenho refaz o estilo e o layout da página inteira. Precisa de
  estilo e layout incrementais.
- **O `Doc` antigo** (links, campos e imagens para o toque e os formulários) ainda sai do HTML serializado. O passo
  seguinte é tirá-lo da árvore também.
- **Fatias do WPT** (`dom/`) como régua do DOM.

## Não testado aqui

- QEMU e o Surface Go: este ambiente não tem QEMU nem o `rust-src` do build bare-metal.
- Falta conferir no aparelho:
  - com um app aberto, a tela apaga em 5 min, e o botão liga/desliga traz o toque de volta;
  - no serial, `[net] cache http: N entradas` depois de reiniciar e as conexões reaproveitadas;
  - `/config/cookies.txt` sobrevive ao reboot (o login de um site continua);
  - uma página com animação em `requestAnimationFrame` anda lisa, sem prender a interface.
