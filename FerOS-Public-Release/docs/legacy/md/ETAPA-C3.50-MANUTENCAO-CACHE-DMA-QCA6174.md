# C3.50 — Manutenção de cache para DMA QCA6174

## Objetivo
Validar a disponibilidade de CLFLUSH no processador e exercitar flush/invalidate das linhas de cache dos buffers de teste na arena DMA, sem interagir com o rádio.

## Implementação
- Consulta CPUID.01H:EDX[19] (CLFSH) e EBX[15:8] (tamanho da linha em unidades de 8 bytes).
- Alinha o intervalo ao tamanho da linha, com verificações de overflow e ponteiro nulo.
- Executa CLFLUSH em cada linha e MFENCE após a faixa.
- Executa o teste em buffers TX/RX da arena física contígua já alocada.
- Registra readback CPU e preserva PCI command.
- Novo cartão em Configurações → Rede: “Wi-Fi · testar coerência de cache DMA (C3.50)”.

## Limites de segurança
Não habilita bus-master, não escreve BAR/MMIO, não publica filas CE e não inicia DMA no QCA6174. CLFLUSH testa manutenção das linhas pela CPU, mas NÃO prova por si só snooping/coerência do root-complex PCIe. O teste no Surface Go continua necessário.

## Arquivo de diagnóstico
`/downloads/wifi-qca6174-cache-c350.txt`

## Validação neste ambiente
- Testes estáticos de contratos: 58/58.
- `make -n c3-build`: verificação de plano de build, não compilação.
- Cargo/rustc não estão instalados; compilação Rust, ISO e QEMU não foram executados.
