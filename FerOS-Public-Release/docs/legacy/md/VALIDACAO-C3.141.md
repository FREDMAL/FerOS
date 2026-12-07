# Validação C3.141

## Contratos estáticos

Executar:

```sh
python3 scripts/test-c3141-beos-kernel-synchronization.py
```

O teste verifica a presença das APIs, ordenação atômica, proteção contra overflow,
hierarquia de travas, exportação e testes unitários.

## Validação de build

O pipeline completo deve ser executado no ambiente de desenvolvimento FerOS:

```sh
make c3-build
```

Neste ambiente de edição, a ausência de `rustc`/`cargo` impede afirmar que o
kernel Rust foi compilado. Os contratos estáticos não substituem `cargo test`,
compilação bare-metal, geração da ISO ou boot no QEMU/Surface Go.

## Segurança e limites

- As primitivas são spin-based e destinam-se a seções curtas.
- `Semaphore::acquire` e `ConditionVariable::wait_for_change` fazem espera ativa.
- Não há integração de sleep/wakeup com as filas do scheduler nesta etapa.
- O rastreamento de ranks é opt-in e requer uma instância por CPU/contexto.
- Não há desativação automática de IRQ nem detecção global de deadlock.
