# Plano de teste — C13.10

No Fedora, dentro da pasta `FerOS-C5-Kernel-Heap-Virtual-Memory`, execute:

```sh
./make-iso.sh
./make-run.sh
```

Esperado no log:

```text
FerOS C13.10 - x86_64 kernel entry
[OK] IDT carregada (256 gates; excecoes 0..31)
[OK] IDT vector 0xFF bound to dedicated spurious handler
[OK] Spurious handler returns without EOI; software APIC delivery remains disabled
[OK] Local APIC quiescent initialization readback
FerOS C13.10 inicializado. Kernel em halt seguro.
```

O vetor espúrio não será provocado artificialmente. Como o SVR continua com Software Enable = 0 e as interrupções permanecem desabilitadas, o teste valida instalação e compilação do caminho, não uma entrega real. O contador deve permanecer sem incremento neste boot normal.

Também devem continuar passando ACPI/MADT, leitura MMIO do APIC, PMM, Buddy e IRQ-safe lock. Não deve haver `STI`, EOI, timer, IPI, INIT/SIPI ou AP online.
