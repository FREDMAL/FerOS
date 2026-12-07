# Teste C13.7

1. Execute `./make-iso.sh` e confirme compilação e geração da ISO.
2. Execute `./make-run.sh`.
3. Confirme que ACPI RSDP/RSDT/MADT continuam validadas.
4. Confirme saída de CPUID APIC, IA32_APIC_BASE, endereço físico, estado Enable e BSP bit.
5. Confirme comparação entre o endereço do MSR e o endereço Local APIC da MADT.
6. Confirme que o kernel termina em halt seguro e que APs permanecem offline.

Não se espera inicialização de APs nem interrupções nesta etapa. A detecção é somente-leitura.
