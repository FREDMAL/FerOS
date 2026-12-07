# FerOS C3.171

Base: C3.170.

Added a conservative Intel HD Graphics 615 PCI identification probe and a validated EDID base-block parser. The boot path reads PCI identity/class/COMMAND/BAR values only; it does not write PCI config, map the graphics aperture, touch display registers, or change the firmware-selected framebuffer mode.

This is the first safe driver foundation, not a complete Intel display driver. Physical AUX/eDP transactions and hardware EDID acquisition are still pending, as are link training and display modeset. The parser is ready for EDID bytes once transport exists.

Validation: `scripts/test-c3171-intel-display.py` 9/9. Rust build, ISO, QEMU and Surface hardware validation were not performed in the packaging environment.
