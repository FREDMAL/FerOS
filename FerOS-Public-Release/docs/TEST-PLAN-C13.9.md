# Plano de teste — C13.9

No Fedora, dentro da pasta `FerOS-C5-Kernel-Heap-Virtual-Memory`:

```sh
./make-iso.sh
./make-run.sh
```

Com QEMU x86_64 usando xAPIC em `0xFEE00000` e `Max LVT=5`, procurar:

```text
[OK] Local APIC MMIO registers readable
[OK] Local APIC software delivery disabled (quiescent mode)
[OK] Local APIC TPR: 0x00000000000000FF (all maskable priorities blocked)
[OK] Local APIC LVT entries masked: 6
[OK] Local APIC SVR vector: 0x00000000000000FF; software-enable=0
[OK] Local APIC quiescent initialization readback
FerOS C13.9 inicializado. Kernel em halt seguro.
```

Também devem continuar aparecendo as confirmações de ACPI/MADT, PMM, Buddy e IRQ-safe lock.

Se x2APIC estiver ativo, o APIC estiver desabilitado, a base divergir ou `Max LVT` exceder o layout conhecido, a inicialização deve ser recusada sem tentativa de acesso/escrita não suportada.

Não deve aparecer habilitação de interrupções, timer, EOI, IPI, INIT/SIPI ou CPUs AP online. A rotina também deve recusar a configuração se não estiver no BSP ou se `RFLAGS.IF=1`.
