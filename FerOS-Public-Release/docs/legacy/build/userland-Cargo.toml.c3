# Workspace SEPARADO do kernel: o userland usa SSE e um alvo proprio (x86_64-fer-user.json).
[workspace]
resolver = "2"
members = ["corocore", "sensorcore", "drivercore", "jpegcore", "mp3core", "nxrt", "netcore", "fer-core", "fer-gui", "touchcore", "gpucore", "wificore", "hdacore", "xhcicore", "fatcore", "athcore", "acpicore", "amlcore", "disk-svc", "net-svc", "vendor/vp8-decoder", "vendor/rusty-vp9", "vendor/filmcraft-bitstream", "vendor/filmcraft-av1", "jscore", "fermedia", "media-svc", "fer-demo", "web-app", "files-app", "wifi-diag", "photos-app", "vids-app", "mediakit", "appserver", "app-server"]

[workspace.package]
version = "0.24.0"
edition = "2021"
license = "MIT"

[profile.release]
opt-level = 3
panic = "abort"
lto = true
codegen-units = 1
debug = false

[profile.dev]
panic = "abort"
