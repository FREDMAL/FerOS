# FerOS C13.7 — Local APIC Detection

## Implementado
- CPUID leaf 1: detecção das capacidades APIC e x2APIC.
- Leitura somente-leitura do MSR IA32_APIC_BASE (0x1B).
- Extração do endereço físico, APIC Global Enable, x2APIC Enable e BSP bit.
- Leitura do endereço Local APIC e flags fixas da MADT.
- Comparação do endereço do MSR com o endereço anunciado pela MADT.
- Nenhum MSR é escrito e nenhum registrador MMIO é acessado.

## Deliberadamente fora do escopo
- Habilitar/desabilitar APIC ou x2APIC.
- Mapear a janela MMIO do Local APIC.
- Configurar SVR/LVT/EOI/timer.
- Configurar IOAPIC, PIC masking, IRQs ou IPI.
- Enviar INIT/SIPI ou iniciar APs.

## Limitações
A leitura de IA32_APIC_BASE é executada em ring 0. A detecção não comprova que a janela MMIO esteja mapeada ou utilizável. O endereço MADT é de 32 bits no campo legado; override de endereço MADT (tipo 5) e tabelas x2APIC serão tratados em etapa própria.
