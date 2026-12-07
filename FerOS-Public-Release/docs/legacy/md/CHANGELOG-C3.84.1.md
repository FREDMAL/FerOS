# C3.84.1 — correção de compilação do snapshot EFI

- Corrige a estrutura `EfiAudit` em `kernel/src/bootmap.rs`, adicionando o campo `first_intersection_attributes: u64` que já era preenchido pelo parser e consumido pelo log e pela syscall.
- Mantém a ABI de 64 bytes da syscall 48, sem alterar offsets nem permissões.
- Nenhuma política de memória foi afrouxada: a região 0x8bcde000..0x8bede000 permanece protegida; DMA, bus-master, CE, reset e envio de firmware continuam desativados.
- Não altera touchscreen, áudio, bateria ou demais drivers.

## Validação

O erro reportado era uma inconsistência de estrutura Rust: o parser `EfiMmapAudit` possuía `first_intersection_attributes`, mas o snapshot público `EfiAudit` não. A correção adiciona o campo ausente.

Testes estáticos podem ser executados com `python3 scripts/test-c384-efi-runtime-classification.py` e `python3 scripts/test-c3-contracts.py`. A compilação completa deve ser confirmada no ambiente do usuário com `make iso`.
