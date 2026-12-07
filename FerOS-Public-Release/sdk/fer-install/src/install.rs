//! A instalação, em passos curtos: cada `work` faz no máximo `budget` bytes de E/S e volta, para a interface
//! continuar desenhando a barra de progresso (o laço da GUI é um só).
use crate::gpt::{self, Guid};
use crate::layout::{self, Layout, PlanError};
use crate::manifest::{FileEntry, Manifest, ManifestError};
use crate::{grub, nextfs, Block};
use alloc::{boxed::Box, format, string::{String, ToString}, vec, vec::Vec};
use fatcore::{fat::Fat, Fs};
use sha2::{Digest, Sha256};

/// Os passos da tela "Instalando o FerOS", na ordem.
pub const STEPS: [&str; 8] = [
    "Conferindo a mídia de instalação",
    "Preparando o disco",
    "Criando as partições (GPT)",
    "Formatando a partição EFI (FAT32)",
    "Formatando a partição do FerOS",
    "Copiando o sistema",
    "Instalando o carregador de boot",
    "Finalizando",
];

pub const IO_CHUNK: usize = 256 * 1024;
pub const INSTALL_SLOT: char = 'A';

/// De onde vêm os arquivos da versão (no FerOS: os módulos que o GRUB carregou da mídia, lidos por syscall).
pub trait Media {
    fn read(&mut self, file: &FileEntry, offset: u64, buf: &mut [u8]) -> Result<usize, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    Manifest(ManifestError),
    Plan(PlanError),
    Media(String),
    Disk(String),
    Verify(String),
}
impl core::fmt::Display for InstallError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            InstallError::Manifest(e) => write!(f, "{e}"),
            InstallError::Plan(PlanError::TooSmall { need_bytes }) => write!(f, "disco pequeno demais (mínimo {})", crate::human_size(*need_bytes)),
            InstallError::Media(e) => write!(f, "mídia de instalação: {e}"),
            InstallError::Disk(e) => write!(f, "erro de disco: {e}"),
            InstallError::Verify(e) => write!(f, "cópia não confere: {e}"),
        }
    }
}
impl From<fatcore::FsError> for InstallError {
    fn from(e: fatcore::FsError) -> Self { InstallError::Disk(format!("{e:?}")) }
}

enum Phase {
    Check { file: usize, off: u64, h: Sha256 },
    Prepare,
    Partition,
    FormatEsp,
    FormatData,
    Copy { file: usize, off: u64 },
    Boot { off: u64 },
    Verify { file: usize, off: u64, h: Sha256 },
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress { Working, Done }

pub struct Installer {
    pub manifest: Manifest,
    pub layout: Layout,
    guids: [Guid; 3],
    volume_id: u32,
    phase: Phase,
    fat: Option<Fat>,
    buf: Vec<u8>,
    pub done_bytes: u64,
    total_bytes: u64,
    pub log: Vec<String>,
}

impl Installer {
    /// Confere a assinatura do manifesto da mídia e o tamanho do disco antes de tocar em qualquer setor.
    pub fn new(manifest_text: &str, public_key: &[u8; 32], disk_sectors: u64, entropy: [u8; 52]) -> Result<Installer, InstallError> {
        let manifest = Manifest::parse(manifest_text).map_err(InstallError::Manifest)?;
        manifest.verify(public_key).map_err(InstallError::Manifest)?;
        if manifest.boot.is_none() { return Err(InstallError::Media("a mídia não traz o carregador UEFI".into())); }
        let layout = layout::plan(disk_sectors).map_err(InstallError::Plan)?;
        let g = |i: usize| { let mut s = [0u8; 16]; s.copy_from_slice(&entropy[i * 16..i * 16 + 16]); Guid::random(s) };
        let total = manifest.total_bytes();
        Ok(Installer {
            guids: [g(0), g(1), g(2)], volume_id: u32::from_le_bytes([entropy[48], entropy[49], entropy[50], entropy[51]]),
            manifest, layout, phase: Phase::Check { file: 0, off: 0, h: Sha256::new() }, fat: None, buf: vec![0u8; IO_CHUNK],
            done_bytes: 0, total_bytes: total, log: Vec::new(),
        })
    }

