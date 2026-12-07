# C3.135.2 — Kernel layout NT-inspired

- Reorganiza os fontes do kernel em `nt`, `Ke`, `Mm`, `Ps`, `Io`, `Ob`, `Ex`, `Fs` e `HAL`.
- Mantém os identificadores de módulos no crate root com `#[path]`, minimizando mudanças de API interna.
- Preserva cópias de compatibilidade dos caminhos antigos `kernel/src/*.rs` e subdiretórios para scripts históricos.
- Não adiciona um Object Manager completo: `Ob` é apenas scaffold/documentação.
- Não altera deliberadamente o comportamento do kernel ou do userland.

## Verificação deste pacote

- Inspeção estrutural e verificação de integridade ZIP: executadas pelo empacotamento.
- `cargo test --workspace`: não executado neste ambiente (Cargo/Rust não instalado).
- Build bare-metal e boot QEMU: não executados neste ambiente.

## Fedora

```bash
sudo dnf install rust cargo nasm grub2-tools xorriso qemu-system-x86
cargo test --workspace
make iso
qemu-system-x86_64 -m 4G -smp 4 -cdrom build/feros.iso -serial stdio
```
Confira no `Makefile` o nome/caminho exato do artefato ISO gerado.
