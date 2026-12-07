# Test plan — C13.2

1. Compile the workspace and x86_64 boot target in the project's pinned Rust toolchain.
2. Run PMM unit tests, including:
   - ordinary allocation/free and double-free rejection;
   - PMM/Buddy ownership separation;
   - reservation rejection for live PMM frames;
   - reservation rejection for Buddy-owned blocks;
   - invariant validation before and after ownership transitions.
3. Build the boot ISO and run QEMU.
4. Confirm that the invariant checks pass both immediately after PMM initialization
   and after the PMM/Buddy integration smoke test.
5. Do not enable external interrupts as part of this stage.
