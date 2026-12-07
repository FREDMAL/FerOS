# Teste — C13.13.2 QEMU GUI

1. Execute `./make-iso.sh`.
2. Execute `./make-run.sh`.
3. Confirme que uma janela GTK do QEMU abre.
4. O log serial deve continuar aparecendo no terminal.
5. Se a janela abrir e ficar preta após a passagem do GRUB, isso é esperado: o kernel
   ainda não implementa desenho no framebuffer.

Se o QEMU informar que o backend GTK não está disponível, instale o pacote de GUI
do QEMU no Fedora ou substitua `-display gtk` por `-display sdl` se o backend SDL
estiver instalado.
