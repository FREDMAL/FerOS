# Fer v0.24.1 — Etapa C3.20
## Preparação explícita do host Linux para a primeira compilação real

### Base
- Entrada: `Fer-v0.24.1-Etapa-C3.19-Pipeline-Build-ISO.zip`.
- Objetivo: tornar reproduzível a preparação do host para build/ISO, sem exigir QEMU quando o objetivo for apenas compilar e gerar a ISO.

### Alterações
- `scripts/setup-c3-host.sh` ganhou `--install-build-deps`, que instala dependências de compilação/ISO sem instalar QEMU.
- Novo modo `--prepare-build`: instala dependências de build, instala rustup + nightly + rust-src + `x86_64-unknown-none`, atualiza o PATH do processo e executa `check-c3-environment.py --profile build`.
- `--install-system-deps` e `--all` continuam como caminhos completos, incluindo QEMU.
- Novo alvo `make c3-setup-build-help` para exibir os comandos de build sem executar instalações.
- Suíte estática ampliada para testar a separação entre build-only e full setup e confirmar que instalação é sempre opt-in.
- Relatórios JSON e mensagens de preflight identificam C3.20.

### Segurança operacional
- O modo padrão continua sendo `--help`; nenhum pacote é instalado implicitamente.
- `--prepare-build` requer aprovação explícita, privilégios sudo/root e acesso à rede para baixar pacotes e Rust oficial.
- A instalação é limitada a pacotes do sistema e toolchain; não altera código de runtime do kernel.
- Preempção permanece desabilitada e `RunSaved` continua bloqueado.

### Verificações executadas
- `bash -n scripts/setup-c3-host.sh`: aprovado.
- `bash scripts/setup-c3-host.sh --help`: aprovado; apenas exibe ajuda.
- `bash scripts/setup-c3-host.sh --print-build-commands`: aprovado; não instala nada.
- `make c3-setup-build-help`: aprovado.
- `python3 scripts/test-c3-contracts.py`: resultado registrado no pacote.
- `python3 scripts/validate-c3-build-inputs.py`: resultado registrado no pacote.
- `make -n c3-build`: expansão do pipeline conferida.
- `as --64 kernel/src/trap.S`: montagem conferida.

### Limitações deste ambiente
- `cargo`, `rustc`, `rustup`, `grub-mkrescue` e `xorriso` não estão disponíveis no host de execução.
- Não foi executado `--prepare-build`, pois ele instala pacotes e baixa componentes externos; isso exige autorização explícita e rede funcional.
- Consequentemente, não houve `cargo test`, compilação real, geração da ISO ou boot QEMU nesta etapa.

### Próximo passo operacional
Em uma máquina Linux suportada, executar `bash scripts/setup-c3-host.sh --prepare-build`. Se o preflight finalizar aprovado, executar `make c3-build`. Depois instalar QEMU e dependências adicionais, executar `make check`.
