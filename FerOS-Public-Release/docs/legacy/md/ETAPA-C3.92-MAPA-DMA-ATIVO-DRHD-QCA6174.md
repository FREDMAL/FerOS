# Fer — Etapa C3.92: mapa de DMA ativo e associação DRHD

## Objetivo

Usar a leitura completa de `COMMAND` confirmada pela C3.91 para correlacionar os endpoints PCI que já têm Bus Master ativo com a topologia de pontes e as unidades DRHD/RMRR declaradas na ACPI DMAR. A QCA6174 é incluída no mapa mesmo com Bus Master desligado, para identificar sua cobertura declarativa antes de qualquer ativação futura.

## O que a etapa faz

- Enumera funções PCI e lê `COMMAND` pela syscall fixa somente-leitura da C3.91.
- Separa pontes com Bus Master ativo (encaminhamento) de endpoints ativos que podem iniciar DMA.
- Lê `Primary/Secondary/Subordinate Bus` somente nas pontes PCI enumeradas e permitidas, reconstruindo a cadeia até cada endpoint.
- Lê tabelas ACPI DMAR com verificação de tamanho, checksum e limites.
- Resolve scopes PCI endpoint/bridge de DRHD e RMRR contra a configuração PCI disponível.
- Classifica correspondência DRHD explícita, candidato `include_all`, ambiguidade ou ausência de seleção.
- Inclui a QCA6174 `0000:01:00.0` no mapa mesmo com `COMMAND=0x0002`.

## Limites de segurança

- Somente leitura: sem escrita PCI, BAR/MMIO, escrita de registradores VT-d ou alteração de COMMAND.
- Não aloca nem publica Root/Context Tables e não ativa `GCMD.TE`.
- Não desliga nem reconfigura os 16 dispositivos que apareceram com Bus Master ativo no relatório C3.91.
- Pontes com Bus Master ativo são classificadas como encaminhamento, não como endpoints geradores de DMA.
- `include_all` é tratado apenas como candidato declarativo; não prova unidade operacional, Context Entries, tabelas second-level, fault handling ou isolamento ativo.
- Correspondência de scope RMRR é apenas inventário; nenhuma região reservada é mapeada ou liberada.

## Saída no Surface Go

Settings → Network → **Wi-Fi · mapa de DMA ativo e DRHD (C3.92)**.

Relatório: `/downloads/wifi-qca6174-dma-active-drdh-map-c392.txt`.

## Critérios de aprovação

A auditoria pode declarar o mapa declarativo completo apenas se enumeração/COMMAND estiverem completos, houver ao menos uma DMAR válida, não houver estruturas malformadas e cada endpoint mapeado tiver uma seleção DRHD única (explícita ou candidato `include_all` único). Mesmo nesse caso, o gate afirma explicitamente que o isolamento ainda não foi comprovado.

## Verificação

`python scripts/test-c392-dma-active-drdh-map.py` verifica os contratos estáticos desta etapa. A compilação Rust/ISO e o teste físico no Surface Go precisam ser feitos no ambiente de build/hardware; não são declarados como concluídos aqui.
