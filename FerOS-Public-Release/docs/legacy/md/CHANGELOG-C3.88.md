# C3.88 — Auditoria de elegibilidade declarativa para isolamento DMA

- Parte da C3.87, sem alterar a auditoria anterior.
- Exige associação ANDD única para cada agente ACPI namespace; detecta IDs ANDD duplicados e associações ambíguas.
- Valida ordenação e alinhamento de página das faixas RMRR (BASE alinhada a 4 KiB; LIMIT inclusivo terminando em 0xFFF).
- Reavalia se a QCA6174 é candidata ao DRHD include_all único e final, considerando a ponte upstream identificada.
- Expõe separadamente os endpoints PCI com bus-master já ativo; não os modifica.
- Produz um resultado de elegibilidade declarativa, nunca autorização para ativar DMA.
- Não escreve PCI/MMIO, não aloca memória, não publica Root/Context, não altera RTADDR/GCMD/CCMD, não inicia CE e não envia firmware.
- Relatório: `/downloads/wifi-qca6174-dma-isolation-eligibility-c388.txt`.

## Limite desta etapa
A aprovação declarativa não prova que contextos VT-d estejam publicados, invalidados e ativos. A próxima etapa depende da revisão do relatório C3.88 e de um plano de isolamento para todos os endpoints/agentes relevantes.
