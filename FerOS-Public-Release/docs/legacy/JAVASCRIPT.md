# JavaScript no navegador (C3.106)

O navegador do Fer roda o JavaScript das páginas com o **`jscore`** (`userland/jscore`), um motor escrito para o
Fer (no_std, sem dependências além de `libm`). Não existe motor JavaScript sem `std` para portar, então ele foi
escrito do zero e é testado no host, inclusive contra bibliotecas reais.

## Como funciona

1. O `net-svc` baixa a página. O enxugador (`netcore::slim`) agora **mantém** o JavaScript clássico, até 1 MiB no
   total. Um script que não cabe sai inteiro, nunca pela metade. `type="module"`, JSON e modelos saem.
2. Se o HTML tem `<script>`, o navegador cria um `jscore::Page`:
   - monta o DOM;
   - transforma os atributos `on…` em ouvintes;
   - roda os scripts em ordem.
3. Cada `<script src>` é baixado pelo modo novo **`MODE_SCRIPT`** (`/cache/script.js`, até 1 MiB):
   - um por vez, antes das imagens;
   - enquanto isso, a versão sem scripts já aparece;
   - script que falha (404, DNS, https sem TLS) é pulado.
4. No fim:
   - `DOMContentLoaded` e `load`;
   - o desenho passa a vir do DOM, serializado de volta para HTML e lido pelo mesmo `netcore::html`.
5. Interação:
   - **Clique:** elementos com ouvinte de clique (e links `javascript:`) viram links `fer-js:N`. Campos, botões e
     formulários levam `data-njs="N"`. O toque dispara o evento no elemento.
   - **Digitação:** o que é digitado vai para o DOM e dispara `input`; ao sair do campo, `change`.
   - **Envio:** dispara `submit`, que pode cancelar o envio ou navegar ele mesmo.
6. Timers:
   - rodam a cada quadro na aba visível;
   - mudanças no DOM redesenham no máximo 4 vezes por segundo;
   - ações do usuário redesenham na hora.
7. Efeitos na tela:
   - `alert()` vira um aviso na tela;
   - `location.href = …`, `history.back()` e `location.reload()` navegam;
   - `localStorage` vale por origem enquanto o sistema estiver ligado.
8. Erros de script e `console.log` vão para **`/downloads/js-console.txt`**, gravado no máximo a cada 2 s.

## O que a linguagem tem

- **Base:** ES5 inteiro, `with` incluído.
- **Moderno:** do ES2015–2020, o que é mais usado:
  - `let`/`const` com TDZ e cópia por volta no `for`;
  - setas, classes (campos, estáticos, get/set, `super`, `extends`);
  - desestruturação, spread/rest, parâmetros padrão;
  - templates, `?.`, `??`, `**`;
  - `async`/`await`, promessas, `for…of`, `Symbol` e iteradores.
- **Biblioteca padrão:**
  - Object (com descritores), Array, String, Number, Math, JSON, RegExp (motor próprio com retrocesso), Date;
  - Map/Set/WeakMap/WeakSet, Promise, **Proxy/Reflect**;
  - arrays tipados (simplificados, ver abaixo), TextEncoder/TextDecoder;
  - `Function`/`AsyncFunction` a partir de texto.
- **DOM:**
  - `document`, elementos, texto, fragmentos, `<template>.content`;
  - seletores CSS completos em `querySelector(All)`/`matches`/`closest`;
  - `innerHTML`/`outerHTML`/`textContent`, `classList`, `dataset`, `style`, atributos (`attributes`);
  - eventos com captura/borbulha e `preventDefault`;
  - `document.write`, `createHTMLDocument`, `importNode`;
  - interfaces (`HTMLInputElement`…) que valem em `instanceof`;
  - tamanhos aproximados: zero para o que está escondido, então testes de visibilidade funcionam.
- **window:**
  - `location`, `history`, `navigator`, `localStorage`/`sessionStorage`;
  - `matchMedia`, `setTimeout`/`setInterval`/`requestAnimationFrame`, `queueMicrotask`;
  - observadores (de mentira, sem disparar);
  - `fetch`, `XMLHttpRequest`, `Headers`/`Response`/`Request`, `URL`/`URLSearchParams`, `FormData`, `AbortController`
    (C3.107, em `prelude.js`).

## Testado contra bibliotecas reais

Cada uma rodou dentro do motor (teste `real_library`, ignorado por padrão porque precisa do arquivo da biblioteca):

