# C13.6 — ACPI/MADT discovery

## Objetivo
Descobrir a topologia de CPUs sem iniciar APs.

## Implementado
- Leitura dos tags Multiboot2 ACPI old (14) e new (15).
- Validação de assinatura e checksums RSDP.
- Seleção de XSDT (ACPI 2+) ou RSDT.
- Validação da tabela raiz e busca de MADT (`APIC`).
- Parsing de Local APIC (MADT type 0) e x2APIC (type 9), filtrando CPUs habilitadas ou online-capable.
- Limites de tamanho e identidade física: somente tabelas inteiramente abaixo de 1 GiB são acessadas nesta etapa.

## Limites explícitos
- Não lê o APIC ID local do BSP via MMIO/MSR.
- Não altera o estado do registry para CPUs encontradas: descoberta não significa CPU online.
- Não inicializa APs, não envia INIT/SIPI/IPI e não ativa interrupções.
- Se o bootloader não fornecer RSDP ou a tabela estiver fora do identity map inicial, a etapa reporta a limitação e continua o boot.
