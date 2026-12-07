# Plano de teste — C13.11

No Fedora, na pasta `FerOS-C5-Kernel-Heap-Virtual-Memory`:

```sh
./make-iso.sh
./make-run.sh
```

Esperado para o QEMU que já apresentou xAPIC em `0xFEE00000` e versão com Max LVT=5:

```text
FerOS C13.11 - x86_64 kernel entry
[OK] Local APIC quiescent initialization readback
[OK] Local APIC software-enable bit set on BSP
[OK] SVR spurious vector remains: 0x00000000000000FF
[OK] TPR remains: 0x00000000000000FF (all maskable priorities blocked)
[OK] All implemented LVT entries remain masked: 6
[OK] Local APIC software-enable readback; CPU IF remains disabled
FerOS C13.11 inicializado. Kernel em halt seguro.
```

Também devem continuar aparecendo ACPI/MADT válidas, APIC ID 0, leitura MMIO, PMM/Buddy e IRQ-safe lock aprovados.

## Segurança / limites

- IF precisa permanecer 0 durante a função e no halt final.
- SVR software-enable passa a 1 apenas no BSP.
- TPR permanece 0xFF e as seis entradas LVT permanecem mascaradas.
- Não deve existir `sti`, EOI, timer, IPI, INIT/SIPI ou AP online.
- Se a leitura de retorno falhar, a rotina tenta limpar o bit SVR, restaurar TPR=0xFF e mascarar as LVTs; verificar o log e não avançar se houver aviso.


## Correção C13.11.1

A expressão de leitura das flags LVT foi parentizada explicitamente para que o Rust aplique a operação bitwise antes da comparação. Esta correção não altera o comportamento pretendido do APIC.
