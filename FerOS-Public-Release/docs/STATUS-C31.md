# C31 — navegador, etapa N3b (2ª parte): `Symbol` completo, `BigInt`, arrays tipados de verdade, `WeakRef`, módulos ES e `Intl`

Com a C29 (geradores, `async`, `Proxy`) e esta C31, a N3b do roteiro (`docs/ROADMAP-NAVEGADOR.md`) está completa: a
linguagem que as páginas de hoje usam existe no motor (`system/runtime/web-engine/jscore`), nos dois caminhos
(bytecode e árvore), com o mesmo resultado do Node 22 em todos os casos de teste.

## `Symbol` completo (`src/builtins_sym.rs`)

- O motor consulta os símbolos bem conhecidos: `Symbol.toPrimitive` (no ToPrimitive, com a dica `"default"` em `+` e
  `==`, `"number"` e `"string"`), `Symbol.hasInstance` (`instanceof`), `Symbol.toStringTag`
  (`Object.prototype.toString`), `Symbol.isConcatSpreadable` (`concat`), `Symbol.match`/`matchAll`/`replace`/`search`/
  `split` (os métodos de texto passam o trabalho ao objeto; `RegExp.prototype` tem os cinco), `Symbol.species`
  (getters nos construtores) e `Symbol.unscopables`.
- `Symbol()` sem descrição (`description` é `undefined`), `Symbol.keyFor`, `new Symbol()` dá `TypeError`.
- `Date` sem dica vira texto (`new Date() + ''`), como manda a especificação (antes virava número).

## `BigInt` (`src/bigint.rs`, `src/builtins_big.rs`)

- Inteiros de precisão arbitrária (dígitos de 32 bits; divisão longa de Knuth, conferida com uma divisão bit a bit em
  400 casos aleatórios). Literais `123n`, `0xffn`, `1_000n`; `typeof` dá `"bigint"`.
- Todos os operadores: `+ - * / % **`, bit a bit em complemento de dois infinito, `<< >>` (`>>>` é erro), `++`/`--`,
  `-x`, `~x`; misturar com Number é `TypeError`; comparações com Number e texto pelo valor matemático.
- `BigInt()`, `BigInt.asIntN`/`asUintN`, `toString(base)`, `toLocaleString`; `Number(10n)`; `JSON.stringify` dá erro
  (ou usa `toJSON`).

## Memória binária (`src/typed.rs`, `src/builtins_typed.rs`)

- `ArrayBuffer` guarda os bytes; os 11 arrays tipados (`Uint8Array` … `BigUint64Array`) e o `DataView` são **visões**
  sobre eles: `new Uint8Array(float32.buffer)` vê os bytes do outro, `subarray` compartilha, `DataView` lê e escreve
  com a ordem de bytes escolhida. Antes os arrays tipados eram arrays comuns e `DataView` não existia.
- `%TypedArray%` com os métodos da especificação (`set`, `subarray`, `slice`, `sort` numérico, `map`/`filter` que
  devolvem o mesmo tipo, `copyWithin`, `with`, `toSorted`…), `Uint8ClampedArray` arredonda meio para o par,
  `ArrayBuffer.prototype.slice`/`transfer`, `ArrayBuffer.isView`, `SharedArrayBuffer` (o mesmo buffer: não há outras
  threads de JavaScript). `TextEncoder.encodeInto`; `TextDecoder` aceita buffer, array tipado e `DataView`.
- O bytecode lê e grava índices de arrays tipados direto, sem passar por texto.
- `Response.arrayBuffer()` e o `arraybuffer` do `XMLHttpRequest` devolvem um `ArrayBuffer` de verdade.

## `WeakRef` e coleções fracas (`src/builtins_weak.rs`)

- `WeakRef`, `FinalizationRegistry` (com `unregister`), e `WeakMap`/`WeakSet` só aceitam objetos (e símbolos não
  registrados) e não têm `size`, `clear` nem iteração. O heap do motor dura o tempo da página e não coleta no meio,
  então `deref()` sempre devolve o alvo e a limpeza nunca é chamada — o que a especificação permite.

## Módulos ES (`src/module.rs` e o carregador no `src/prelude.js`)

- `import`/`export` em todas as formas (padrão, nomeados, `* as`, `export *`, `export * as`, reexportação, nomes em
  texto, `export default` de expressão, função e classe), `import()` dinâmico e `import.meta` (`url`, `resolve`).
