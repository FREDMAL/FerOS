//! Plataforma PC: console serial, PCI, ACPI (tabelas e energia), RTC,
//! dispositivos legados (VGA texto, 8042), vídeo Intel e animação de boot.
//! (Legado: `HAL/`, `Ke/serial.rs`, `Ke/rtc.rs`, `Io/devices.rs`.)

#[cfg(target_os = "none")]
#[macro_use]
pub mod serial;

pub mod acpi;
/// C22: mapa do IOMMU (VT-d) lido da DMAR (unidades, dispositivos, regiões RMRR). Só leitura.
pub mod dmar;
#[cfg(any(target_os = "none", test))]
pub mod bootfx;
#[cfg(target_os = "none")]
pub mod devices;
#[cfg(any(target_os = "none", test))]
pub mod intel_display;
#[cfg(any(target_os = "none", test))]
pub mod pci;
pub mod power;
pub mod rtc;
