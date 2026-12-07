# Test plan — C13.4

1. Build the release x86_64 target and ISO on Fedora.
2. Boot in QEMU and verify corrected imports and C13.4 banner.
3. Verify PMM/Buddy ownership tests and invariant validation under IrqSpinLock.
4. Test IF restoration with an explicit ring-0 test after a controlled interrupt
   source is configured; the current early boot starts with IF disabled.
5. Keep external interrupts and APIC disabled in this stage.
