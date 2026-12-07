# Test plan — C13.3

1. Compile the release x86_64 target and create the ISO.
2. Run the QEMU boot smoke test.
3. Confirm the SpinLock diagnostic appears before the PMM diagnostics.
4. Run kernel unit tests in a host-compatible test configuration if the workspace
   supports it; otherwise add a dedicated test target before claiming test coverage.
5. Confirm PMM/Buddy invariant diagnostics still pass.
6. Keep all hardware interrupts disabled. IRQ-save locking and allocator integration
   are subsequent work, not part of this stage.
