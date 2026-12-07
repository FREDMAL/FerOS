# FerOS C3.195 — CSS: fundos, ::before/::after, texto contornando flutuantes; fontes próprias FerUi, Ferlibri e FerCon

Base: C3.194 (degradês sem listras, volume sem o aviso velho).

## 1. Imagens de fundo do CSS
- **O que o motor lê:**
  - `background-image: url(...)`;
  - `background: cor url(...) no-repeat center / cover` (cor, imagem, repetição, posição e tamanho num valor só);
  - `background-repeat`, `background-position` (com `-x`/`-y`) e `background-size`: `cover`, `contain`, comprimentos
    e `auto`;
  - várias camadas: a primeira imagem fica por cima, e um gradiente das outras fica embaixo dela.
- **Layout:** cada caixa ganha um item `BgImage`. A posição vale dentro do preenchimento e o corte é na borda, como nos
  navegadores. `bg_tile` calcula o primeiro ladrilho, e quem desenha repete a partir dele.
- **Desenho:**
  - repete na horizontal e/ou na vertical, só no trecho que aparece na tela;
  - os ladrilhos ficam em pixels inteiros, encostados, para não formar uma grade de linhas finas;
  - ladrilho minúsculo numa caixa enorme (texturas de 4 px, por exemplo) é juntado num ladrilho maior antes.
- **Baixar:** o `Doc` antigo só conhecia as imagens de `<img>`. As que só o CSS pede entram numa fila própria por aba
  (`BTab::extra`, até 32 por página) e baixam pelo mesmo caminho e com o mesmo teto de memória das outras.
  `data:image/...;base64,` é decodificada ali mesmo, sem rede.

## 2. `::before` e `::after`
- **Seletores:** `::before`/`::after` e as formas antigas `:before`/`:after` agora valem. Contam na especificidade
  como um tipo. Os outros pseudo-elementos (`::placeholder`, `::selection`, `::marker`...) continuam descartando a
  regra.
- **Quando vira caixa:** só se alguma regra der `content`. O `*, *::before, *::after { box-sizing: border-box }` de
  quase todo site não custa nada. Elementos substituídos (`img`, `input`, `video`...) não têm pseudo-elementos, como
  nos navegadores.
- **`content`:**
  - strings com escapes (`"\201C"`, `"\2192 "`, `"\""`);
  - `attr(href)`, `open-quote`/`close-quote`;
  - `url()` vira uma imagem;
  - `content: ""` com `display: block`, tamanho e fundo faz as caixas decorativas de sempre: barrinhas, ícones
    desenhados com borda, overlays;
  - caracteres de uso privado (os ícones das fontes de ícones) viram nada em vez de um quadrado vazio.
- **Na árvore:** as caixas entram como primeiro e último filho de verdade, então o layout trata como qualquer
  elemento. O *clearfix* (`::after { content: ""; display: table; clear: both }`) funciona.

## 3. Texto contornando elementos flutuantes
- **Antes:** os flutuantes ficavam lado a lado numa fileira, e o texto ia todo para baixo deles.
- **Agora**, como nos navegadores:
  - cada flutuante vai para o lado dele, o mais alto que couber, nunca acima de um flutuante anterior, e desce
    enquanto os outros não deixam espaço;
  - **cada linha de texto é quebrada já sabendo a largura livre ao lado deles**. Quando o texto passa da foto, as
    linhas voltam à largura inteira. Vale para os parágrafos seguintes também;
  - se nada cabe ao lado, a linha desce até onde o flutuante acaba;
  - um flutuante no meio do texto vai para a linha em que aparece, se couber, senão para a próxima;
  - `clear: left | right | both` desce até depois deles;
  - quem cria um contexto próprio contém os flutuantes e estica até o fim deles: `overflow`, `inline-block`, flex,
    grid, célula de tabela, outro flutuante e posicionado. Uma caixa assim ao lado de um flutuante fica ao lado dele,
    não por baixo (o "media object" de foto com texto).

