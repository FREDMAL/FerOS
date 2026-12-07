/* FerOS x86_64 — layout da imagem do kernel.
 * Cada grupo de permissao comeca em pagina de 4 KiB para que o kernel aplique
 * W^X por pagina em tempo de execucao (mem::kernel_space). */
ENTRY(_start)

SECTIONS
{
    . = 1M;
    __kernel_start = .;
    .multiboot ALIGN(8) : { KEEP(*(.multiboot)) }

    . = ALIGN(4K);
    __text_start = .;
    .text :
    {
        *(.text.boot)
        *(.text .text.*)
    }
    . = ALIGN(4K);
    __text_end = .;

    /* Programas de usuario embutidos (PIC, syscall/user.S): copiados para
       paginas de usuario ao criar processos. */
    __user_start = .;
    .usertext : { KEEP(*(.usertext)) }
    . = ALIGN(4K);
    __user_end = .;
    ASSERT(__user_end - __user_start <= 0x8000, "blob de usuario excede 32 KiB")

    __rodata_start = .;
    .rodata : { *(.rodata .rodata.*) }
    . = ALIGN(4K);
    __rodata_end = .;

    __data_start = .;
    .data : { *(.data .data.*) }
    . = ALIGN(4K);
    .bss : { *(COMMON) *(.bss .bss.*) }
    . = ALIGN(4K);
    __kernel_end = .;

    /DISCARD/ : { *(.eh_frame*) *(.comment) *(.note .note.*) }
}
