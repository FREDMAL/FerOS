[package]
name = "fer-kernel"
version.workspace = true
edition.workspace = true
license.workspace = true

[features]
default = ["host-demo"]
host-demo = ["dep:fer-root-manager", "dep:fer-disk-driver"]
baremetal = []

[dependencies]
fer-root-manager = { path = "../services/root_manager", optional = true }
fer-disk-driver = { path = "../drivers/disk_driver", optional = true }

[[bin]]
name = "fer-kernel"
path = "src/main.rs"
