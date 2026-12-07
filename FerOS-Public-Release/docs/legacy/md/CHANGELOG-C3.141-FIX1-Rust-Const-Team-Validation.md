# C3.141-FIX1 — Correção de compilação Rust

## Erro corrigido

O build bare-metal falhava em `kernel/src/architecture/team/model.rs:101` porque
`Team::validate_member` era declarada `const fn` e comparava `Option<usize>` com
`Some(self.leader_slot)`. A implementação de `PartialEq` para `Option` não estava
disponível como operação const no Rust 1.102.0-nightly usado no build.

## Correção

`Team::validate_member` passou de `pub const fn` para `pub fn`. A validação é
executada em runtime no caminho de criação/validação de threads e não precisa
ser avaliada em tempo de compilação. Nenhuma feature experimental foi ativada
e nenhuma regra de validação foi alterada.

## Escopo

- Mantém o modelo Team/Thread e as verificações de owner.
- Mantém a ABI e o layout dos processos.
- Não altera as primitivas de sincronização C3.141.
- Corrige exatamente o erro E0658/E0658 associado à comparação const.
