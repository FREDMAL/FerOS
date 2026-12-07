# Teste C13.6

No Fedora, no diretório do projeto:

```sh
./make-iso.sh
./make-run.sh
```

Resultados esperados dependem do firmware/bootloader:
- Com ACPI exposto pelo Multiboot2: `[OK] ACPI RSDP validada`, raiz RSDT/XSDT e MADT; lista de APIC IDs.
- Sem tags ACPI: `ACPI: RSDP nao fornecido pelo bootloader`; kernel continua normalmente.
- Em ambos os casos, `CPUs online: 1 / 64` permanece correto. CPUs listadas na MADT ainda não foram iniciadas.

Enviar o log serial completo. A compilação e execução devem ser confirmadas no Fedora/QEMU do usuário.
