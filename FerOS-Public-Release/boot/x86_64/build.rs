use std::env;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let linker_script = manifest.join("linker.ld");
    println!("cargo:rerun-if-changed={}", linker_script.display());
    println!("cargo:rerun-if-changed=src/boot.S");
    println!("cargo:rustc-link-arg=-T{}", linker_script.display());
    println!("cargo:rustc-link-arg=-nostdlib");
    println!("cargo:rustc-link-arg=-static");
    // Override the target driver default -pie: boot.S uses fixed-address
    // absolute relocations and the linker script places the kernel at 1 MiB.
    println!("cargo:rustc-link-arg=-no-pie");
    println!("cargo:rustc-link-arg=-zmax-page-size=0x1000");
}
