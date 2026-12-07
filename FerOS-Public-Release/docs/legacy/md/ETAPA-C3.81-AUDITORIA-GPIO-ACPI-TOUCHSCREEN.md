# Fer C3.81 — Auditoria GPIO/ACPI do touchscreen (Surface Go)

## Base
C3.80, já instalada e testada pelo usuário no Surface Go. Esta etapa não altera a cadência adaptativa, o driver I2C-HID, o escalonador nem os drivers funcionais.

## Objetivo
Produzir um inventário somente de leitura dos descritores GPIO encontrados em DSDT, SSDT e PSDT, distinguindo `GpioInt` de `GpioIo` e preservando o identificador da tabela, offset, dispositivo AML aproximado, pino(s), controlador, flags e pull reportados pelo decodificador existente.

## Artefato no Fer
`/downloads/acpi-gpio-c381.txt`

O relatório inclui o alvo conhecido (ELAN I2C-HID VID 04F3 PID 261A), quantidade de descritores e quantidade de candidatos `GpioInt`.

## Interpretação e limites
Um descritor `GpioInt` não prova, sozinho, que seja a linha de interrupção do ELAN. A associação exige confirmar o dispositivo AML proprietário, controlador GPIO, pino, polaridade, nível/borda, compartilhamento e roteamento SCI/GPE/IRQ. O inventário usa a heurística de proprietário mais próximo do decodificador `acpicore::gpio_list`; portanto, o proprietário é uma pista, não uma prova de namespace AML.

**Nenhuma interrupção é habilitada nesta etapa.** Não há escrita em registradores GPIO, GPE, SCI, APIC, PCI ou MMIO. O polling C3.80 permanece como caminho ativo e seguro.

## Critério para a próxima etapa
Somente considerar um protótipo de interrupção após haver evidência convergente do descritor `_CRS`, dispositivo AML, controlador e linha física. A ativação deverá ser isolada, reversível e possuir fallback automático para polling.

## Validação
- Verificar que a auditoria percorre DSDT/SSDT/PSDT.
- Verificar que classifica `GpioInt` sem tratá-lo como autorização para ativação.
- Verificar que a saída declara explicitamente modo somente leitura.
- Preservar o teste C3.80 de cadência adaptativa.
- Compilação Rust/ISO e teste físico continuam dependentes do ambiente de build e do Surface Go.
