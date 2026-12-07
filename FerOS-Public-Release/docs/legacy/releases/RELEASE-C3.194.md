# FerOS C3.194 — degradês sem listras e volume sem aviso velho

Base: C3.193 (carrossel de janelas, navegador conectando e motor de CSS).

## 1. Listras finas na barra cinza das janelas e no painel de cima
- **O que aparecia:** linhas horizontais finas na barra cinza do topo das janelas e no painel que desce de cima,
  parecendo defeito da tela ou camadas de blur.
- **A causa:** não era blur. Essas duas superfícies são degradês muito escuros e suaves.
  - A barra vai de `#141418` a `#1c1c22`: só uns 8 a 10 tons inteiros em toda a altura.
  - O desenho pintava a linha inteira com um tom só, arredondado. Então o tom mudava de uma vez a cada ~12 linhas
    e formava faixas.
  - Como o vermelho/verde e o azul mudam em linhas diferentes, as faixas alternavam cinza e azulado. Isso dava as
    "micro linhas".
- **A correção (`fer-core/src/gfx.rs`):** os degradês agora têm pontilhado ordenado (matriz de Bayer 4×4).
  - Cada pixel escolhe entre os dois tons vizinhos conforme a posição, e o olho vê a passagem contínua.
  - O padrão é fixo, sem ruído que mexe entre quadros, e tem amplitude de 1 tom: invisível na escala real.
  - Vale para todo degradê vertical: barra das janelas, painel rápido, botões e círculos.
  - Cores sólidas continuam no caminho rápido de antes, idênticas pixel a pixel.
- **Teste novo:** `c3194_dark_vertical_gradient_has_no_bands_or_tinted_rows`.
  - Desenha a barra no tamanho do Surface Go.
  - Confere que nenhuma linha se afasta mais que ~1/3 de tom do valor ideal. Antes eram degraus de 1 tom inteiro.
  - Confere que, em blocos de 4 linhas, a cor só clareia e fica a menos de 0,12 tom do ideal.
  - Confere que cor sólida não ganha ruído.

## 2. "(sem driver de som)"
- A barra de volume do painel rápido agora mostra só `Volume N%`.
- O cartão de alarme do relógio também perdeu o aviso. Agora diz `Alarme · dias úteis`.

## Verificação
- `fer-core`: 320 testes passam. As 12 falhas são as mesmas antigas de antes.
- `fer-gui` compilado para o aparelho (`x86_64-fer-user`).
- Contratos: `test-c3194-degrade-sem-listras.py` 11/11. Os outros falham só nos casos antigos já conhecidos
  (c3169, c372–c376, c381, c392).
- Versão dos apps: `0.24.0-C3.194`.
