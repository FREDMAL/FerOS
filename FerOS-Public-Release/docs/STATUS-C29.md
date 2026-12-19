# C29 — navegador, etapa N3b (1ª parte): geradores, `async` de verdade, `Proxy` e `Reflect`

Até a C28 o motor de JavaScript (`system/runtime/web-engine/jscore`) **não tinha geradores** (`function*` dava erro) e o
`await` era de mentira: o interpretador esvaziava as microtarefas ali mesmo e, se a promessa dependesse de um timer ou
da rede, seguia com `undefined`. A C29 faz as funções pararem de verdade, como a especificação manda.

## Corrotinas na VM (`jscore/src/vm/coro.rs`)

Uma moldura do bytecode é só registradores, posição, escopo e profundidade. Num `yield` ou `await` a VM grava onde está
e volta; os registradores saem da pilha única para dentro do objeto gerador e voltam para o topo da pilha no próximo
`next()`. Nada da pilha do Rust fica preso: um gerador pode ficar parado para sempre, e mil funções `async` esperando a
rede não gastam pilha nenhuma.

- **Geradores** (`function*`, métodos `*m()`, em classes e objetos): `next(v)`, `throw(e)` (entra como exceção no ponto
  do `yield`, os `catch` da função pegam) e `return(v)` (entra como `return` no mesmo ponto, os `finally` abertos rodam).
  Os parâmetros rodam na chamada; o corpo, no primeiro `next()`. `yield*` repassa `next`/`throw`/`return` ao iterador
  de dentro (o algoritmo da especificação, em instruções). Gerador rodando que chama o próprio `next()`: `TypeError`.
- **`async` de verdade:** a função roda até o primeiro `await` e devolve a promessa; cada `await` assina a promessa e a
  função continua numa microtarefa, na ordem certa em relação ao resto. `await` de algo que só decide depois (timer,
  rede, um `then` do usuário) agora espera de fato.
- **Geradores `async`** (`async function*`) com fila de pedidos e uma promessa por `next()`, e **`for await`**, inclusive
  sobre iteráveis comuns (cada valor é esperado).
- Funções `async` que o compilador recusa (`with` dentro) continuam na árvore com o `await` antigo.

## Iteração preguiçosa

- `for…of` não transforma mais o iterável num array inteiro antes de começar: um gerador sem fim pode ser percorrido até
  um `break`. Arrays, strings, `Set` e `Map` continuam pelo caminho rápido (por posição).
- Saindo antes do fim (`break`, `return`, exceção, `break` de um laço de fora), o iterador é **fechado** (`return()`),
  por um `finally` invisível. `continue` não fecha.
- Desestruturação de array (`const [a, b] = it`) pega só os itens usados e fecha o iterador.
- O mesmo vale no interpretador de árvore.

## `Proxy` e `Reflect`

- As 13 armadilhas: `get`, `set`, `has`, `deleteProperty`, `ownKeys`, `getOwnPropertyDescriptor`, `defineProperty`,
  `getPrototypeOf`, `setPrototypeOf`, `isExtensible`, `preventExtensions`, `apply`, `construct`. Antes faltavam cinco, e
  erros lançados nas armadilhas `has` e `deleteProperty` sumiam.
- `instanceof` passa pela armadilha `getPrototypeOf`; `Object.keys(proxy)` lista só as enumeráveis (pelo
  `getOwnPropertyDescriptor`, ou no alvo).
- `Proxy.revocable` revoga de verdade (antes o `revoke` não fazia nada).
- Os 13 métodos do `Reflect` com o comportamento da especificação: devolvem `false` em vez de lançar (`set`,
  `defineProperty`, `setPrototypeOf`), `Reflect.set` com receptor diferente chama o setter com ele, `apply`/`construct`
  aceitam qualquer lista.
- `Object.setPrototypeOf` recusa ciclos e objetos não extensíveis.

## De carona

- `Date.prototype.setUTC*` (o moment.js em modo `utc()` dava erro): o teste das bibliotecas reais agora passa no moment.

## Verificado

- `jscore`: 6 testes novos com 97 casos, todos nos dois motores, e os mesmos 97 casos rodados no Node 22: resultado
  igual em todos. Os testes antigos passam (um caso antigo de `Proxy` esperava uma chave que não existe no alvo; corrigido
  para o que o V8 dá).
- 14 bibliotecas reais: o mesmo resultado nos dois motores; moment.js passou a funcionar.
- `fer-core` 416 testes; QEMU: `test-gui`, `test-freeze --rounds 2`, `test-surface`, `test-qemu.sh` (falhou uma vez
  em três rodadas, sem o registro da falha; as outras duas passaram).
- Linha de base: os mesmos tempos da C28.1.

## Ainda falta na N3b

`Symbol` completo (`toPrimitive`, `hasInstance`, `toStringTag` usados pelo motor), `BigInt`, `DataView`, `WeakRef`,
módulos ES (`import`/`export`, `<script type=module>`), `Intl` mínimo. d3 e jQuery continuam falhando no teste das
bibliotecas (já falhavam antes).

## Não verificado

Nada disto rodou no Surface Go.
