# C3.48 — Alocação e validação CPU da arena DMA QCA6174

## Objetivo
Transformar o layout planejado na C3.47 em uma reserva física contígua, mapeada no processo Fer, e testar acesso da CPU aos extremos da região.

## Implementação
- O limite por chamada de `dma_alloc` foi elevado de 256 para 2048 páginas; o teto cumulativo por processo continua 4096 páginas e a janela virtual permanece 16 MiB.
- O Fer calcula a quantidade de páginas a partir de `recommended_bytes` da C3.47 e solicita uma única região contígua.
- O teste verifica alinhamento de 4 KiB, overflow e término físico abaixo de 4 GiB.
- Escreve/lê um qword no primeiro e no último endereço da região mapeada por CPU.
- Resultado salvo em `/downloads/wifi-qca6174-dma-alloc-c348.txt`.

## Limites de segurança
Esta etapa NÃO mapeia BAR0, NÃO escreve MMIO, NÃO executa reset, NÃO habilita PCI bus-master, NÃO programa Copy Engines, NÃO publica descritores para o dispositivo e NÃO transfere DMA. A memória fica pertencendo ao processo e será liberada pelo ciclo de vida normal do espaço de endereçamento.

O alocador físico atual seleciona uma faixa contígua no pool de RAM do kernel, cujo planejamento de boot limita a faixa a endereços abaixo de 1 GiB. A checagem explícita de 4 GiB é mantida como defesa adicional no lado do driver.

## Validação local
- Teste estático C3: executar `python3 scripts/test-c3-contracts.py`.
- Dry-run de build: `make -n c3-build`.
- Compilação Rust/ISO e teste no Surface Go dependem do ambiente Fedora do usuário; não foram executados neste ambiente.

## Teste no Surface Go
Configurações → Rede → **Wi-Fi · alocar/testar arena DMA (C3.48)**. Enviar o arquivo `/downloads/wifi-qca6174-dma-alloc-c348.txt`.

A aprovação desta etapa comprova somente alocação contígua e acesso CPU. Não comprova coerência de cache para DMA nem comunicação BMI.
