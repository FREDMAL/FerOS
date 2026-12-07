# FerOS C3.193 — carrossel de janelas, navegador conectando e CSS de verdade

Base: C3.192 (animação de boot conferida no Surface Go: lisa e sem travar).

## 1. Arrastar entre janelas sem fim (carrossel)
- **Antes:** arrastando, as janelas vizinhas entravam, mas na última não havia mais nada: era preciso voltar
  arrastando até a primeira.
- **Agora:** as janelas giram sem fim.
  - Arrastando para a esquerda, depois da última vem a primeira.
  - Arrastando para a direita, antes da primeira vem a última.
  - Com duas janelas, os dois lados mostram a outra. Com uma só, não há nada para puxar.
- **No mesmo gesto:** se o dedo vai para um lado e volta passando do ponto de partida, a vizinha do outro lado entra
  na hora.
- Os 60 px para confirmar, a mola e a ordem de abertura das janelas continuam iguais.

## 2. O navegador ficava em "Conectando à rede"
**A causa estava no kernel.** O navegador em processo próprio (C3.184) manda o "olá" ao `net-svc` e espera o estado
da rede. Só que o kernel só deixa um processo mandar mensagem para quem está na lista de destinos dele, e a do
`net-svc` tem só a interface. Por isso as respostas ao navegador eram recusadas em silêncio:
- o estado da rede nunca chegava;
- a aba ficava para sempre em "Conectando à rede…";
- nenhuma página voltava.

**Correções:**
- **Kernel, direito de resposta.** Quem recebe uma mensagem pode responder a quem mandou, mesmo sem o remetente na
  lista. Quem puxou a conversa já tinha permissão para falar com ele, então ninguém ganha acesso novo.
  - O direito some quando o remetente sai. Um processo novo no mesmo endereço não herda.
  - O navegador continua sem poder falar com a interface por conta própria.
  - Teste novo no kernel.
- **Navegador, números de pedido próprios.** O `net-svc` grava cada resposta em `/cache/r<número>.bin`. A
  interface e o navegador começavam ambos do 1, e um navegador reaberto também, então um podia ler e apagar a
  resposta do outro. O navegador agora usa uma faixa só dele (acima de 2³⁰, diferente a cada abertura).

## 3. CSS de verdade no navegador
Até a C3.192 a página virava uma lista de parágrafos com cor e negrito, por isso aparecia "igual escrita". Agora há
um motor de páginas novo (`userland/netcore/src/web/`) que faz o caminho de um navegador.

**1. Árvore do documento** (`dom.rs`). O HTML vira elementos com atributos e filhos.
- `<html>`, `<head>` e `<body>` sempre existem.
- `<p>`, `<li>`, `<td>`, `<tr>` e `<option>` se fecham sozinhos.
- Ícones `<svg>` ocupam o espaço deles.

**2. CSS** (`css.rs`, `style.rs`):
- **Origem:** `<style>`, `<link rel=stylesheet>` (baixadas pelo `net-svc`, até 12 por página), `style=` e uma folha
  padrão de navegador (títulos, listas, tabelas, botões, campos).
- **Seletores:** tipo, `.classe`, `#id`, atributos, `>`, `+`, `~`, descendente, `:first-child`, `:nth-child()`,
  `:not()`, `:is()` e `:where()`, com especificidade e `!important`.
- **`@media`:** pela largura real da janela. `@supports` e `@layer` são aceitos.
- **Variáveis:** `--x` e `var(--x, padrão)`.
- **Cores:** `#rgb[a]`, `rgb()`/`rgba()`, `hsl()` e nomes.
- **Medidas:** `px`, `em`, `rem`, `%`, `vw`/`vh`, `calc()`.