| Biblioteca | O que foi conferido |
|---|---|
| jQuery 3.6.0 e 1.10.2 | `$()`, `.text/.addClass/.css/.on/.trigger`, `$.map/$.extend`, `:first`, `appendTo`, `filter`, `is(":visible")`, `hide/show`, `toggleClass`, `attr/data` |
| Vue 3.5 (com compilador) | `createApp`, `{{ }}`, `computed`, `v-for`, `v-if`, `v-model`, `@click`, atualização reativa |
| Alpine.js 3.17 | `x-data`, `x-text`, `x-show`, `x-for`, `@click` |
| Preact 10 | componentes, `setState` com novo desenho |
| lodash 4, underscore 1.13 | coleções, `cloneDeep`, `isEqual`, `template` (usa `with`) |
| moment 2 | formatação, `duration().humanize()`, aritmética de datas |

Para repetir (com a biblioteca num arquivo):
```
JSLIB=jquery.min.js JSRUN='$("#x").text("oi"); var __r = $("#x").text();' \
  cargo test -p jscore real_library -- --ignored --nocapture
```
`JSBODY` troca o `<body>` da página de teste; `JSCLICK=1` toca no primeiro botão.

## Limites (honestos)

- **Rede a partir do script (C3.107):** `fetch` e `XMLHttpRequest` funcionam: GET, POST, PUT etc., com corpo e tipo.
  - Vão pelo `net-svc` no modo `MODE_FETCH`, que agora atende até 6 pedidos ao mesmo tempo. O corpo segue por arquivo.
  - A resposta chega até 4 MiB.
  - **Sem cookies.** Sites que exigem login não funcionam.
  - **Sem streaming.** A resposta só chega inteira.
  - **Sem CORS.** O navegador não bloqueia pedidos a outro site, e também não manda credenciais.
  - O jQuery `$.ajax` e o `fetch` do Vue foram testados.
  - Apps enormes (YouTube, Gmail) ainda dependem de módulos ES, WebSockets e de muito processamento.
- **Sem módulos ES** (`<script type="module">`, `import`). Sites só com módulos rodam como se não tivessem script.
  Quem manda também a versão `nomodule` funciona.
- **Ainda não suportados:** geradores (`function*`/`yield`), `eval` direto, `WeakRef`, `Intl`, `canvas`, WebGL,
  Web Workers, `iframe`.
- **Arrays tipados:** guardam números num array comum. O valor é ajustado ao tipo na criação e no `set`, mas não a
  cada `a[i] = x`. Duas visões não compartilham o mesmo `ArrayBuffer`.
- **Layout:** não há layout de verdade. `getBoundingClientRect`/`offsetWidth` são aproximados, e animações CSS e
  `position` não existem no desenho.
- **Velocidade:** é um interpretador de árvore, muito mais lento que o V8. Para a tela nunca travar, cada fase tem um
  teto de passos:
  - carregar a página: 40 milhões;
  - um toque ou tecla: 15 milhões;
  - uma rodada de timers: 4 milhões.

  No host, 60 milhões de passos levam ~1 s. Passou do teto, o script é parado e a página segue.
- **Proteção contra páginas que escondem tudo:** se, ao fim da carga, os scripts esconderem quase toda a página (sites
  que esperam código que não roda aqui), o navegador volta para a versão sem JavaScript. Isso fica registrado no
  console.
- **Pilha:** o interpretador é recursivo. Todo código de página roda numa **pilha própria de 4 MiB** no heap
  (`jscore::stack`, troca o `rsp`), então o limite de 180 chamadas aninhadas cabe com folga sem aumentar a pilha da
  GUI. Recursão maior vira `RangeError`, não trava.
- **HTML grande:** páginas acima de 6 MiB abrem sem scripts.

## CSS (C3.106)

O `netcore::html` ganhou seletores de verdade, o que deixa as trocas de classe feitas por scripts funcionarem:
- **Seletores:**
  - descendente (`nav a`) e filho (`ul > li`);
  - atributos (`[hidden]`, `[type=search]`, `[href^=https]`, `[data-x~=b]`, `[lang|=pt]`, `i` para ignorar caixa);
  - `*`, `:root`, `:link`.
- **`@media`:** avaliado numa janela de 1024 px (`min/max-width`, `screen`/`print`, `orientation`,
  `prefers-color-scheme: light`); `@supports`/`@layer` são aplicados.
- **Formulários:** `<textarea>` vira campo de texto, e botões `type="button"` de páginas com script aparecem e tocam o
  script.
- **Descartados:** seletores de irmão (`+`, `~`) e pseudo-classes dinâmicas (`:hover`, `::before`, `:not()`)
  descartam a regra, porque aplicar errado seria pior.
