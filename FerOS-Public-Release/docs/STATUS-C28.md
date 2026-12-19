# C28 — navegador, etapa N3a: JavaScript em bytecode

O motor de JavaScript do navegador (`system/runtime/web-engine/jscore`) era só um interpretador de árvore: a cada
execução ele percorria a AST, procurava cada variável pelo nome (escopo a escopo, comparando textos), criava um escopo
novo a cada volta de `for (let …)` e gastava uma chamada recursiva por nó. A C28 traz o primeiro passo da etapa N3 do
`docs/ROADMAP-NAVEGADOR.md`: um **compilador da AST para bytecode de registradores e a máquina que o executa**
(`jscore/src/vm/`).

## Como funciona

- **Registradores.** Variável que nenhuma função interna enxerga vira um registrador da moldura: acesso por índice,
  sem nome. Os registradores de todas as molduras ficam numa pilha única do `Rt` (`vms`): uma chamada não aloca nada além
  disso.
- **Escopos do heap só para o que é capturado.** Uma análise de nomes livres das funções internas diz quais variáveis
  uma closure enxerga. Essas vão para um `Scope` (o mesmo do interpretador) numa posição fixa: o acesso é (saltos,
  posição). Os nomes continuam lá, então código que ainda roda na árvore acha tudo como antes.
- **Nomes que a tradução não resolve** (globais, variáveis de funções que rodam na árvore): procurados pelo nome, com
  cache da posição no escopo global e da propriedade no objeto global.
- **Inline caches de propriedade.** Cada leitura/escrita `o.x` lembra o objeto, onde achou (ele ou o protótipo direto)
  e a posição; a seguinte confere só isso. Getters, Proxy, nós do DOM e propriedades "virtuais" (`length`, índices) vão
  pelo caminho normal.
- **Controle completo:** `try/catch/finally` (inclusive `return`, `break` e `continue` atravessando vários `finally`),
  rótulos, `switch`, `for…in/of`, desestruturação com padrão e resto, `?.`, `??=`/`||=`/`&&=`, spread, templates
  (inclusive marcados), getters/setters, `super`, `new.target`, `arguments`, `await`.
- **Convivência com a árvore.** Geradores e `with` continuam no interpretador; classes são montadas por ele (os métodos
  rodam em bytecode). Os dois chamam um ao outro e veem os mesmos objetos.
- **Tradução em camadas.** Traduzir custa: uma função grande chamada uma vez (o invólucro de uma biblioteca, a
  inicialização de uma página) roda na árvore. Função pequena, com laço, ou chamada pela segunda vez é traduzida; um
  script só é traduzido se tem laço no nível de cima. Funções internas traduzidas são compiladas na primeira chamada,
  já sabendo onde estão as variáveis da de fora.
- **Limites iguais:** teto de passos (as instruções são contadas e conferidas nas voltas de laço e nas chamadas), prazo
  em tempo real, profundidade de chamadas (180) e pilha: 177 chamadas aninhadas com callbacks nativos cabem em 1 MiB nos
  dois motores (a pilha do motor é de 4 MiB).

## Linha de base (host, `cargo test --release -p jscore --test linha_de_base -- --ignored`, melhor de 3)

| Caso | Árvore (antes) | Bytecode (C28) | | Meta N3a |
|---|---:|---:|---:|---:|
| laço numérico (1e6 somas) | 455,0 ms | 61,6 ms | 7,4× | ≤ 60 ms |
| recursão fib(22) | 37,6 ms | 6,8 ms | 5,5× | ≤ 6 ms |
| propriedades (200 mil leituras) | 153,0 ms | 31,7 ms | 4,8× | ≤ 20 ms |
| vetor (50 mil push + sort) | 209,2 ms | 73,5 ms | 2,8× | ≤ 40 ms |
| closures e métodos (100 mil) | 91,9 ms | 30,6 ms | 3,0× | ≤ 15 ms |
| texto (20 mil concatenações) | 25,3 ms | 11,5 ms | 2,2× | ≤ 8 ms |
| JSON / regex | 5,4 / 13,5 ms | 4,7 / 7,8 ms | | |
| script minificado de 2,5 MiB | 383,8 ms | 396,8 ms | igual | ≤ 120 ms |
| **soma dos casos** | **992 ms** | **233 ms** | **4,3×** | |

O laço e a recursão estão praticamente na meta; propriedades, vetor, closures e texto ainda não. O script grande não
mudou porque 77% do tempo dele é a **análise sintática** (o parser), que a N3a não toca: é o próximo ponto para a carga
das páginas. Os números são do computador de teste; no Surface Go tudo é mais lento na mesma proporção.

