[workspace]
resolver = "2"
members = ["kernel", "services/root_manager", "drivers/disk_driver", "drivers/video_driver", "drivers/keyboard_driver", "drivers/wifi_driver", "apps/shell"]
default-members = ["kernel"]

[workspace.package]
version = "0.24.0"
edition = "2021"
license = "MIT"
