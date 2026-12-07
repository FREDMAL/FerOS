//! Os discos que a tela "Instalar o FerOS" mostra, e o veredito de cada um.
use crate::layout::MIN_DISK_BYTES;
use crate::Block;
use alloc::{format, string::String, vec::Vec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskKind { Ata, Usb, Nvme, Test, /** C19: eMMC (o disco do Surface Go de 64 GB) */ Emmc, /** C19: cartão SD no leitor SDHCI */ Sd }

/// O que o sistema sabe de um disco antes de olhar dentro dele.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    pub id: u32,
    /// "sda", "usb1", "nvme0n1"...
    pub name: String,
    pub model: String,
    pub sectors: u64,
    pub kind: DiskKind,
    pub removable: bool,
    /// A raiz do sistema que está rodando mora aqui.
    pub in_use: bool,
    /// O sistema foi iniciado deste disco (a mídia de instalação).
    pub install_media: bool,
    /// Visto (no PCI), mas o Fer ainda não tem driver: só a instalação de teste.
    pub no_driver: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict { Ok, TestOnly, TooSmall, InstallMedia, InUse }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskView {
    pub probe: Probe,
    /// "2 partições: vfat, ntfs" ou "vazio".
    pub parts: String,
    /// Build do FerOS já instalado neste disco, se houver.
    pub feros_build: Option<String>,
    pub verdict: Verdict,
}

impl DiskView {
    pub fn selectable(&self) -> bool { matches!(self.verdict, Verdict::Ok | Verdict::TestOnly) }
    pub fn bytes(&self) -> u64 { self.probe.sectors * 512 }
    pub fn kind_label(&self) -> &'static str {
        match self.probe.kind {
            DiskKind::Nvme => "NVMe", DiskKind::Emmc => "eMMC", DiskKind::Sd => "Cartão SD", DiskKind::Usb => "Removível",
            DiskKind::Ata => if self.probe.removable { "Removível" } else { "ATA" }, DiskKind::Test => "Na memória",
        }
    }
    /// Aviso em laranja da tela (vazio quando o disco pode ser escolhido sem ressalva).
    pub fn warning(&self) -> String {
        match self.verdict {
            Verdict::Ok => String::new(),
            Verdict::TestOnly => "Sem driver do Fer ainda: instalação de teste (nada é gravado)".into(),
            Verdict::TooSmall => format!("Pequeno demais (mínimo {})", crate::human_size(MIN_DISK_BYTES)),
            Verdict::InstallMedia => "Mídia de instalação (de onde o sistema foi iniciado)".into(),
            Verdict::InUse => "Em uso pelo sistema que está rodando".into(),
        }
    }
}

fn fs_label(kind: &str) -> String {
    match kind { "FAT32" | "FAT16" | "FAT12" => "vfat".into(), "NTFS" => "ntfs".into(), "exFAT" => "exfat".into(), "ISO9660" => "iso9660".into(), other => other.to_ascii_lowercase() }
}

/// Olha dentro do disco (tabela de partições, sistemas de arquivos, FerOS instalado) e decide.
pub fn describe(probe: Probe, disk: Option<&mut dyn Block>) -> DiskView {
    let mut parts = String::from("vazio");
    let mut feros_build = None;
    if let Some(d) = disk {
        let found = fatcore::part::partitions(d);
        if !found.is_empty() {
            let mut kinds: Vec<String> = Vec::new();
            for p in &found {
                let k = if p.gpt_type == Some(crate::gpt::FEROS_DATA_TYPE.0) && crate::nextfs::looks_like_nextfs(d, p.start) { "nextfs".into() }
                    else { match fatcore::part::probe(d, p.start, p.len) { Some(fs) => fs_label(fs.kind()), None => "?".into() } };
                kinds.push(k);
            }
            parts = format!("{} partiç{}: {}", found.len(), if found.len() == 1 { "ão" } else { "ões" }, kinds.join(", "));
        } else if crate::nextfs::looks_like_nextfs(d, 0) {
            parts = "NextFS (disco de dados do QEMU)".into();
        } else if fatcore::iso::looks_like_iso(d, 0) {
            parts = "ISO 9660".into();
        }
        if let Ok(inst) = crate::update::read_installed(d) { feros_build = inst.manifest.map(|m| m.build); }
    }
    let verdict = if probe.in_use { Verdict::InUse }
        else if probe.install_media { Verdict::InstallMedia }
        else if probe.no_driver { Verdict::TestOnly }
        else if probe.sectors * 512 < MIN_DISK_BYTES { Verdict::TooSmall }
        else { Verdict::Ok };
    DiskView { probe, parts, feros_build, verdict }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::SparseDisk;

    fn probe(sectors: u64) -> Probe {
        Probe { id: 1, name: "sdb".into(), model: "QEMU HARDDISK".into(), sectors, kind: DiskKind::Ata, removable: false, in_use: false, install_media: false, no_driver: false }
    }

    #[test]
    fn verdicts_and_partition_summary() {
        let mut blank = SparseDisk::new(4 << 20);
        let v = describe(probe(4 << 20), Some(&mut blank));
        assert_eq!((v.verdict, v.parts.as_str(), v.feros_build.clone()), (Verdict::Ok, "vazio", None));
        assert!(v.selectable() && v.warning().is_empty());
        assert_eq!(describe(probe(1_000_000), None).verdict, Verdict::TooSmall);
        let mut media = probe(30_000_000); media.install_media = true;
        assert_eq!(describe(media, None).warning(), "Mídia de instalação (de onde o sistema foi iniciado)");
        let mut root = probe(32768); root.in_use = true;
        assert_eq!(describe(root, None).verdict, Verdict::InUse, "em uso ganha de pequeno");
        let mut nv = probe(0); nv.no_driver = true; nv.kind = DiskKind::Nvme;
        let v = describe(nv, None);
        assert!(v.selectable() && v.kind_label() == "NVMe");
        // C19: NVMe e eMMC com driver: instalacao de verdade (nao "de teste")
        let mut nv = probe(250_069_680); nv.kind = DiskKind::Nvme; nv.name = "nvme0n1".into();
        let mut blank = SparseDisk::new(250_069_680);
        let v = describe(nv, Some(&mut blank));
        assert_eq!((v.verdict, v.kind_label()), (Verdict::Ok, "NVMe"));
        assert!(v.warning().is_empty());
        let mut mmc = probe(122_142_720); mmc.kind = DiskKind::Emmc; mmc.name = "mmcblk0".into();
        assert_eq!(describe(mmc, None).kind_label(), "eMMC");
        let (mut d, _) = crate::install::tests::installed_disk();
        let v = describe(probe(4 << 20), Some(&mut d));
        assert_eq!(v.parts, "2 partições: vfat, nextfs");
        assert_eq!(v.feros_build.as_deref(), Some("20261128.2000"));
    }
}
