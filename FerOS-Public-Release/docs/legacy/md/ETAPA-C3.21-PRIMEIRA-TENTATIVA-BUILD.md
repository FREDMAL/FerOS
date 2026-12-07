# Fer — Etapa C3.21
## Primeira tentativa real do pipeline de compilação

**Base:** `Fer-v0.24.1-Etapa-C3.20-Preparacao-Host-Build.zip`  
**Escopo:** executar o pipeline existente `make c3-build`, registrar a saída integral e não mascarar falhas.

### Implementação
- Adicionado `scripts/run-c3-build-capture.py`.
- Adicionado o alvo `make c3-build-capture`.
- A captura executa `make c3-build`, salva `build/c3-build-capture.log` e `build/c3-build-capture.json`, e propaga o código de saída original.
- O procedimento não instala dependências e não transforma uma falha em sucesso.

### Resultado da tentativa real
O comando `make c3-build-capture` foi executado. O pipeline foi interrompido pelo pré-flight antes de iniciar qualquer compilação Rust.

**Código de saída:** `2`  
**Status:** `BLOCKED_OR_FAILED` (bloqueado por dependências ausentes; não é uma aprovação).

Dependências obrigatórias ausentes:
1. `cargo`
2. `rustc`
3. `rustup`
4. `grub-mkrescue` ou `grub2-mkrescue`
5. `xorriso`
6. Toolchain `nightly` com `rust-src` e target `x86_64-unknown-none` — não verificável porque `rustup` está ausente.

`qemu-system-x86_64` não é exigido pelo perfil build; será necessário nas etapas de boot e integração.

### Verificações executadas
- `make test-c3-contracts`: **20/20 aprovados**.
- `scripts/validate-c3-build-inputs.py`: **15/15 aprovados**.
- `as --64 kernel/src/trap.S`: aprovado.
- `python3 -m py_compile` nos scripts Python alterados: aprovado.
- `make -n c3-build`: aprovado (expansão do pipeline, não execução do build).
- `make -n check`: aprovado (expansão da suíte completa).
- Captura da tentativa: executada e preservada.
- Integridade do ZIP e teste de aplicação do patch: verificados na montagem do pacote.

### Limites e próximo passo
Nenhum `cargo build`, `cargo test`, empacotamento Ring 3, geração de ISO ou boot QEMU foi executado, pois o pré-flight interrompeu o pipeline antes dessas fases. Nenhum código do kernel, Assembly ou política de preempção foi alterado nesta etapa.

Para continuar em um host Linux com as dependências instaladas:
```bash
bash scripts/setup-c3-host.sh --prepare-build
make c3-build-capture
```
Depois de uma captura bem-sucedida, conferir `build/c3-build-capture.json` e `build/c3-build-capture.log`. A etapa seguinte deverá corrigir erros reais de compilação, se houver, antes de validar a ISO.
