# C3.106 — JavaScript e CSS no navegador

## O que mudou para quem usa
- **Páginas com JavaScript funcionam:**
  - os scripts da página rodam, inclusive os externos (`<script src>`, baixados antes das imagens);
  - botões, links com `onclick`, campos e formulários respondem;
  - timers atualizam a página;
  - `alert()` aparece como aviso na tela;
  - `localStorage` lembra coisas por site enquanto o sistema está ligado.
- **CSS mais completo:**
  - seletores com descendente (`nav a`), filho (`ul > li`) e atributo (`[data-x=…]`, `[href^=https]`);
  - `@media` (o que vale numa tela de 1024 px), `<textarea>`.
- **Console das páginas:** os erros de script e o `console.log` ficam em `/downloads/js-console.txt`.

## Motor JavaScript (`userland/jscore`, novo)
- Escrito para o Fer (no_std): léxico, parser Pratt, interpretador de árvore com heap de objetos, biblioteca padrão,
  regex próprio, DOM com seletores CSS e as APIs de página. Detalhes e limites em `docs/JAVASCRIPT.md`.
- **Testado contra bibliotecas de verdade:** jQuery 3.6/1.10, Vue 3.5 (com o compilador de modelos, reatividade e
  `v-model`), Alpine.js 3, Preact 10, lodash, underscore e moment.
- **Correções e acréscimos que essas bibliotecas exigiram:**
  - ordem de avaliação das atribuições (`(b = x).p = b.q`) e `a[i++] += 1`, que avaliava o alvo duas vezes;
  - eventos disparados de dentro de um ouvinte zeravam a contagem de chamadas, que dava a volta e travava tudo em
    "recursão demais";
  - template com regex dentro de `${}`;
  - métodos de array genéricos (objetos "parecidos com array");
  - `with`;
  - Proxy/Reflect, chaves-símbolo (`getOwnPropertySymbols`), `getOwnPropertyDescriptors`, `AsyncFunction`;
  - arrays tipados, TextEncoder/Decoder;
  - `document.implementation`, `importNode`, `<template>.content`, `attributes`;
  - interfaces do DOM por tag em `instanceof`, tamanhos aproximados para testes de visibilidade.
- **A tela nunca trava:**
  - **Teto de passos por fase:** carregar 40 M, toque 15 M, timers 4 M.
  - **Pilha própria:** todo código de página roda numa pilha de 4 MiB no heap (`jscore::stack` troca o `rsp`). A
    pilha da GUI é de 256 KiB, e 180 chamadas aninhadas com callbacks precisam de ~1 MiB.
  - **Profundidade:** JSON, regex e DOM têm teto de aninhamento; cadeias `a + b + c…` são avaliadas sem recursão.
- **Página que se esconde:** se os scripts esconderem quase toda a página ao carregar (sites que esperam código que
  não roda aqui), fica a versão sem JavaScript.

## Navegador e rede
- `netcore::slim` mantém o JavaScript clássico (até 1 MiB; script que não cabe sai inteiro). `type="module"`, JSON e
  modelos saem.
- Modo novo `MODE_SCRIPT` no `net-svc`: corpo em `/cache/script.js`, até 1 MiB (`MAX_SCRIPT_BODY`). A GUI lê com
  `net_wants_script`.
- O DOM vira HTML de novo para o desenhista:
  - elementos com ouvinte de clique viram links `fer-js:N`;
  - campos, botões e formulários levam `data-njs="N"` (`Field::node`, `Form::node`, `FieldKind::Button`).
- Digitar dispara `input`; sair do campo dispara `change`; enviar dispara `submit` (que pode cancelar ou navegar).
- Timers da aba visível a cada quadro; redesenho no máximo a cada 0,25 s (ações do usuário redesenham na hora). As
  imagens já baixadas são reaproveitadas pelo endereço.

## CSS (`netcore::html`)
- Seletores compostos com `*`, `[atributo]` (todos os operadores, e `i`), `:root`, `:link`, combinadores ` ` e `>`.
  Regras indexadas pelo composto da direita.
- `@media` avaliado em `MEDIA_WIDTH` = 1024; `@supports`/`@layer` aplicados; regras sem nada que o desenho use são
  puladas.
- `<textarea>` vira campo de texto. Botões `type="button"`/`reset` aparecem só em páginas com script.

## Testes
- `jscore`: 20 testes:
  - linguagem, página, campos/envio/navegação/avisos, teto de passos;
  - pilha grande a partir de uma thread de 256 KiB;
  - Proxy, símbolos, arrays tipados, `with`, ordem de avaliação, eventos aninhados.
  - Mais os testes ignorados `real_library`/`lex_probe`/`probe_stack`.
- `netcore`: combinadores, atributos e `@media`; campos com nó do DOM; enxugador mantendo scripts (qualquer corte em
  pedaços); `textarea`.
- `fer-core`:
  - script externo antes da imagem, toques/digitação/timers/link `fer-js`/navegação por script;
  - `submit` cancelado e `localStorage` entre visitas;
  - volta à versão sem scripts;
  - ponta a ponta `tests/js_e2e.rs` (tela em `navegador-javascript.png`).
- Contratos C3: todos passam.

## Não testado
- No Surface Go de verdade (velocidade do interpretador no Pentium 4415Y: no host, 60 milhões de passos ≈ 1 s).
- Contra sites reais pela rede. Sites que dependem de `fetch`/XHR ou de módulos ES não funcionam (ver
  `docs/JAVASCRIPT.md`).
