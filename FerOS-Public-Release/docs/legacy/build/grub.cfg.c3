set timeout=1
set default=0

# C3.170: restaurar a selecao explicita e conhecida do C3.168.
# O modo "auto" da C3.169 deixou o Surface sem framebuffer utilizavel em alguns boots.
# O EDID agora e lido em Ring 3 pelo driver Intel; a troca de modo fica desativada
# ate haver um caminho completo de modeset com rollback validado.
insmod all_video
set gfxmode=1800x1200x32,1920x1280x32,1024x768x32
set gfxpayload=keep

menuentry "Fer v0.24.0 (x86_64) - autotestes + interface grafica" {
    multiboot2 /boot/fer.elf
    module2 /boot/disk.nximg disk
    module2 /boot/gui.nximg gui

    module2 /boot/net.nximg net
    module2 /boot/media.nximg media
    module2 /boot/web.nximg web
    module2 /boot/files.nximg files
    module2 /boot/wifidiag.nximg wifidiag
    module2 /boot/photos.nximg photos
    module2 /boot/vids.nximg vids
    boot
}

menuentry "Fer v0.24.0 - interface grafica (boot rapido, sem autotestes)" {
    multiboot2 /boot/fer.elf fer.selftest=0
    module2 /boot/disk.nximg disk
    module2 /boot/gui.nximg gui

    module2 /boot/net.nximg net
    module2 /boot/media.nximg media
    module2 /boot/web.nximg web
    module2 /boot/files.nximg files
    module2 /boot/wifidiag.nximg wifidiag
    module2 /boot/photos.nximg photos
    module2 /boot/vids.nximg vids
    boot
}

# Diagnostico C3.165.3: executa os autotestes, registra as falhas e abre a GUI mesmo assim.
# Use somente para diagnostico; falhas de memoria/protecao ainda precisam ser investigadas.
menuentry "Fer v0.24.0 - diagnostico + interface grafica mesmo com falhas" {
    multiboot2 /boot/fer.elf fer.gui.force=1
    module2 /boot/disk.nximg disk
    module2 /boot/gui.nximg gui

    module2 /boot/net.nximg net
    module2 /boot/media.nximg media
    module2 /boot/web.nximg web
    module2 /boot/files.nximg files
    module2 /boot/wifidiag.nximg wifidiag
    module2 /boot/photos.nximg photos
    module2 /boot/vids.nximg vids
    boot
}

menuentry "Fer v0.24.0 - somente autotestes (sem interface grafica)" {
    multiboot2 /boot/fer.elf
    module2 /boot/disk.nximg disk
    boot
}

menuentry "Fer v0.24.0 - interface grafica sem preempcao (diagnostico, kernel so cooperativo)" {
    multiboot2 /boot/fer.elf fer.selftest=0 fer.preempt=0
    module2 /boot/disk.nximg disk
    module2 /boot/gui.nximg gui

    module2 /boot/net.nximg net
    module2 /boot/media.nximg media
    module2 /boot/web.nximg web
    module2 /boot/files.nximg files
    module2 /boot/wifidiag.nximg wifidiag
    module2 /boot/photos.nximg photos
    module2 /boot/vids.nximg vids
    boot
}

# C3.129: o kernel usa todos os processadores (4 threads no Surface Go). Se algo travar so com SMP, esta entrada volta ao
# processador de boot sozinho, como ate a C3.128.
menuentry "Fer v0.24.0 - interface grafica com 1 processador (diagnostico, fer.smp=0)" {
    multiboot2 /boot/fer.elf fer.selftest=0 fer.smp=0
    module2 /boot/disk.nximg disk
    module2 /boot/gui.nximg gui

    module2 /boot/net.nximg net
    module2 /boot/media.nximg media
    module2 /boot/web.nximg web
    module2 /boot/files.nximg files
    module2 /boot/wifidiag.nximg wifidiag
    module2 /boot/photos.nximg photos
    module2 /boot/vids.nximg vids
    boot
}

# C3.133: o relogio sob demanda (TSC-deadline) liga sozinho no Surface. Se o tempo ou a preempcao ficarem estranhos,
# esta entrada volta ao PIT de 1000 Hz (como na C3.130).
menuentry "Fer v0.24.0 - interface grafica com relogio de tique fixo (diagnostico, fer.tickless=0)" {
    multiboot2 /boot/fer.elf fer.selftest=0 fer.tickless=0
    module2 /boot/disk.nximg disk
    module2 /boot/gui.nximg gui

    module2 /boot/net.nximg net
    module2 /boot/media.nximg media
    module2 /boot/web.nximg web
    module2 /boot/files.nximg files
    module2 /boot/wifidiag.nximg wifidiag
    module2 /boot/photos.nximg photos
    module2 /boot/vids.nximg vids
    boot
}
