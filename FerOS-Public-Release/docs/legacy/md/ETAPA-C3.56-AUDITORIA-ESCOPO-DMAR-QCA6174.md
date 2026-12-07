# C3.56 — Auditoria de escopos DMAR do QCA6174

## Objetivo
Interpretar os device-scopes das estruturas DRHD e RMRR encontradas na DMAR C3.53 e procurar o dispositivo conhecido como `0000:01:00.0` (segmento 0, bus 1, device 0, function 0).

## Como testar
1. Instale/extraia esta versão C3.56 e inicialize o Fer.
2. Abra **Configurações → Rede**.
3. Toque em **Wi-Fi · escopos DMAR do QCA6174 (C3.56)**.
4. Envie o arquivo `/downloads/wifi-qca6174-dmar-scopes-c356.txt`.

## Segurança e limites
- Somente leitura da tabela ACPI DMAR via serviços ACPI existentes.
- Não há escrita PCI/MMIO, reset, ativação VT-d/IOMMU, bus-master, publicação CE, DMA ou transmissão BMI.
- O parser só afirma correspondência direta quando o scope tem um único salto e coincide com segmento 0 / bus 1 / device 0 / function 0. Caminhos com pontes são registrados, mas não são inferidos sem topologia PCI completa.
- `include_all` é registrado na DRHD, mas não é tratado como prova de que o IOMMU esteja habilitado ou de que o hardware esteja traduzindo DMA.

## Resultado esperado
O relatório deve mostrar os scopes encontrados, qualquer correspondência direta do alvo e contagens de estruturas malformadas. Se não houver correspondência direta, isso não prova ausência de cobertura: o dispositivo pode estar atrás de uma ponte e exigir resolução da cadeia PCI. A etapa não habilita o rádio.

## Validação nesta sessão
Contratos estáticos, integridade do ZIP e aplicação limpa do patch serão verificados. A compilação Rust/ISO e o teste físico no Surface Go dependem do ambiente do usuário e não serão declarados como executados se as ferramentas não estiverem disponíveis.