- Ligações vivas: quem importa vê o valor de agora (`export let n` que muda aparece mudado); importações circulares
  funcionam (funções existem antes de qualquer módulo rodar); atribuir a um nome importado é `TypeError`; nome que não
  existe é `SyntaxError` na ligação; erro ao rodar um módulo fica guardado e chega a quem importou.
- O escopo de um módulo não vaza para `window`; código de módulo é estrito (`this` de uma chamada solta é
  `undefined`). `await` no topo do módulo é aceito.
- Na página: `<script type="module">` (com `src` ou embutido) roda depois dos scripts clássicos, em ordem, e o
  `DOMContentLoaded` espera por ele; os arquivos baixam em paralelo pela rede da página (o mesmo caminho do `fetch`).
  `<script nomodule>` deixa de rodar.
- Nomes sem caminho (`import 'react'`) precisam de mapa de importação, que ainda não existe: o erro diz isso.

## `Intl` mínimo (`src/builtins_intl.rs`)

- Português do Brasil e inglês (outros idiomas caem no inglês, com a vírgula decimal de quem a usa), com os textos do
  ICU do Node 22: `NumberFormat` (decimal, moeda, porcentagem, unidade, compacto como `1,2 mil`, dígitos
  significativos, `formatToParts`, `resolvedOptions`; arredonda pelo texto decimal, como o ICU: 1,005 → 1,01),
  `DateTimeFormat` (estilos `full`…`short`, campos avulsos, 12/24 h, fusos UTC e do Brasil, `formatToParts`),
  `Collator` (acento e maiúscula por nível, `numeric`), `PluralRules` (cardinal e ordinal), `RelativeTimeFormat`
  (`ontem`, `há 2 dias`, `in 3 hours`), `ListFormat`, `getCanonicalLocales`, `supportedLocalesOf`.
- `toLocaleString` de número, BigInt e data, `toLocaleDateString`/`TimeString` e `localeCompare` passam por eles.

## De carona

- **Buracos de array**: `new Array(3)`, `[1, , 3]` e `a[10] = x` além do fim deixam buracos que `map`, `forEach`,
  `filter`, `reduce`, `some`, `every`, `indexOf`, `flat` e `Object.keys` pulam (antes viravam `undefined`). Era isso
  que derrubava o **d3**.
- O motor nasce com um documento em branco (`<html><head></head><body></body></html>`, como o `about:blank`):
  o **jQuery** conferia `document.documentElement` ao carregar.
- O iterador de array lê só o item da vez (antes copiava o array inteiro a cada passo).
- O enxugador de HTML do `net-svc` (`netcore::slim`) apagava o código dos `<script type="module">` embutidos (não
  rodavam em lugar nenhum): agora fica. Foi o QEMU que mostrou: no host tudo passava.

## Verificado

- `jscore`: 8 testes novos com 105 casos nos dois motores (mais 2 da aritmética do BigInt), cada resposta esperada vinda do Node 22 (os 16 casos de
  módulos rodaram no Node como arquivos `.js` de verdade), e um teste de página com módulos e rede simulada. Os testes
  antigos passam (52 no total).
- Bibliotecas reais: as 14 dão o mesmo resultado nos dois motores e agora **todas carregam** — d3 e jQuery falhavam
  desde a C28.
- Linha de base: soma dos casos 175 ms (C28: 233 ms), sem piora.
- `fer-core` 418 testes (um novo: a página de módulos inteira pelo navegador, com a rede simulada).
- QEMU: `python3 tools/qemu/test-net.py --modulos` abre no navegador uma página com `<script type=module>` servida
  por um servidor HTTP de verdade; os módulos baixam, rodam e mandam o resultado (BigInt, Intl e DataView) num
  `fetch`, e a página mostra `MODULOS 15511210043330985984000000_1.234,5_1_42`. Também `test-gui`, `test-qemu.sh`,
  `test-freeze --rounds 2`, `test-grid8`. (O resto do `test-net` ainda procura o registro do navegador de antes da
  C3.184, quando ele morava na interface; por isso o modo `--modulos`.)
- Contrato: `tools/contracts/test-c31-n3b-parte2.py`.

## Não verificado

Nada disto rodou no Surface Go. Mapas de importação, módulos JSON/CSS, `Intl.Segmenter`/`DisplayNames` e fusos com
horário de verão ficaram de fora.