**Bibliotecas de verdade** (`tests/bibliotecas.rs`, com os pacotes do npm baixados por `tools/vectors/js-libs.sh`):
lodash, underscore, moment, dayjs, handlebars, immutable, rxjs, d3, jQuery, preact, React, Vue, Alpine e Chart.js dão o
**mesmo resultado** na árvore, no bytecode em camadas e no bytecode com tudo traduzido. A carga delas leva o mesmo tempo
nos dois motores (a tradução em camadas evita gastar com código que roda uma vez). Três delas já davam erro no
interpretador antes (moment sem `setUTCMinutes`; d3 e jQuery fora de uma página): o bytecode dá o mesmo erro, e esses
são assuntos da N3b.

## Verificado aqui

- `jscore`: os 27 testes antigos rodam agora nos **dois motores, lado a lado**, mais os novos de `vm/tests.rs`
  (closures em laço, `finally` com `break`/`continue`/`return`, rótulos, desestruturação, caches que invalidam com
  `defineProperty`, protótipo e `freeze`, classes com `super`, limites); `fer-core` 413; `test-gui`, `test-freeze`
  (navegador com página pesada), `test-qemu.sh`, `test-surface` e `test-selfheal` no QEMU.

## Diferenças conhecidas

- `let`/`const` em registrador não tem a "zona morta": lido antes da declaração dá `undefined` em vez de
  `ReferenceError` (só programas errados notam; os que estão no heap continuam com a zona morta).
- `x++` num membro (`o.p++`) avalia `o` uma vez só (o interpretador avaliava duas, contra a especificação).

## Não verificado

Nada disto rodou no Surface Go. O ganho no aparelho deve ser parecido em proporção, mas não foi medido.

## C28.1 — Tela cheia no Vídeos e parser mais rápido

### Tela cheia
- Botão de tela cheia na barra do player (à esquerda da estrela); tecla `f` alterna; `Esc` sai da tela cheia
  e só o segundo `Esc` sai do player; voltar (◀) em tela cheia sai da tela cheia.
- **Automática:** com o vídeo tocando e ninguém mexendo nos controles por 60 s (`AUTO_FULL_SECS`), entra sozinha.
  Se a pessoa sair da tela cheia à mão, não entra de novo sozinha naquele vídeo.
- **Animação** (`shell/vids/fs.rs`, no_std, seguindo o modelo pedido): `FullscreenAnim { progress, target, speed
  2,4, top_bar_offset, bot_bar_offset }`, `ease_out_cubic`, `lerp`; as barras somem antes (`e*1,35`), o retângulo do
  vídeo vai da janela até a tela toda e o canto arredonda de 16 para 0. O retângulo vai direto para o recorte do
  plano de vídeo (o mesmo caminho de `draw_frame`), sem cópia a mais. Leva ~0,42 s; nada de estado fica pela metade
  se o vídeo é fechado no meio.
- Em tela cheia o título e a barra aparecem por cima do vídeo (título translúcido, barra com degradê) quando a
  pessoa toca, e somem como antes.

### Parser (carga das páginas grandes)
- Léxico: palavras-chave e pontuação por `match` no primeiro byte (em vez de procurar numa lista); nomes ASCII,
  strings sem escape e inteiros curtos lidos direto do texto, sem `String` no meio; tabela de nomes (o mesmo `a`,
  `e`, `t` repetido milhares de vezes num script minificado vira um contador do `Rc`, não uma alocação).
- Parser: olha um token à frente sem reler (`peek`) para rótulos e `x => …`; antes de tentar parâmetros de seta a
  cada `(`, uma varredura dos bytes até o `)` diz se vem `=>` (desiste e tenta do jeito antigo se achar barra ou crase).

| Caso (host, release) | C28 | C28.1 |
|---|---:|---:|
| script minificado de 2,5 MiB (análise + execução) | 384–397 ms | 203–212 ms |
| só a análise do mesmo script | — | 124 ms |
| script de 252 KiB | 37 ms | 17–19 ms |

A meta de 120 ms para o total ainda não foi alcançada: o que sobra é quase todo alocação dos nós da árvore
(`Box`/`Vec` por expressão). O próximo passo para ele é uma arena de nós.

### Verificado
- `fer-core` 416 testes (3 novos: tela cheia pelo botão e sozinha depois de 1 min; quadros da animação; curva);
  `jscore` com 2 testes novos (setas com a varredura, léxico rápido igual ao antigo) e os testes de equivalência da
  pontuação; 14 bibliotecas reais dão o mesmo resultado nos dois motores.
- QEMU: `test-gui`, `test-freeze --rounds 2`, `test-qemu.sh`, `test-surface`, `test-video-disco`.

### Não verificado
Nada disto rodou no Surface Go: nem a animação no painel de verdade, nem o tempo do parser no Pentium 4415Y.
