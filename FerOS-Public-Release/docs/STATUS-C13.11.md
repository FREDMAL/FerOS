# FerOS C13.11 — Controlled BSP Local APIC Software Enable

## Escopo

- Reusa a descoberta CPUID/MSR, MADT e o mapeamento xAPIC MMIO UC validado em C13.7–C13.8.
- Exige o estado quiescente estabelecido em C13.9: SVR vector 0xFF com software-enable=0, TPR=0xFF e todas as entradas LVT implementadas mascaradas.
- Habilita somente o bit Software Enable do SVR no BSP.
- Confere por leitura de retorno o SVR, TPR e todas as entradas LVT.
- Em divergência, tenta rollback: limpa Software Enable, restaura TPR=0xFF e mascara novamente as entradas LVT.
- Corrige os banners e mensagens de build para C13.11.

## Limites intencionais

- Não executa STI; RFLAGS.IF deve permanecer 0.
- Não desmascara LVT, não configura timer, não envia EOI, IPI, INIT ou SIPI.
- Não inicia APs e não habilita o IOAPIC.
- O teste confirma habilitação por software do APIC local em estado bloqueado, não entrega real de interrupção.

## Próximo passo

Somente depois do teste C13.11 considerar preparar fonte controlada de interrupção e despacho/EOI, ainda sem timer ou SMP.


## Correção de compilação C13.11.1

- Parentização explícita das expressões `mmio_read(...) & APIC_LVT_MASKED` nas verificações de readback.
- Nenhuma alteração na política de habilitação, no estado quiescente ou nos registradores configurados.
