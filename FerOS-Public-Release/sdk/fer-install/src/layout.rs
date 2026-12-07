//! Como o disco fica depois de instalar.
//!
//! ```text
//!   LBA 0          MBR protetivo
//!   LBA 1..33      GPT primário (cabeçalho + 128 entradas)
//!   2048 ..        1. Inicialização (EFI), FAT32, 300 MiB: GRUB, /feros/A e /feros/B (kernel + módulos de cada versão)
//!   ..fim-34       2. FerOS (dados), NextFS v3, o RESTO do disco: a raiz "/" do sistema instalado (arquivos do usuário)
//!   fim-33..fim    GPT de reserva
//! ```
//! C20: até a C19 a partição de dados tinha 16 MiB (teto do NextFS v2) e o resto do disco ficava livre; o NextFS v3 vai
//! até 2 TiB. A EFI cabe duas versões completas do sistema (hoje ~55 MB cada) com folga.

pub const SECTOR: u64 = 512;
pub const ALIGN: u64 = 2048; // 1 MiB
pub const ESP_SECTORS: u64 = 300 * 2048;
/// Teto do NextFS v3 (endereço de setor de 32 bits do kernel), alinhado a 1 MiB.
pub const DATA_MAX_SECTORS: u64 = (u32::MAX as u64) / ALIGN * ALIGN;
/// "mínimo 1,0 GB" (base 10, como o tamanho que o fabricante escreve no disco).
pub const MIN_DISK_BYTES: u64 = 1_000_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part { pub start: u64, pub len: u64 }
impl Part { pub const fn end(&self) -> u64 { self.start + self.len } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub total: u64,
    pub esp: Part,
    pub data: Part,
    /// Último LBA utilizável (inclusive) do GPT.
    pub last_usable: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError { TooSmall { need_bytes: u64 } }

pub fn plan(total_sectors: u64) -> Result<Layout, PlanError> {
    if total_sectors * SECTOR < MIN_DISK_BYTES { return Err(PlanError::TooSmall { need_bytes: MIN_DISK_BYTES }); }
    let last_usable = total_sectors - 34;
    let esp = Part { start: ALIGN, len: ESP_SECTORS };
    let data_start = esp.end().div_ceil(ALIGN) * ALIGN;
    // C20: o resto do disco (alinhado a 1 MiB), até o teto do NextFS v3
    let len = ((last_usable + 1).saturating_sub(data_start) / ALIGN * ALIGN).min(DATA_MAX_SECTORS);
    if len < 32768 { return Err(PlanError::TooSmall { need_bytes: MIN_DISK_BYTES }); }
    let data = Part { start: data_start, len };
    Ok(Layout { total: total_sectors, esp, data, last_usable })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plan_fits_and_rejects_small_disks() {
        let l = plan(2 * 1024 * 1024 * 2).unwrap(); // 2 GiB
        assert_eq!(l.esp, Part { start: 2048, len: 614_400 });
        assert_eq!(l.data.start % ALIGN, 0);
        assert!(l.data.start >= l.esp.end());
        assert!(l.data.end() <= l.last_usable + 1);
        assert!(l.data.len > 3_000_000, "C20: os dados ficam com o resto do disco ({} setores)", l.data.len);
        assert!(l.last_usable + 1 - l.data.end() < ALIGN);
        // um SSD de 4 TB: até o teto de 2 TiB
        assert_eq!(plan(4_000_000_000_000 / 512).unwrap().data.len, DATA_MAX_SECTORS);
        assert_eq!(plan(800_000_000 / 512), Err(PlanError::TooSmall { need_bytes: MIN_DISK_BYTES }));
        assert!(plan(MIN_DISK_BYTES / 512 + 1).is_ok());
    }
}
