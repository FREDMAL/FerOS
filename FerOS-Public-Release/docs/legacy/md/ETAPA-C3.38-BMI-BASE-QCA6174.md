# C3.38 — Base do protocolo BMI do Qualcomm QCA6174

## Base e objetivo
Baseado no ZIP C3.36 enviado pelo usuário. Esta etapa prepara e testa a camada de codificação do Bootloader Messaging Interface (BMI) do QCA6174 hw3.2 do Surface Go 1. Não altera IPC, Fer, navegador, display ou energia.

## Evidência do aparelho
Os registros enviados mostram que a BAR0 mapeia, `PCIE_SOC_WAKE` acorda o SoC e o chip ID é `0x00340aff` (revisão 10 / hw3.2). CE0..CE7 foram lidos com `CTRL1=0x80` e anéis ainda não configurados. `FW_INDICATOR` permaneceu `0` por 15 s (`TargetTimeout`). Isso não comprova que a ROM esteja pronta para receber BMI.

## Implementado
- `userland/athcore/src/bmi.rs`: IDs BMI oficiais e codificadores para GET_TARGET_INFO, READ_MEMORY, WRITE_MEMORY, EXECUTE, READ_SOC_REGISTER e WRITE_SOC_REGISTER.
- Parser da resposta GET_TARGET_INFO com validação de tamanho.
- Limite conservador de 256 bytes por payload `WRITE_MEMORY`.
- Testes unitários Rust para IDs, little-endian, limites e resposta truncada.
- Contrato estático C3.38 para garantir que a camada continua não ativada no hardware.

## Bloqueios e segurança
Esta etapa é deliberadamente só software puro: nenhum pacote é enviado ao chip. O BMI depende de ROM inicializada e transporte host-target válido. A C3.36 continua sendo a base validada no Surface Go. Não habilitar bus-master, não alocar anéis de DMA para o QCA6174 e não enviar firmware enquanto `FW_INDICATOR`/sequência de inicialização não for compreendida.

## Próxima sequência
1. Revisar o fluxo PCI/reset do ath10k QCA6174 hw3.2 contra o estado observado, inclusive diferença entre `FW_INDICATOR` e estado da ROM.
2. Implementar diagnóstico não destrutivo de registradores de boot/interrupt/mailbox que não exija DMA.
3. Só após um sinal de ROM válido, integrar CE0/CE1 com uma alocação mínima e validada de DMA abaixo de 4 GiB, com bus-master desligado por padrão e ativação opt-in.
4. GET_TARGET_INFO como primeira transação; não avançar para firmware até receber resposta coerente.

## Limitações de validação
O ambiente desta execução não tem `cargo`/`rustc`, portanto os testes unitários Rust não foram executados. Foram executados testes estáticos Python e validações de pacote/patch. Não foi gerada ISO nem testado no Surface Go.

## Auditoria preliminar das próximas áreas solicitadas
- Navegador: já existe no Fer; parser/renderização HTML/CSS e formulários GET estão implementados. POST e JavaScript continuam fora do escopo atual.
- Rotação: já existe rotação manual de interface em passos de 90 graus no shell; ainda não é um driver de sensor/orientação automática.
- Energia: os comandos chegam ao kernel, mas `arch::power_off()` documenta que ACPI real ainda não está implementado (as portas atuais cobrem emuladores); em hardware real a CPU apenas entra em halt. `reboot()` tenta o controlador 8042/triple fault e precisa validação no Surface Go.
- Essas áreas não foram alteradas nesta C3.38 para não misturar mudanças com a investigação do Wi-Fi.
