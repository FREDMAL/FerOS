# Fer — Etapa C3.91: auditoria COMMAND PCI global (QCA6174)

## Objetivo

A C3.90 identificou 13 leituras de `COMMAND` recusadas pela política genérica de `pci_cfg`. Essas recusas são intencionais e não devem ser resolvidas ampliando a whitelist genérica. Porém, sem conhecer o bit Bus Master dessas funções, o inventário de DMA fica incompleto.

A C3.91 adiciona uma syscall de diagnóstico estritamente limitada: `SYS_PCI_COMMAND_AUDIT` (49). Ela confirma que o BDF está presente e lê apenas os 16 bits do registrador PCI `COMMAND`, no offset fixo `0x04`.

## Limites de segurança

- Exige `CAP_PCI`.
- Aceita somente BDF de 16 bits e função PCI presente.
- Não recebe offset fornecido pelo chamador.
- Não expõe BAR, capabilities, configuração PCI genérica ou MMIO.
- Não escreve PCI, não liga/desliga Bus Master e não altera a whitelist de `pci_cfg`.
- Não aloca memória, não publica Root/Context, não escreve VT-d, não inicia CE, firmware ou DMA.
- Dispositivos que já aparecem com Bus Master ativo devem ser preservados.

## Saída no Surface Go

Settings → Network → **Wi-Fi · auditoria COMMAND PCI global (C3.91)**.

Relatório: `/downloads/wifi-qca6174-pci-command-audit-c391.txt`.

A saída registra cada função enumerada, o COMMAND lido, o estado Bus Master, falhas, totalizações e o estado do QCA6174. A conclusão `LEITURA_COMPLETA` significa apenas que o registrador foi lido em todas as funções; não prova isolamento DMA nem autoriza ativar VT-d.

## Testes

O teste estático C3.91 verifica a syscall de offset fixo, presença do BDF, CAP_PCI, ausência de escrita, integração GUI e preservação dos gates. Os testes de contrato anteriores também são executados.

A compilação Rust e o teste físico no Surface Go precisam ser executados no ambiente de build/hardware do projeto; não são declarados como concluídos nesta etapa.
