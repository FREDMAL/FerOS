# Fer C3.25.1 — Correção pontual de compilação

## Erro reportado
`E0599: no method named to_string found for reference &'static str` em `userland/xhcicore/src/driver.rs`.

## Causa
O crate importa `alloc::string::String`, mas não importa o trait `ToString`. O método `.to_string()` depende desse trait estar no escopo. Em código `no_std` com `alloc`, isso não é garantido pelo prelude.

## Correção
A expressão foi alterada de:
`"...".to_string()`
para:
`String::from("...")`

`String::from` está disponível pela importação existente de `alloc::string::String`, sem acrescentar dependência ou trait.

## Escopo
Somente a construção da mensagem de estado fatal foi alterada. Nenhuma lógica xHCI, DMA, Command Ring, Transfer Ring, USB Mass Storage ou GUI foi modificada nesta correção.

## Validação
- Inspeção do erro e do import real: aprovada.
- Contratos estáticos: executar e registrar no pacote.
- Patch dry-run contra C3.25: executar e registrar no pacote.
- Compilação completa no ambiente de desenvolvimento do usuário: ainda necessária; o ambiente de preparação não possui `cargo`/`rustc`.
