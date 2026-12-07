# C3.89 — Planejamento global Root/Context VT-d (dry-run)

- Adiciona ação em Configurações > Rede para gerar plano global de capacidade.
- Lê os oito registradores VT-d pela syscall de leitura já existente.
- Revalida tradução desligada, RTADDR zero e suporte SAGAW de 48 bits.
- Enumera funções PCI, barramentos presentes e COMMAND permitido; separa bus-master ativo, desligado e desconhecido.
- Identifica a QCA6174 e exige bus-master desligado para manter o gate declarativo.
- Calcula somente o espaço mínimo teórico: uma Root Table e uma Context Table por barramento presente.
- Explicita que cada função precisa de Context Entry e second-level dedicado/revisado; não presume identity-map nem isolamento por entrada vazia.
- Preserva os endpoints que já possuem bus-master ativo.
- Não aloca páginas, não cria estruturas, não escreve PCI/MMIO/VT-d, não publica RTADDR, não ativa GCMD.TE, bus-master, CE, firmware ou DMA.

## Limite desta etapa

O plano de capacidade não prova isolamento. Ainda é necessário correlacionar todos os agentes PCI/ACPI e RMRR, construir mapeamentos second-level apropriados para cada agente, validar invalidação e fault handling e preservar os dispositivos ativos. A próxima decisão depende do relatório C3.89 no Surface Go.