    /// Índice do passo em `STEPS`.
    pub fn step(&self) -> usize {
        match self.phase {
            Phase::Check { .. } => 0, Phase::Prepare => 1, Phase::Partition => 2, Phase::FormatEsp => 3, Phase::FormatData => 4,
            Phase::Copy { .. } => 5, Phase::Boot { .. } => 6, Phase::Verify { .. } | Phase::Done => 7,
        }
    }
    /// 0.0 ..= 1.0 (conferir, copiar e verificar pesam o mesmo; o resto é pequeno).
    pub fn fraction(&self) -> f32 {
        if matches!(self.phase, Phase::Done) { return 1.0; }
        let fixed = 4.0 * 0.02;
        let per = (1.0 - fixed) / 3.0;
        let t = self.total_bytes.max(1) as f32;
        let small = (self.step().min(5).saturating_sub(1)) as f32 * 0.02;
        match self.phase {
            Phase::Check { .. } => per * (self.done_bytes as f32 / t),
            Phase::Prepare | Phase::Partition | Phase::FormatEsp | Phase::FormatData => per + small,
            Phase::Copy { .. } | Phase::Boot { .. } => per + fixed + per * (self.done_bytes as f32 / t).min(1.0),
            Phase::Verify { .. } => 2.0 * per + fixed + per * (self.done_bytes as f32 / t).min(1.0),
            Phase::Done => 1.0,
        }
    }

    fn slot_files(&self) -> &[FileEntry] { &self.manifest.files }
    fn fat(&mut self) -> &mut Fat { self.fat.as_mut().expect("FAT montada") }

