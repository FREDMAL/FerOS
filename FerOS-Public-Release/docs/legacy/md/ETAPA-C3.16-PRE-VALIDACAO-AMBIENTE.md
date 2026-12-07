# Fer v0.24.1 — Etapa C3.16
## Pré-validação automatizada do ambiente de desenvolvimento

### Objetivo
Adicionar um diagnóstico reproduzível antes do fluxo de compilação, geração de ISO
e execução no QEMU. A etapa identifica dependências ausentes sem iniciar operações
de build ou boot e sem confundir ambiente preparado com testes aprovados.

### Implementação
- Criado `scripts/check-c3-environment.py`, usando apenas a biblioteca padrão do Python.
- Verifica executáveis: Python 3, Make, GNU `as`/`ld`, Cargo, Rustc, Rustup,
  QEMU x86_64, GRUB ISO builder e `xorriso`.
- Quando Rustup está disponível, verifica a toolchain selecionada por
  `FER_TOOLCHAIN` (padrão `nightly`), `rust-src` e o target
  `x86_64-unknown-none`.
- Confere se o QEMU lista a máquina `pc` e os modelos de CPU `qemu64` e `max`.
- Verifica dependências Python dos testes de rede/TLS (`Pillow` e `cryptography`).
- Confere os arquivos essenciais do projeto e a sintaxe dos scripts Bash usados
  para compilar e testar.
- Oferece saída humana e `--json` para automação.
- Adicionado `make c3-preflight`; o alvo `make check` executa a pré-validação
  primeiro e falha cedo quando faltam requisitos obrigatórios.

### Uso
```bash
# Diagnóstico antes de compilar
make c3-preflight

# Relatório legível por máquina
python3 scripts/check-c3-environment.py --json

# Fluxo completo (pré-validação primeiro)
make check
```

Para usar toolchain alternativa, o diagnóstico respeita `FER_TOOLCHAIN`,
por exemplo `FER_TOOLCHAIN=stable make c3-preflight`. Isso não altera a
recomendação de usar a toolchain oficial definida em `rust-toolchain.toml`.

### Limites
A pré-validação não compila Rust, não gera ISO, não executa os testes de integração
e não inicializa o QEMU. Um resultado aprovado significa somente que os requisitos
verificados estão presentes. A aprovação dinâmica exige executar e guardar os logs
de `make test`, `make test-userland`, `make iso`, `make test-qemu` e das suítes
adicionais pertinentes.

A preempção e o caminho `RunSaved` continuam explicitamente bloqueados. Esta
etapa não altera o comportamento do kernel nem o Assembly de entrada/saída.

### Resultado neste ambiente
O script foi executado nesta entrega e retornou bloqueio, como esperado neste
ambiente. Foram encontrados 7 requisitos obrigatórios ausentes: `cargo`, `rustc`,
`rustup` (e, por consequência, toolchain nightly/rust-src/target), `qemu-system-x86_64`,
`grub-mkrescue`/`grub2-mkrescue` e `xorriso`. O verificador opcional
`grub-file`/`grub2-file` também não está disponível.

Python 3, Make, GNU `as`, GNU `ld`, Pillow, `cryptography`, os arquivos essenciais
e a sintaxe Bash verificada estão presentes. Os 8 testes de contrato (6 anteriores + 2 novos testes de regressão da C3.16) foram aprovados.
Não foi declarado build Rust, geração de ISO ou boot QEMU.
