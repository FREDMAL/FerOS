# Fer v0.24.1 — Etapa C3.19
## Pipeline sequencial de build e separação dos pré-requisitos

### Base
- Entrada: `Fer-v0.24.1-Etapa-C3.18-Validacao-Build-ISO.zip`.
- Objetivo: tornar explícita a diferença entre os requisitos para compilar/gerar a ISO e os requisitos adicionais para executar a suíte completa em QEMU.

### Alterações
- `scripts/check-c3-environment.py` agora aceita `--profile build` e `--profile full`.
- Perfil `build`: exige Rust/Cargo/rustup, GRUB ISO builder e xorriso; não bloqueia a compilação/ISO pela ausência do QEMU nem das dependências específicas dos testes de rede/TLS.
- Perfil `full`: mantém QEMU e os módulos Python Pillow/cryptography como requisitos, incluindo a verificação dos modelos `qemu64` e `max`.
- O preflight grava no JSON o estágio C3.19 e o perfil selecionado.
- Novo alvo `make c3-preflight-build` para a validação focada em compilação/ISO.
- Novo alvo `make c3-build`, sequencial e fail-fast: preflight build, validação dos insumos, contratos estáticos, testes do workspace do kernel, testes do userland e geração da ISO.
- `make check` permanece como pipeline completo, com QEMU e suites de integração.
- Suíte estática ampliada para 16 testes.

### Verificações executadas
- `python3 scripts/test-c3-contracts.py`: **16/16 aprovados**.
- `python3 scripts/validate-c3-build-inputs.py`: **15/15 aprovados**.
- `bash -n` nos scripts de build, ISO, QEMU e preparação do host: aprovado.
- `make -n c3-build`: aprovado; confirmou a ordem sequencial do pipeline.
- `make -n check`: aprovado; expansão do pipeline completo conferida.
- `as --64 kernel/src/trap.S`: aprovado; objeto ELF x86-64 relocável gerado.
- `make c3-build`: executado; interrompido corretamente no preflight antes de iniciar qualquer compilação.

### Bloqueadores observados no host atual
O perfil `build` identificou **6 requisitos obrigatórios ausentes** e 1 aviso:
- Cargo, rustc e rustup ausentes; toolchain nightly/rust-src/target não verificável.
- `grub-mkrescue`/`grub2-mkrescue` ausente.
- `xorriso` ausente.
- `grub-file`/`grub2-file` ausente (aviso, verificação opcional no script de ISO).

O perfil `build` dispensou corretamente QEMU e os módulos Python extras como requisitos para a etapa de compilação/ISO. Pillow e cryptography estavam disponíveis.

### O que não foi validado
- Nenhum `cargo test` ou `cargo build` foi executado, pois Cargo/Rust não estão disponíveis.
- Nenhum binário Ring 3 foi produzido.
- Nenhuma ISO foi gerada ou validada com GRUB/xorriso.
- Nenhum boot QEMU foi executado.

### Segurança
- Nenhuma alteração em código Rust de runtime ou Assembly.
- Preempção continua desabilitada; `RunSaved` permanece bloqueado.
- Nenhuma instalação de pacotes foi executada.

### Próximo passo
Preparar um host Linux com `make c3-setup-help` e instalar as dependências de forma explícita. Em seguida, executar `make c3-preflight-build` e `make c3-build`; só depois avançar para `make check` e a validação QEMU completa.
