# FerOS C3.158.1 — Kernel UserSpace Lifetime Fix

## Correção

Corrigido o erro Rust E0716 em `kernel/src/Ke/kernel.rs`, dentro de `spawn_child_user_image`. O backend `KernelFrames` agora fica armazenado em uma variável local mutável (`frames`) durante todo o empréstimo de `UserSpace`, evitando que uma referência mutável a um temporário expire antes das chamadas `check` e `read`.

## Diagnóstico do log C3.158

O log confirma que `fer-gui`, `disk-svc`, `net-svc` e `media-svc` compilaram, e os pacotes `.fer` foram gerados. A falha restante ocorreu na compilação do kernel por E0716. Os avisos de imports não utilizados não interromperam a compilação.

## Validação

Adicionado `scripts/test-c3158-1-kernel-userspace-lifetime.py` ao alvo `make test-c3-contracts`. O teste verifica que o backend possui vida útil suficiente e que a validação/leitura continuam dentro do escopo do empréstimo.

A compilação Rust/ISO precisa ser confirmada no Fedora com `make iso`; o ambiente de preparação não possui `cargo`/`rustc`.
