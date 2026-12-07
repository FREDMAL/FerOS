# C3.47 — Planejamento completo da arena DMA QCA6174

## Objetivo
Dimensionar e particionar em offsets uma arena que comporte o perfil host CE da C3.46, sem alocar memória física nem ativar o dispositivo.

## Implementação
- Calcula regiões separadas para descritores SRC/DST e buffers TX/RX de cada CE.
- Usa descritores `ce_desc` de 8 bytes (addr u32, nbytes u16, flags u16).
- Alinha o início de cada região em 4 KiB e detecta overflow em todas as operações de tamanho/offset.
- Calcula o tamanho efetivamente ocupado e recomenda margem adicional de 25% para estruturas auxiliares/alinhamento futuro.
- Exibe cada região, CE, offset, tamanho e endereço final relativo.
- Novo cartão Configurações → Rede: `Wi-Fi · planejamento da arena DMA (C3.47)`.
- Salva `/downloads/wifi-qca6174-dma-plan-c347.txt`.

## Segurança
CPU-only. Não aloca páginas físicas, não escolhe endereço DMA, não mapeia BAR, não acessa PCI, não escreve MMIO, não executa reset, não habilita bus-master, não publica descritores e não envia BMI/firmware. O relatório contém offsets relativos, não endereços físicos utilizáveis pelo hardware.

## Validação
- `python3 scripts/test-c3-contracts.py`: 54/54 aprovados.
- `make -n c3-build`: dry-run aprovado.
- ZIP: integridade verificada; sem `.git`.
- Compilação Rust/ISO e execução no Surface Go não realizadas neste ambiente (Cargo/Rust indisponíveis).

## Próxima etapa
Após revisar o relatório no Surface Go, implementar um alocador de páginas DMA reais com pinning/contiguidade, endereço físico abaixo de 4 GiB, coerência de cache e barreiras de publicação. Só depois disso considerar programação de CE7 para BMI, com reset e estados do alvo devidamente validados.