    /// Faz até `budget` bytes de trabalho. `Done` quando terminou (o chamador então descarrega o cache do disco).
    pub fn work(&mut self, disk: &mut dyn Block, media: &mut dyn Media, budget: usize) -> Result<Progress, InstallError> {
        let mut spent = 0usize;
        let first_step = self.step();
        while spent < budget.max(1) {
            // um passo novo por chamada: a tela mostra cada um marcado, mesmo os rapidos
            if self.step() != first_step { return Ok(Progress::Working); }
            match core::mem::replace(&mut self.phase, Phase::Done) {
                Phase::Check { file, off, mut h } => {
                    let Some(f) = self.manifest.files.get(file).or(if file == self.manifest.files.len() { self.manifest.boot.as_ref() } else { None }).cloned() else {
                        self.done_bytes = 0;
                        self.log.push("mídia conferida: todos os arquivos batem com o manifesto assinado".into());
                        self.phase = Phase::Prepare;
                        continue;
                    };
                    let n = ((f.size - off) as usize).min(IO_CHUNK);
                    let got = media.read(&f, off, &mut self.buf[..n]).map_err(InstallError::Media)?;
                    if got != n { return Err(InstallError::Media(format!("{} terminou antes do esperado", f.file))); }
                    h.update(&self.buf[..n]);
                    self.done_bytes += n as u64;
                    spent += n.max(512);
                    if off + n as u64 >= f.size {
                        let got = crate::hex(&h.finalize());
                        if got != f.sha256 { return Err(InstallError::Media(format!("{} está corrompido (SHA-256 não confere)", f.file))); }
                        self.phase = Phase::Check { file: file + 1, off: 0, h: Sha256::new() };
                    } else {
                        self.phase = Phase::Check { file, off: off + n as u64, h };
                    }
                }
                Phase::Prepare => {
                    if disk.blocks() != self.layout.total { return Err(InstallError::Disk("o disco mudou de tamanho".into())); }
                    gpt::wipe(disk).map_err(InstallError::Disk)?;
                    // assinaturas velhas no começo das futuras partições (outro sistema de arquivos)
                    let z = vec![0u8; 1 << 20];
                    disk.write(self.layout.esp.start, &z).map_err(InstallError::Disk)?;
                    disk.write(self.layout.data.start, &z).map_err(InstallError::Disk)?;
                    spent += 3 << 20;
                    self.phase = Phase::Partition;
                }
                Phase::Partition => {
                    let [d, e, p] = self.guids;
                    gpt::write(disk, &self.layout, d, e, p).map_err(InstallError::Disk)?;
                    if gpt::read(disk).map(|v| v.len()) != Some(2) { return Err(InstallError::Verify("a tabela GPT gravada não foi lida de volta".into())); }
                    self.log.push(format!("GPT: EFI {} setores em {}, FerOS {} setores em {}", self.layout.esp.len, self.layout.esp.start, self.layout.data.len, self.layout.data.start));
                    spent += 64 << 10;
                    self.phase = Phase::FormatEsp;
                }
                Phase::FormatEsp => {
                    let g = fatcore::mkfs::format_fat32(disk, self.layout.esp.start, self.layout.esp.len, "FEROS EFI", self.volume_id)?;
                    self.log.push(format!("EFI: FAT32 com {} clusters de {} KiB", g.clusters, g.sectors_per_cluster as u32 / 2));
                    self.fat = Some(Fat::mount(disk, self.layout.esp.start, self.layout.esp.len)?);
                    spent += (g.sectors_per_fat as usize * 2 + 32) * 512;
                    self.phase = Phase::FormatData;
                }
                Phase::FormatData => {
                    nextfs::format(disk, self.layout.data.start, self.layout.data.len).map_err(InstallError::Disk)?;
                    if !nextfs::looks_like_nextfs(disk, self.layout.data.start) { return Err(InstallError::Verify("NextFS não foi reconhecido depois de formatar".into())); }
                    let fat = self.fat();
                    for d in ["/feros", "/feros/A", "/feros/B"] { fat.mkdir(disk, d)?; }
                    spent += 64 << 10;
                    self.done_bytes = 0;
                    self.phase = Phase::Copy { file: 0, off: 0 };
                }
                Phase::Copy { file, off } => {
                    let Some(f) = self.slot_files().get(file).cloned() else {
                        let slot = INSTALL_SLOT;
                        let cfg = grub::slot_boot_cfg(slot, &self.manifest);
                        let full = self.manifest.full_text();
                        write_file(self.fat(), disk, &format!("/feros/{slot}/boot.cfg"), cfg.as_bytes())?;
                        write_file(self.fat(), disk, &format!("/feros/{slot}/manifest.txt"), full.as_bytes())?;
                        self.phase = Phase::Boot { off: 0 };
                        continue;
                    };
                    let path = format!("/feros/{}/{}", INSTALL_SLOT, f.file);
                    if off == 0 { self.fat().create(disk, &path)?; }
                    let n = ((f.size - off) as usize).min(IO_CHUNK);
                    if n > 0 {
                        let got = media.read(&f, off, &mut self.buf[..n]).map_err(InstallError::Media)?;
                        if got != n { return Err(InstallError::Media(format!("{} terminou antes do esperado", f.file))); }
                        let data = core::mem::take(&mut self.buf);
                        let r = self.fat().write(disk, &path, off, &data[..n]);
                        self.buf = data;
                        r?;
                    }
                    self.done_bytes += n as u64;
                    spent += n.max(512);
                    self.phase = if off + n as u64 >= f.size { Phase::Copy { file: file + 1, off: 0 } } else { Phase::Copy { file, off: off + n as u64 } };
                }
                Phase::Boot { off } => {
                    let f = self.manifest.boot.clone().expect("conferido em new");
                    if off == 0 { for d in ["/EFI", "/EFI/BOOT", "/boot", "/boot/grub"] { mkdir_ok(self.fat(), disk, d)?; } self.fat().create(disk, "/EFI/BOOT/BOOTX64.EFI")?; }
                    let n = ((f.size - off) as usize).min(IO_CHUNK);
                    if n > 0 {
                        let got = media.read(&f, off, &mut self.buf[..n]).map_err(InstallError::Media)?;
                        if got != n { return Err(InstallError::Media("carregador UEFI incompleto".into())); }
                        let data = core::mem::take(&mut self.buf);
                        let r = self.fat().write(disk, "/EFI/BOOT/BOOTX64.EFI", off, &data[..n]);
                        self.buf = data;
                        r?;
                    }
                    self.done_bytes += n as u64;
                    spent += n.max(512);
                    if off + (n as u64) < f.size { self.phase = Phase::Boot { off: off + n as u64 }; continue; }
                    write_file(self.fat(), disk, "/boot/grub/grub.cfg", grub::grub_cfg().as_bytes())?;
                    let mut env = grub::Env::default();
                    env.set("fer_slot", "A");
                    write_file(self.fat(), disk, "/boot/grub/grubenv", &env.encode().map_err(|e| InstallError::Disk(e.into()))?)?;
                    let info = format!("FerOS {} (build {})\ninstalado no slot A\n", self.manifest.version, self.manifest.build);
                    write_file(self.fat(), disk, "/feros/system.txt", info.as_bytes())?;
                    self.fat().sync(disk)?;
                    self.done_bytes = 0;
                    self.phase = Phase::Verify { file: 0, off: 0, h: Sha256::new() };
                }
                Phase::Verify { file, off, mut h } => {
                    // relê da FAT o que foi gravado (o kernel, os módulos e o carregador) e confere o SHA-256
                    let files: Vec<(String, FileEntry)> = self.slot_files().iter().map(|f| (format!("/feros/{}/{}", INSTALL_SLOT, f.file), f.clone()))
                        .chain(self.manifest.boot.iter().map(|f| (String::from("/EFI/BOOT/BOOTX64.EFI"), f.clone()))).collect();
                    let Some((path, f)) = files.get(file).cloned() else {
                        self.fat().sync(disk)?;
                        self.log.push("cópia conferida: o disco tem exatamente a versão da mídia".into());
                        self.phase = Phase::Done;
                        return Ok(Progress::Done);
                    };
                    let n = ((f.size - off) as usize).min(IO_CHUNK);
                    let mut data = core::mem::take(&mut self.buf);
                    let r = self.fat().read(disk, &path, off, &mut data[..n]);
                    if let Ok(got) = r { h.update(&data[..got]); }
                    self.buf = data;
                    let got = r?;
                    if got != n { return Err(InstallError::Verify(format!("{} ficou menor no disco", f.file))); }
                    self.done_bytes += n as u64;
                    spent += n.max(512);
                    if off + n as u64 >= f.size {
                        if crate::hex(&h.finalize()) != f.sha256 { return Err(InstallError::Verify(format!("{} gravado com conteúdo diferente", f.file))); }
                        self.phase = Phase::Verify { file: file + 1, off: 0, h: Sha256::new() };
                    } else {
                        self.phase = Phase::Verify { file, off: off + n as u64, h };
                    }
                }
                Phase::Done => { self.phase = Phase::Done; return Ok(Progress::Done); }
            }
        }
        Ok(Progress::Working)
    }
}

pub(crate) fn mkdir_ok(fs: &mut dyn Fs, b: &mut dyn Block, d: &str) -> Result<(), InstallError> {
    match fs.mkdir(b, d) { Ok(()) | Err(fatcore::FsError::Exists) => Ok(()), Err(e) => Err(e.into()) }
}

pub(crate) fn write_file(fs: &mut dyn Fs, b: &mut dyn Block, path: &str, data: &[u8]) -> Result<(), InstallError> {
    fs.create(b, path)?;
    if !data.is_empty() { fs.write(b, path, 0, data)?; }
    Ok(())
}

pub(crate) fn read_file(fs: &mut dyn Fs, b: &mut dyn Block, path: &str, max: usize) -> Result<Vec<u8>, InstallError> {
    let (dir, size) = fs.stat(b, path)?;
    if dir { return Err(InstallError::Disk(format!("{path} é uma pasta"))); }
    let n = (size as usize).min(max);
    let mut v = vec![0u8; n];
    let got = fs.read(b, path, 0, &mut v)?;
    v.truncate(got);
    Ok(v)
}

/// Mídia na memória (testes e a instalação de teste).
pub struct MemMedia { pub files: Vec<(String, Vec<u8>)> }
impl Media for MemMedia {
    fn read(&mut self, file: &FileEntry, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
        let (_, d) = self.files.iter().find(|(n, _)| *n == file.file).ok_or_else(|| format!("{} ausente", file.file))?;
        let a = (offset as usize).min(d.len());
        let n = buf.len().min(d.len() - a);
        buf[..n].copy_from_slice(&d[a..a + n]);
        Ok(n)
    }
}

/// Monta a FAT da partição EFI de um disco já instalado.
pub fn mount_esp(disk: &mut dyn Block) -> Result<(Fat, layout::Part), InstallError> {
    let entries = gpt::read(disk).ok_or(InstallError::Disk("sem tabela GPT".into()))?;
    let esp = entries.iter().find(|e| e.type_guid == gpt::ESP_TYPE).ok_or(InstallError::Disk("sem partição EFI".into()))?;
    let part = layout::Part { start: esp.first, len: esp.len() };
    Ok((Fat::mount(disk, part.start, part.len)?, part))
}

pub fn boxed_err(e: InstallError) -> Box<dyn core::fmt::Display> { Box::new(e.to_string()) }

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testkit::SparseDisk;

