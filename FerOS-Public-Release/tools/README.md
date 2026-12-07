# Ferramentas

| Pasta | Conteúdo |
|---|---|
| `build/` | `toolchain.sh`, `build-kernel.sh`, `build-userland.sh`, `build-iso.sh`, `run-qemu.sh`, preflight do ambiente, validação de insumos, captura do pipeline |
| `fer-pack/` | `pack-image.py`: ELF Ring 3 → módulo NXIMG1 / pacote `.fer` |
| `qemu/` | testes de ponta a ponta (boot, discos, GUI, rede, TLS) e fixtures |
| `contracts/` | contratos estáticos herdados da C3 (`make contracts`) |
| `bench/` | comparação de baselines H1 |
| `generators/` | geradores de fontes, sons, músicas e fixtures de vídeo |
| `vectors/` | vetores de referência de áudio, vídeo e WPA2 |
| `golden-tests/wmi/` | gerador dos vetores WMI do ath10k |
| `fuzz/` | fuzzer de host (workspace próprio) |
| `host-demo/` | demonstração de host: Root Manager + IPC do kernel; `fer-shell` |
