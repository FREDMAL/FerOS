# FerOS ABI — versão inicial 1.0

## Regras obrigatórias
- Campos de estruturas públicas usam `u8/u16/u32/u64/i32/i64`.
- Não expor `usize`, `isize`, ponteiros, referências, `String`, `Vec` ou tipos
  internos do compilador em estruturas ABI.
- Estruturas binárias usam `#[repr(C)]`; wrappers escalares usam
  `#[repr(transparent)]`.
- Reservar campos explicitamente quando houver evolução prevista.
- Valores de status e discriminantes são números definidos, não dependem da
  ordem implícita de enums Rust.
- Endereços virtuais e físicos devem ser representados como inteiros de largura
  definida nos contratos; a validação de faixa é específica da arquitetura.

## Versão
`FER_ABI_MAJOR=1`, `FER_ABI_MINOR=0`. Mudanças incompatíveis incrementam MAJOR.
Mudanças compatíveis podem incrementar MINOR.

## Estruturas iniciais
- `FerVersion`: 8 bytes.
- `Handle`: 8 bytes; zero é inválido.
- `AbiInfo`: 8 bytes.
- `CapabilityDescriptor`: 24 bytes.
- `MessageHeader`: 16 bytes.

Os testes unitários dos crates verificam os tamanhos declarados.
