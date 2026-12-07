# C3.44 — Preflight ROM/Copy Engines do Qualcomm QCA6174

## Objetivo

Auditar os pré-requisitos de inicialização antes de implementar a sequência completa de warm reset do QCA6174. A referência `ath10k_pci_warm_reset()` executa etapas de reset e inicialização de pipes/Copy Engines; não é seguro reduzir isso a uma escrita isolada em CPU_WARM_RST.

## Implementação

- Atualiza o cartão Configurações → Rede para **Wi-Fi · auditoria ROM/CE (C3.44)**.
- Reaproveita a observação PCI/MMIO da C3.43.
- Lê CE0–CE7: SR_BA, SR_SIZE, DR_BA, DR_SIZE, CTRL1, HOST_IE, MISC_IE e índices de leitura/escrita.
- Registra a contagem de canais com registradores de fila/índice/IRQ não zerados.
- Mantém amostragem FW_INDICATOR/RTC_STATE.
- Salva em `/downloads/wifi-rom-preflight-c344.txt`.

## Segurança

Somente PCI config read e MMIO read, exceto PCIE_SOC_WAKE=1/0 para acordar/dormir o SoC. Não executa reset, não escreve em registradores CE, não habilita bus-master, não configura DMA e não carrega firmware.

Os descritores CPU-only da C3.41 são apenas buffers na RAM do host; não provam que os Copy Engines do dispositivo foram inicializados.

## Referência de implementação

O driver Linux `ath10k` para QCA6174 faz cold reset, espera o alvo e depois executa warm reset. O warm reset inclui sequências SI0/CPU, inicialização de pipes, limpeza do LF timer e reset dos CEs; o próprio código alerta que acessar CE durante reset pode travar o controlador PCIe. Esta C3.44 não tenta reproduzir essa sequência sem DMA funcional validado.

## Validação

- Contratos estáticos: executar `python3 scripts/test-c3-contracts.py`.
- Dry-run: `make -n c3-build`.
- ZIP: validar com `unzip -t`.
- Cargo/Rust e ISO dependem da toolchain externa; não declarar compilação se não executada.