    pub(crate) const SECRET: [u8; 32] = [42; 32];

    pub(crate) fn media(build: &str, gui: &[u8]) -> (String, MemMedia) {
        let kernel: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        let disk_mod = vec![3u8; 4956];
        let efi = vec![0xEFu8; 300_000];
        let text = crate::manifest::build_signed(build, "0.26.0", 1 << 20,
            &[("kernel", "feros-x86_64.elf", &kernel), ("disk", "disk.nximg", &disk_mod), ("gui", "gui.nximg", gui)], Some(("BOOTX64.EFI", &efi)), &SECRET);
        (text, MemMedia { files: vec![("feros-x86_64.elf".into(), kernel), ("disk.nximg".into(), disk_mod), ("gui.nximg".into(), gui.to_vec()), ("BOOTX64.EFI".into(), efi)] })
    }

    pub(crate) fn installed_disk() -> (SparseDisk, String) {
        let gui: Vec<u8> = (0..2_500_000u32).map(|i| (i * 13 % 256) as u8).collect();
        let (text, mut m) = media("20261128.2000", &gui);
        let pk = crate::manifest::public_key_of(&SECRET);
        let mut d = SparseDisk::new(4 * 1024 * 1024);
        let mut ins = Installer::new(&text, &pk, d.total, [9; 52]).unwrap();
        let mut seen = Vec::new();
        let mut last = 0.0f32;
        loop {
            let p = ins.work(&mut d, &mut m, 512 * 1024).unwrap();
            assert!(ins.fraction() >= last - 1e-6, "progresso nunca volta");
            last = ins.fraction();
            if seen.last() != Some(&ins.step()) { seen.push(ins.step()); }
            if p == Progress::Done { break; }
        }
        assert_eq!(seen, (0..8).collect::<Vec<_>>(), "passa por todos os passos na ordem");
        (d, text)
    }

