//! Adaptador Ring 0 para o nucleo de armazenamento existente.
//! O driver ATA de producao continua isolado no servico `system/drivers/storage/disk-model`
//! (Ring 3); o kernel conserva cache, VFS/NextFS e protocolo de bloco.

#[cfg(target_os = "none")]
pub fn init() {
    let s = crate::runtime::disk_stats();
    kprintln!("[ring0/storage] ponte de bloco ativa; driver Ring 3 alive={}", s.alive);
}

#[cfg(not(target_os = "none"))]
pub fn init() {}
