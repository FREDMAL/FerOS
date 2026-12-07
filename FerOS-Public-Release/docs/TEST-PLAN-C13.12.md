# Teste C13.12

No Fedora, na raiz do projeto:

```bash
./make-iso.sh
./make-run.sh
```

Resultados esperados:
- `FerOS C13.12 - x86_64 kernel entry`
- `[OK] IDT vector 0x40 bound to controlled software-interrupt handler`
- `[OK] INT 0x40 dispatched through dedicated IDT stub`
- `[OK] Software interrupt returned with IRETQ; CPU IF remained disabled`
- `[OK] No APIC EOI required for software INT test`
- Kernel continua no halt seguro, com IF=0.

Este teste usa INT de software. Não interprete a aprovação como teste de IPI,
Local APIC delivery, timer ou interrupção externa.