    #[test]
    fn install_writes_a_bootable_layout() {
        let (mut d, text) = installed_disk();
        let m = Manifest::parse(&text).unwrap();
        let (mut fat, esp) = mount_esp(&mut d).unwrap();
        assert_eq!(esp.start, 2048);
        assert_eq!(fat.kind(), "FAT32");
        let cfg = read_file(&mut fat, &mut d, "/boot/grub/grub.cfg", 1 << 16).unwrap();
        assert!(core::str::from_utf8(&cfg).unwrap().contains("load_env"));
        let env = grub::Env::parse(&read_file(&mut fat, &mut d, "/boot/grub/grubenv", 4096).unwrap());
        assert_eq!(env.slot(), 'A');
        let boot = read_file(&mut fat, &mut d, "/feros/A/boot.cfg", 4096).unwrap();
        assert!(core::str::from_utf8(&boot).unwrap().contains("module2 /feros/A/gui.nximg gui"));
        let gui = read_file(&mut fat, &mut d, "/feros/A/gui.nximg", 8 << 20).unwrap();
        assert_eq!(crate::sha256_hex(&gui), m.file("gui.nximg").unwrap().sha256);
        let efi = read_file(&mut fat, &mut d, "/EFI/BOOT/BOOTX64.EFI", 1 << 20).unwrap();
        assert_eq!(efi.len(), 300_000);
        assert!(fat.stat(&mut d, "/feros/B").unwrap().0, "slot B vazio, pronto para a primeira atualização");
        let saved = core::str::from_utf8(&read_file(&mut fat, &mut d, "/feros/A/manifest.txt", 1 << 20).unwrap()).unwrap().to_string();
        assert_eq!(Manifest::parse(&saved).unwrap(), m);
        let parts = gpt::read(&mut d).unwrap();
        assert!(nextfs::looks_like_nextfs(&mut d, parts[1].first));
    }

    #[test]
    fn corrupted_media_or_bad_signature_never_touch_the_disk() {
        let (text, mut m) = media("20261128.2000", &[1u8; 5000]);
        let pk = crate::manifest::public_key_of(&SECRET);
        assert!(matches!(Installer::new(&text, &crate::manifest::public_key_of(&[1; 32]), 4 << 20, [0; 52]), Err(InstallError::Manifest(ManifestError::BadSignature))));
        assert!(matches!(Installer::new(&text, &pk, 1_000_000, [0; 52]), Err(InstallError::Plan(_))));
        m.files[2].1[10] ^= 1; // gui.nximg estragado na mídia
        let mut d = SparseDisk::new(4 * 1024 * 1024);
        let mut ins = Installer::new(&text, &pk, d.total, [0; 52]).unwrap();
        let err = loop { match ins.work(&mut d, &mut m, 1 << 20) { Ok(Progress::Done) => panic!("nao podia terminar"), Ok(_) => {} Err(e) => break e } };
        assert!(matches!(err, InstallError::Media(ref s) if s.contains("gui.nximg")), "{err}");
        assert_eq!(d.writes, 0, "nenhum setor gravado antes de conferir a mídia inteira");
    }

    #[test]
    fn disk_removed_in_the_middle_reports_error() {
        let (text, mut m) = media("20261128.2000", &[1u8; 5000]);
        let pk = crate::manifest::public_key_of(&SECRET);
        let mut d = SparseDisk::new(4 * 1024 * 1024);
        d.fail_after = Some(50);
        let mut ins = Installer::new(&text, &pk, d.total, [0; 52]).unwrap();
        let err = loop { match ins.work(&mut d, &mut m, 1 << 20) { Ok(Progress::Done) => panic!("nao podia terminar"), Ok(_) => {} Err(e) => break e } };
        assert!(matches!(err, InstallError::Disk(_)), "{err}");
    }
}