**3. Layout em caixas** (`layout.rs`):
- **Bloco:** margens que se juntam e `margin: auto` centralizando.
- **Texto:** quebra por palavra, fontes e cores misturadas, `text-align`, `inline-block` e imagens no meio da linha.
- **Flex:** linha e coluna, `wrap`, `grow`/`shrink`/`basis`, `justify-content`, `align-items`, `gap`, `order`.
- **Grid:** colunas em `px`, `%` e `fr`, `repeat()`, `auto-fill` com `minmax()`, `span`.
- **Tabelas:** a largura é dividida pelo conteúdo das células.
- **Posição:** `relative`, e `absolute`/`fixed` presos ao ancestral posicionado.
- **Flutuantes:** ficam lado a lado.
- **Cartão dentro de link** (`<a href><div class=card>`) ocupa a linha, e o cartão inteiro é tocável.

**4. Desenho:** fundos, gradientes, bordas e cantos arredondados, opacidade, `overflow: hidden`, sublinhado e
tachado, marcadores de lista, imagens, campos e botões.

**O resto do navegador continua igual:**
- links, formulários, digitação, envio e imagens;
- JavaScript: o DOM dos scripts também passa pelo motor, e os botões do script respondem;
- rolagem.

A largura da página em px CSS é a largura da janela dividida pela escala da interface (entre 360 e 1440), como num
tablet.

**Ligar e desligar:**
- Ligado no navegador em processo próprio.
- `css=0` em `/downloads/navegador.cfg` volta ao desenho antigo.
- Página com mais de 3 MiB de HTML usa o desenho antigo.

**Ainda não tem:**
- imagens de fundo do CSS (`background-image: url()`);
- `::before`/`::after`;
- texto contornando flutuantes;
- fontes da página (tudo usa a Inter do Fer);
- itálico (falta a fonte);
- `position: sticky` (vira `relative`).

## Testes
- **Motor (`netcore::web`): 30 testes.** Entre eles:
  - uma página realista com cabeçalho flex, variáveis CSS, grid `auto-fill` e cartões;
  - flex (`justify`, `grow`, `wrap`, coluna), grid com `span`, absolutos, formulários, tabelas, `display:none`,
    opacidade e recorte;
  - cartão dentro de link e ícone SVG;
  - 400 páginas aleatórias e quebradas sem derrubar o motor;
  - 20 mil elementos aninhados sem estourar a pilha.
- **Com o CSS real do Bootstrap 5.3** (280 KB) e os exemplos oficiais "pricing" e "album": a página sai como num
  navegador comum.
  - Uma página exagerada (950 KB, 2.000 cartões) leva ~160 ms no PC: árvore 21 ms, estilo 103 ms, layout 29 ms.
    Uma página comum leva poucos ms.
- **Navegador (`fer-core`): 4 testes novos com o motor.** Conferem:
  - as caixas e cores da página na tela;
  - o link do cabeçalho;
  - a digitação e o envio do formulário;
  - a folha externa baixada e aplicada;
  - a folha que falha sem travar nada;
  - a página com script com o botão funcionando.
  
  No total: 319 passam e as mesmas 12 falhas antigas continuam. `js_e2e`, `video_e2e` e `vids_e2e` passam.
- **Carrossel:** teste novo (gira nos dois sentidos, troca de lado no mesmo gesto, uma janela só não puxa nada). Os
  testes da C3.154 foram ajustados à volta.
- **Kernel:** 345 testes passam, sem falhas. O kernel do aparelho compila com o mesmo número de avisos.
- **Compilados para o aparelho:** interface, navegador, Arquivos, Imagens, Vídeos e `net-svc`.
- **Contratos:** novo `scripts/test-c3193-carrossel-navegador-css.py` com 21/21. C3.124, C3.154 e C3.192 foram
  ajustados. As falhas antigas (c3169, c372 a c376, c381, c392) são as mesmas.
- **Versão do userland:** `0.24.0-C3.193`.
- **Não testado no Surface Go.** No aparelho, vale conferir:
  1. Se o navegador abre um site (sai de "Conectando à rede").
  2. Como sites de verdade aparecem.
  3. O tempo de layout de páginas grandes: ele fica no processo do navegador, então uma página pesada pode demorar um
     pouco para aparecer, mas não trava a interface.
