# C3.52 — Preflight da primeira transação BMI QCA6174

## Objetivo
Preparar a primeira transação BMI_GET_TARGET_INFO sem transmitir ao rádio enquanto ROM, CE0/CE1 e segurança DMA não estiverem comprovados.

## Implementação
- Novo módulo `userland/athcore/src/bmi_transport.rs` com codificação da primeira requisição (opcode 8), contrato de pré-condições e orçamento de polling limitado a 250 ms.
- Gate verifica ROM inicializada, CE0 TX, CE1 RX, isolamento do espaço DMA e coerência DMA comprovada. O bus-master permanece desligado nesta etapa.
- Novo cartão em Configurações → Rede executa a auditoria CPU-only e grava `/downloads/wifi-qca6174-bmi-preflight-c352.txt`.
- O diagnóstico registra os 4 bytes `08 00 00 00`, formato esperado da resposta (12 bytes LE) e os bloqueadores atuais.

## Segurança
- Não mapeia BAR, não escreve PCI/MMIO, não executa reset, não publica descritores, não liga bus-master e não envia BMI.
- O kernel atual não demonstra IOMMU/DMA firewall para o QCA6174; sem isolamento, o dispositivo poderia acessar RAM fora da arena.
- `FW_INDICATOR=0` nas últimas medições do Surface Go não permite afirmar que a ROM está pronta. O resultado correto do gate é BLOQUEADO.

## Validação
- `python3 scripts/test-c3-contracts.py` cobre o gate e a integração do cartão.
- `make -n c3-build` é apenas dry-run e não substitui compilação.
- Compilação Rust, ISO, QEMU e execução no Surface Go não são declaradas nesta sessão quando as ferramentas não estão disponíveis.

## Próxima etapa
Resolver a inicialização da ROM e implementar isolamento DMA (IOMMU ou mecanismo de firewall/limite de DMA comprovado para a plataforma). Só então configurar CE0/CE1, habilitar bus-master como último passo e enviar GET_TARGET_INFO com timeout e recuperação.
