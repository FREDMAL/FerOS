# Fer v0.24.1 — Etapa C3.17
## Preparação guiada do host de desenvolvimento

### Objetivo
Reduzir o trabalho manual para preparar um host Linux capaz de compilar o kernel,
construir a ISO e executar as suítes no QEMU, preservando uma separação explícita
entre diagnóstico, exibição de comandos e instalação.

### Implementação
- Criado `scripts/setup-c3-host.sh`.
- Receitas de pacotes para Debian/Ubuntu e derivados, Fedora e Arch/Manjaro.
- Dependências cobertas: compilador/ferramentas de build, Python, Pillow,
  cryptography, QEMU x86_64, GRUB e xorriso.
- Instalação Rust opcional via `rustup-init` oficial, transferido por HTTPS com
  validação TLS, sem `curl | sh`; instala toolchain `nightly`, componente
  `rust-src` e target `x86_64-unknown-none`.
- Modos disponíveis:
  - `--help`: mostra a ajuda; é o modo padrão e não altera o host.
  - `--print-commands`: mostra comandos para a distribuição detectada, sem executá-los.
  - `--install-system-deps`: instala pacotes do sistema, usando `sudo` quando necessário.
  - `--install-rust`: instala rustup/nightly no usuário atual.
  - `--all`: executa explicitamente as duas instalações.
- Criado `make c3-setup-help` para exibir as instruções sem instalar.
- Acrescentados três testes estáticos para verificar que a instalação é opt-in,
  que o download Rust usa HTTPS e que o alvo Make apenas imprime comandos.

### Como usar
```bash
# Apenas exibir comandos; não instala nada
make c3-setup-help

# Instalar dependências do sistema (requer sudo ou root)
bash scripts/setup-c3-host.sh --install-system-deps

# Instalar Rust nightly para o usuário atual
bash scripts/setup-c3-host.sh --install-rust

# Executar ambas as instalações explicitamente
bash scripts/setup-c3-host.sh --all

# Após a instalação, em novo terminal
source "$HOME/.cargo/env"
make c3-preflight
```

### Segurança e compatibilidade
- Nenhuma instalação é executada no modo padrão ou com `--print-commands`.
- A instalação de pacotes do sistema é explícita e pode solicitar privilégios administrativos.
- O instalador automático de Rust nesta etapa limita-se a Linux x86_64.
- Distribuições não reconhecidas recebem instruções de adaptação, sem tentativa
  automática de usar um gerenciador desconhecido.
- O download de `rustup-init` é feito do domínio oficial `static.rust-lang.org`
  por HTTPS/TLS; o arquivo é executado depois de baixado, não por pipe.

### Resultado nesta execução
- `bash -n scripts/setup-c3-host.sh`: aprovado.
- `bash scripts/setup-c3-host.sh --print-commands`: aprovado; detectou Debian
  neste ambiente e apenas imprimiu os comandos.
- `make test-c3-contracts`: 11 testes aprovados.
- Não foram executados `--install-system-deps`, `--install-rust` ou `--all`.
- Não foi realizada compilação Rust, geração de ISO ou inicialização do QEMU.
- Preempção e caminho `RunSaved` continuam desabilitados.

### Próxima ação
Executar a preparação explícita no host Linux do usuário, depois rodar
`make c3-preflight`. Com todos os requisitos presentes, a etapa seguinte poderá
tentar a compilação e os testes dinâmicos, sem presumir que serão aprovados.
