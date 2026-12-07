# Build e targets (C14)

## Dependências
- Rust (o `rust-toolchain.toml` pede stable + `rust-src`). O kernel e o
  userland usam `-Z build-std`; com stable os scripts ligam
  `RUSTC_BOOTSTRAP=1`. Para usar nightly: `FER_TOOLCHAIN=nightly`.
- `grub-mkrescue`/`grub-file` (Fedora: `grub2-tools-extra grub2-pc-modules`),
  `xorriso`, `python3`; `qemu-system-x86_64` para rodar.
- GRUB UEFI (obrigatório para o Surface Go, que só inicia por UEFI, e para o
  Instalador): Fedora `grub2-efi-x64-modules`, Debian/Ubuntu
  `grub-efi-amd64-bin`, Arch `grub`.
- `python3-cryptography`: opcional desde a C19 (sem ele a assinatura usa
  `tools/build/ed25519_puro.py`); obrigatório só para a chave protegida por
  senha (`make proteger-chave`) e para o `make test-tls`.
- `make c3-setup-build-help` mostra os comandos de instalação (não instala nada).

## Comandos
| Comando | O que faz |
|---|---|
| `make check` | `cargo check` dos membros de host do workspace |
| `make test` | testes de host: kernel + SDK (`test-kernel`) e bibliotecas Ring 3/modelos em `--release` (`test-userland`) |
| `make kernel` | `tools/build/build-kernel.sh` → `target/x86_64-unknown-none/release/feros-x86_64-boot` |
| `make userland` | `tools/build/build-userland.sh` → `build/*.nximg` e `build/apps/*.fer` |
| `make iso` | userland + kernel + GRUB → `build/feros-v0.25.0.iso` (também `./make-iso.sh`) |
| `make run` | QEMU com disco IDE e e1000 (também `./make-run.sh`) |
| `make contracts` | contratos estáticos herdados da C3 |
| `make validate` | insumos de build (manifests, alvo Ring 3, GRUB, scripts) |
| `make demo` | demonstração de host (Root Manager + IPC do kernel) |
| `make test-qemu` / `test-gui` / `test-net` / `test-tls` / `test-disks` | testes de ponta a ponta no QEMU |
| `make test-install-nvme` / `test-install-sd` | C19: o mesmo roteiro com o disco alvo num SSD NVMe ou num cartão SD (SDHCI) |
| `make test-install` | instala pela ISO num disco de 2 GiB, sobe por UEFI (OVMF), atualiza e testa a volta automática (`--update`: `tools/qemu/test-install.py`) |
| `make atualizacao` | C18: compila uma versão nova, assina (pede a senha da chave se protegida), confere, publica em `build/update` e serve na porta 8090; o FerOS instalado baixa sozinho em segundo plano e instala quando a pessoa mandar |
| `make proteger-chave` | C18: cifra a chave de assinatura com senha (a mesma chave) |
| `make test-freeze` | C18: QEMU: navegador, barra de endereço, minimizar e fechar a janela com uma página pesada carregando; confere que a interface responde |
| `make update` / `make serve-update` | repositório de atualização assinado em `build/update/feros/stable` e servidor HTTP na porta 8090 (chave privada em `~/.config/feros/update-ed25519.key`, fora do repositório) |
| `make build-arm64` / `build-arm32` | só o crate do kernel para AArch64/ARMv7 |

`--ignore-rust-version` é passado por padrão (`CARGO_FLAGS`): `opus1` declara
rust-version 1.98.

## Targets
- `x86_64-unknown-none`: kernel (`boot/x86_64`), `-C relocation-model=static`.
- `system/runtime/fer-rt/x86_64-fer-user.json`: programas Ring 3 (SSE2),
  ligados com `system/runtime/fer-rt/link.ld` (ver `.cargo/config.toml`).
  Saída em `target/x86_64-fer-user/userland/`.
- `aarch64-unknown-none`, `armv7a-none-eabihf`: crate do kernel.

## Linha de comando do kernel (GRUB)
`fer.selftest=0`, `fer.gui.force=1`, `fer.preempt=0`, `fer.smp=0`,
`fer.tickless=0`, `fer.bringup=0` (pula o preflight C13). O `grub.cfg` em
`boot/x86_64/grub/` traz uma entrada para cada uma.