## 4. Fontes próprias: FerUi, Ferlibri e FerCon
Segoe UI, Calibri, Arial e Consolas são da Microsoft e fechadas, então não dá para copiá-las. As fontes do Fer partem
de fontes abertas parecidas, com nome próprio e ajustes nossos. Quem gera é `scripts/make-fer-fonts.py`.

| Família | Para quê | Inspiração | Base aberta | Ajustes |
|---|---|---|---|---|
| **FerUi** (Light, Regular, Semibold, Bold) | toda a interface; sites | Segoe UI | Open Sans | largura 97; setas ← ↑ → ↓ desenhadas pelo script no peso de cada instância |
| **Ferlibri** (Regular, Bold) | documentos; sites com Calibri, Arial, Helvetica, Verdana ou serifadas | Calibri e Arial | Carlito | nome próprio ("Carlito" é nome reservado) |
| **FerCon** (Regular, Bold) | código e terminal | Consolas | DejaVu Sans Mono | 92 % da largura; zero cortado por barra no lugar do ponto |

- **Na interface:** a FerUi substitui a Inter e a FerCon substitui a DejaVu Sans Mono. `Weight` ganhou `Bold`, `Doc`,
  `DocBold` e `MonoBold`.
- **Memória:** cada fonte só é lida na primeira vez que alguém escreve com ela. A Ferlibri, por exemplo, só carrega
  quando uma página a pede.
- **No navegador:** `font-family` usa a primeira família da lista que o Fer reconhece. Fontes da web que não temos
  passam para a próxima da lista.
  - Segoe UI, system-ui, Roboto, sans-serif e afins → FerUi;
  - Calibri, Arial, Helvetica, Verdana, Georgia, serif e afins → Ferlibri;
  - Consolas, Courier, monospace e afins → FerCon.
  - Negrito de página agora usa o Bold de verdade (antes usava o Semibold).
- **Licenças:** OFL 1.1 para a FerUi e a Ferlibri, e Bitstream Vera/DejaVu para a FerCon. Os textos ficam em
  `fer-core/assets`, junto com um README que explica a origem.

## Correção pequena
Config. › Tela: o cartão "Resolução" se repintava por cima do próprio título e da linha de baixo. Agora o título
aparece.

## Verificação
- **netcore:** 8 testes novos do motor:
  - texto ao lado de flutuante à esquerda e à direita, voltando para baixo;
  - fileira de flutuantes que quebra;
  - `overflow` contendo flutuantes, e o "media object";
  - `::before`/`::after` com escapes, `attr()` e ícone;
  - clearfix;
  - fundos com `cover`, repetição e posição;
  - famílias.

  A falha que sobra é a antiga de antes (`css_box_model_parses_shorthands...`).
- **fer-core:** teste novo `c3195_css_background_images_are_fetched_tiled_and_data_urls_decode_locally`, com fundo
  baixado, `repeat-x` e `data:` base64 desenhados nos pixels. As 12 falhas que sobram são as mesmas antigas de antes.
  O snapshot dourado já estava velho e agora também difere pelas fontes novas. Ele não foi regravado.
- **Página de demonstração** desenhada pelo navegador:
  - capa com `cover`;
  - foto à esquerda e nota à direita com o texto passando entre elas;
  - títulos com barrinha `::before`;
  - citação com aspas;
  - lista com setas;
  - código em FerCon.

  Fica em `navegador-css-C3.195.png`.
- **Compilados para o aparelho:** fer-gui, web-app, files-app, photos-app e vids-app.
- **Contratos:** `test-c3195-css-fontes-fer.py` 20/20, e o c3193 foi atualizado para o novo layout de flutuantes. Os
  outros falham só nos casos antigos conhecidos (c3169, c372–c376, c381, c392).
- Versão dos apps: `0.24.0-C3.195`.
