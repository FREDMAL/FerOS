# C3.66 — correção da interpretação de LIMIT inclusivo em RMRR

## Achado da C3.65
O relatório físico mostrou duas regiões RMRR com BASE alinhada em 4 KiB e LIMIT terminando em `0xfff`. O parser anterior exigia `LIMIT & 0xfff == 0`, rejeitando incorretamente intervalos cujo limite é inclusivo.

## Correção
- Interpretar LIMIT como último byte incluído.
- Validar início alinhado: `BASE & 0xfff == 0`.
- Validar fim inclusivo de página: `LIMIT & 0xfff == 0xfff`.
- Validar tamanho não nulo e múltiplo de 4 KiB.
- Manter validação `BASE <= LIMIT` e HOST_ADDRESS_WIDTH.
- Exibir separadamente início, fim inclusivo e tamanho alinhado.

## Segurança
Somente leitura ACPI. Não publica Root Table, não escreve RTADDR/GCMD, não ativa IOMMU, bus-master, CE, firmware ou DMA. A aprovação da faixa RMRR não substitui a correlação dos device-scopes com a topologia PCI nem a política de memória reservada.

## Teste no Surface Go
Executar C3.66 e enviar `wifi-qca6174-iommu-rmrr-detail-c366.txt`. Esperado para as duas regiões observadas: `base_4K_inicio=true`, `limit_4K_fim_inclusivo=true`, `span_4K=true`, `dentro_HAW=true`.
