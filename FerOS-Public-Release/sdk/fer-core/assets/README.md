# Fontes do Fer (C3.195)

Três famílias com nome próprio, geradas por `tools/generators/make-fer-fonts.py` a partir de fontes abertas. Não são cópias
das fontes da Microsoft que as inspiraram (Segoe UI, Calibri, Arial e Consolas são fechadas). Partem de fontes livres
parecidas com elas, renomeadas e ajustadas:

| Família | Uso | Inspiração | Base aberta | Ajustes do Fer |
|---|---|---|---|---|
| **FerUi** (Light, Regular, Semibold, Bold) | interface do sistema; sites | Segoe UI | Open Sans (variável) | largura 97 (um pouco mais compacta); setas ← ↑ → ↓ desenhadas pelo script no peso de cada instância |
| **Ferlibri** (Regular, Bold) | documentos; sites que pedem Calibri, Arial, Helvetica, Verdana ou serifadas | Calibri e Arial | Carlito | nome e tabela de nomes próprios |
| **FerCon** (Regular, Bold) | código e terminal | Consolas | DejaVu Sans Mono | 92 % da largura (avanço de 0,55 em); zero cortado por barra diagonal no lugar do ponto |

Em todas:
- só os caracteres que o Fer usa: latim básico, Latin-1, Latin Extended-A, pontuação, setas e alguns símbolos e
  marcadores. O `fontdue` expande todos os glifos na memória, e uma fonte completa ocupa cerca de 9 MiB;
- sem recursos de layout e sem hinting;
- tabela de nomes reescrita, com fabricante `FER ` e versão 1.000;
- os avisos de direitos originais continuam dentro das fontes e nas licenças abaixo.

## Licenças

- **FerUi**: SIL Open Font License 1.1 (`LICENSE-FerUi-OFL.txt`). Copyright 2020 The Open Sans Project Authors.
- **Ferlibri**: SIL Open Font License 1.1 (`LICENSE-Ferlibri-OFL.txt`). Copyright 2010-2013 tyPoland Lukasz Dziedzic.
  "Carlito" é nome reservado, por isso a versão modificada se chama Ferlibri.
- **FerStyle Sans** (C32, estilo FerStyle): Ubuntu Font Licence 1.0 (`LICENSE-FerStyleSans-UFL.txt`). Copyright 2010-2011
  Canonical Ltd. A licença pede outro nome para versões modificadas, por isso se chama FerStyle Sans. Não tem glifos da
  FerUi/Open Sans misturados (as licenças não combinam): o "híbrido" com a Segoe UI está só nas proporções (4 % mais
  estreita e espaçamento 1,5 % mais justo), porque a Segoe UI não pode ser distribuída.
- **FerCon**: licença Bitstream Vera e mudanças DejaVu em domínio público (`LICENSE-FerCon-DejaVu.txt`). Uma versão
  modificada não pode ter "Bitstream" nem "Vera" no nome, por isso se chama FerCon.

As versões modificadas continuam sob as mesmas licenças: podem ser usadas, embutidas e redistribuídas com o sistema,
mas não vendidas sozinhas.

## No código

`fer-core::gfx::Weight` escolhe a fonte:
- FerUi: `Light`, `Regular`, `Semi`, `Bold`;
- Ferlibri: `Doc`, `DocBold`;
- FerCon: `Mono`, `MonoBold`.

C32: no estilo FerStyle (`fer-core::theme`), `Light`, `Regular`, `Semi` e `Bold` usam a FerStyle Sans (Light, Regular,
Medium e Bold). Texto de páginas da web (`Fonts::raw`) continua na FerUi.

Cada arquivo só é lido na primeira vez que alguém escreve com ele.

No navegador, `font-family` usa a primeira família da lista que o Fer reconhece (`netcore::web::style::family_of`).

## Regerar

    python3 tools/generators/make-fer-fonts.py            # grava aqui, em sdk/fer-core/assets

O script precisa do fontTools e das fontes de origem instaladas. Os caminhos estão em `SRC`, no começo do script.

    python3 tools/generators/make-ferstyle-font.py <pasta do pacote @fontsource/ubuntu>   # FerStyle Sans (C32)
