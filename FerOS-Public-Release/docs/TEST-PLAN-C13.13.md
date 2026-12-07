# Teste — FerOS C13.13

No Fedora, execute `./make-iso.sh` e depois `./make-run.sh`.
No log serial, confira a versão C13.13, o bloco Framebuffer Detection e se a tag
foi encontrada, não fornecida ou rejeitada. Se válida, confira endereço físico,
resolução, pitch, bpp e tamanho. A etapa não deve escrever na memória gráfica.
Confirme também IDT/INT 0x40, ACPI/APIC e PMM/Buddy. Ainda não haverá imagem gráfica.
