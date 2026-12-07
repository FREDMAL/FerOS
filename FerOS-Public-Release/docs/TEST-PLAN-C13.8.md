# Plano de teste — C13.8

No Fedora, dentro de `FerOS-C5-Kernel-Heap-Virtual-Memory`:

```sh
./make-iso.sh
./make-run.sh
```

Resultado esperado no QEMU x86_64 com xAPIC habilitado e base `0xFEE00000`:

```text
[OK] Local APIC 4 KiB MMIO mapping installed (UC)
[OK] Local APIC MMIO registers readable
Local APIC ID register: ...
Local APIC ID: 0
Local APIC Version register: ...
```

Também devem continuar aparecendo as confirmações de ACPI/MADT, PMM, Buddy e IRQ-safe lock.

Se a base da MADT/MSR diferir de `0xFEE00000`, se APIC estiver desabilitado ou se x2APIC estiver ativo, o kernel deve recusar a desreferência MMIO e continuar sem acesso aos registradores.

A etapa não deve habilitar interrupções nem iniciar APs. O kernel termina em halt seguro.
