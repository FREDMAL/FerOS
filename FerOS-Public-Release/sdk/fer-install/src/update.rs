//! Atualização sem formatar: grava a versão nova no slot que não está em uso, confere, e arma o teste no `grubenv`.
//! O slot em uso nunca é tocado, então faltar luz no meio só deixa o slot de destino pela metade: o sistema continua
//! subindo na versão atual e a próxima tentativa recomeça.
use crate::grub::{self, Env};
use crate::install::{mkdir_ok, mount_esp, read_file, write_file, InstallError, IO_CHUNK};

/// C22.9: tamanho de cada passo das cópias locais (arquivo igual ao do slot em uso) e da conferência. Antes era o
/// `IO_CHUNK` (256 KiB) e um passo é indivisível: em segundo plano, com orçamento de 64 KiB por volta, cada volta da
/// interface ainda fazia 256 KiB de leitura e gravação (~27 ms no Surface Go). Em primeiro plano o laço faz vários
/// passos por chamada, então o total por volta não muda.
pub const LOCAL_STEP: usize = 64 * 1024;
use crate::manifest::{FileEntry, Manifest};
use crate::Block;
use alloc::{format, string::{String, ToString}, vec::Vec};
use core::task::Poll;
use fatcore::{fat::Fat, Fs};
use sha2::{Digest, Sha256};

pub const STEPS: [&str; 5] = [
    "Conferindo a assinatura",
    "Baixando a versão nova",
    "Verificando os arquivos",
    "Atualizando o carregador de boot",
    "Finalizando",
];
/// Os mesmos passos quando a versão nova vem da mídia (pendrive/CD do modo live).
pub const STEPS_MEDIA: [&str; 5] = [
    "Conferindo a mídia",
    "Copiando a versão nova",
    "Verificando os arquivos",
    "Atualizando o carregador de boot",
    "Finalizando",
];

/// C18: os passos do download em segundo plano (não mexe no boot: só deixa a versão pronta no slot livre).
pub const STEPS_STAGE: [&str; 5] = [
    "Conferindo a assinatura",
    "Baixando a versão nova",
    "Verificando os arquivos",
    "Preparando o slot livre",
    "Pronto para instalar",
];

/// De onde vêm os blocos da versão nova: a rede (repositório HTTP) ou a mídia do modo live.
pub trait Fetch {
    /// Bloco `index` (de `chunk` bytes; o último pode ser menor) de `file`. `Pending` enquanto o download não chega.
    fn chunk(&mut self, file: &FileEntry, index: usize, chunk: u64) -> Poll<Result<Vec<u8>, String>>;
}

/// Uma mídia vira fonte: os blocos são lidos na hora.
pub struct MediaFetch<'a>(pub &'a mut dyn crate::install::Media);
impl Fetch for MediaFetch<'_> {
    fn chunk(&mut self, file: &FileEntry, index: usize, chunk: u64) -> Poll<Result<Vec<u8>, String>> {
        let off = index as u64 * chunk;
        let n = (file.size.saturating_sub(off)).min(chunk) as usize;
        let mut v = alloc::vec![0u8; n];
        Poll::Ready(self.0.read(file, off, &mut v).and_then(|got| if got == n { Ok(v) } else { Err("mídia curta".into()) }))
    }
}

/// O que está instalado num disco (lido da partição EFI).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed { pub env: Env, pub slot: char, pub manifest: Option<Manifest>, pub other: Option<Manifest> }

pub fn read_installed(disk: &mut dyn Block) -> Result<Installed, InstallError> {
    let (mut fat, _) = mount_esp(disk)?;
    let env = Env::parse(&read_file(&mut fat, disk, "/boot/grub/grubenv", 4096)?);
    let slot = env.slot();
    let man = |fat: &mut Fat, disk: &mut dyn Block, s: char| read_file(fat, disk, &format!("/feros/{s}/manifest.txt"), 1 << 20).ok()
        .and_then(|b| String::from_utf8(b).ok()).and_then(|t| Manifest::parse(&t).ok());
    let manifest = man(&mut fat, disk, slot);
    let other = man(&mut fat, disk, grub::other(slot));
    Ok(Installed { env, slot, manifest, other })
}

/// Confirma o slot em que o sistema subiu (a interface chama quando está no ar). `Ok(true)` se o `grubenv` mudou.
pub fn commit_boot(disk: &mut dyn Block, booted: char) -> Result<bool, InstallError> {
    let (mut fat, _) = mount_esp(disk)?;
    let mut env = Env::parse(&read_file(&mut fat, disk, "/boot/grub/grubenv", 4096)?);
    if !env.commit(booted) { return Ok(false); }
    write_env(&mut fat, disk, &env)?;
    Ok(true)
}

/// Reescreve o `grubenv` no MESMO lugar (o arquivo tem 1024 bytes fixos; o GRUB exige isso para o `save_env`).
fn write_env(fat: &mut Fat, disk: &mut dyn Block, env: &Env) -> Result<(), InstallError> {
    let raw = env.encode().map_err(|e| InstallError::Disk(e.into()))?;
    fat.write(disk, "/boot/grub/grubenv", 0, &raw)?;
    fat.sync(disk)?;
    Ok(())
}

enum Phase {
    /// C18: so monta a partição EFI e vai direto para a verificação (instalar uma versão já baixada).
    Mount,
    Prepare,
    Fetch { file: usize, part: usize },
    Verify { file: usize, off: u64, h: Sha256 },
    Arm,
    Done,
}

pub struct Updater {
    pub manifest: Manifest,
    pub from_media: bool,
    pub target: char,
    current: Option<Manifest>,
    slot: char,
    phase: Phase,
    fat: Option<Fat>,
    pub done_bytes: u64,
    total_bytes: u64,
    /// Bytes que vieram de fato da fonte (o resto foi copiado do slot em uso).
    pub fetched_bytes: u64,
    pub log: Vec<String>,
    /// C18: baixa e confere, mas NÃO arma o boot de teste: a versão fica pronta no slot livre até a pessoa mandar
    /// instalar (`install_staged`). É o que a atualização automática em segundo plano usa.
    pub stage_only: bool,
    /// C22.8: pedaços que já estavam certos no slot de destino (de uma tentativa anterior interrompida).
    pub resumed_parts: u32,
}

impl Updater {
    /// `allow_same`: aceitar a mesma versão (reinstalar a partir da mídia). Pela rede só versões mais novas.
    pub fn new(manifest_text: &str, public_key: &[u8; 32], installed: &Installed, from_media: bool, allow_same: bool) -> Result<Updater, InstallError> {
        let manifest = Manifest::parse(manifest_text).map_err(InstallError::Manifest)?;
        manifest.verify(public_key).map_err(InstallError::Manifest)?;
        let cur_build = installed.manifest.as_ref().map(|m| m.build.clone()).unwrap_or_default();
        if !manifest.is_newer_than(&cur_build) && !(allow_same && manifest.build == cur_build) {
            return Err(InstallError::Verify(format!("a versão {} não é mais nova que a instalada ({})", manifest.build, cur_build)));
        }
        let total = manifest.files.iter().map(|f| f.size).sum();
        Ok(Updater {
            target: grub::other(installed.slot), slot: installed.slot, current: installed.manifest.clone(), manifest, from_media,
            phase: Phase::Prepare, fat: None, done_bytes: 0, total_bytes: total, fetched_bytes: 0, log: Vec::new(), stage_only: false, resumed_parts: 0,
        })
    }

    /// C18: só baixa e confere (ver `stage_only`).
    pub fn staged(mut self) -> Self { self.stage_only = true; self }

    /// C18: instala a versão que já está baixada e conferida no slot livre: confere a assinatura do manifesto do slot
    /// com a chave embutida, exige que seja mais nova que a em uso e que não tenha falhado antes (quarentena), RELÊ
    /// todos os arquivos contra o SHA-256 do manifesto (o disco pode ter mudado desde o download) e só então arma o
    /// boot de teste. Nada é baixado.
    pub fn install_staged(public_key: &[u8; 32], installed: &Installed) -> Result<Updater, InstallError> {
        let Some(m) = installed.other.clone() else { return Err(InstallError::Verify("não há versão baixada no slot livre".into())) };
        m.verify(public_key).map_err(InstallError::Manifest)?;
        let target = grub::other(installed.slot);
        if installed.env.slot_var("fer_bad") == Some(target) {
            return Err(InstallError::Verify(format!("a versão {} já falhou ao iniciar e foi desfeita; baixe outra", m.build)));
        }
        let cur_build = installed.manifest.as_ref().map(|x| x.build.clone()).unwrap_or_default();
        if !m.is_newer_than(&cur_build) {
            return Err(InstallError::Verify(format!("a versão baixada ({}) não é mais nova que a em uso ({})", m.build, cur_build)));
        }
        let total = m.files.iter().map(|f| f.size).sum();
        Ok(Updater {
            target, slot: installed.slot, current: installed.manifest.clone(), manifest: m, from_media: false,
            phase: Phase::Mount, fat: None, done_bytes: 0, total_bytes: total, fetched_bytes: 0, log: Vec::new(), stage_only: false, resumed_parts: 0,
        })
    }

    pub fn steps(&self) -> &'static [&'static str; 5] { if self.from_media { &STEPS_MEDIA } else if self.stage_only { &STEPS_STAGE } else { &STEPS } }
    pub fn step(&self) -> usize { match self.phase { Phase::Prepare => 0, Phase::Fetch { .. } => 1, Phase::Mount | Phase::Verify { .. } => 2, Phase::Arm => 3, Phase::Done => 4 } }
    pub fn fraction(&self) -> f32 {
        let t = self.total_bytes.max(1) as f32;
        match self.phase {
            Phase::Prepare | Phase::Mount => 0.0,
            Phase::Fetch { .. } => 0.02 + 0.68 * (self.done_bytes as f32 / t).min(1.0),
            Phase::Verify { .. } => 0.70 + 0.25 * (self.done_bytes as f32 / t).min(1.0),
            Phase::Arm => 0.96,
            Phase::Done => 1.0,
        }
    }
    /// Bytes que ainda faltam baixar, para a tela dizer "baixando 3,1 MB": dos arquivos que mudaram, só os pedaços
    /// cujo SHA-256 mudou (os iguais são copiados do slot em uso).
    pub fn download_bytes(&self) -> u64 {
        let chunk = self.manifest.chunk.max(1);
        self.manifest.files.iter().filter(|f| !self.unchanged(f)).map(|f| {
            let parts = f.size.div_ceil(chunk).max(1) as usize;
            (0..parts).filter(|&i| !self.reusable_part(f, i)).map(|i| (f.size - (i as u64 * chunk).min(f.size)).min(chunk)).sum::<u64>()
        }).sum()
    }
    /// O pedaço `i` do arquivo `f` (que mudou) é igual ao mesmo pedaço da versão em uso? Então vem do disco.
    fn reusable_part(&self, f: &FileEntry, i: usize) -> bool {
        let Some(cur) = self.current.as_ref() else { return false };
        if cur.chunk != self.manifest.chunk { return false; }
        let Some(old) = cur.file(&f.file) else { return false };
        let (Some(a), Some(b)) = (old.parts.get(i), f.parts.get(i)) else { return false };
        let chunk = self.manifest.chunk;
        let len = |size: u64| (size.saturating_sub(i as u64 * chunk)).min(chunk);
        a == b && len(old.size) == len(f.size) && len(f.size) > 0
    }
    fn unchanged(&self, f: &FileEntry) -> bool {
        self.current.as_ref().and_then(|c| c.file(&f.file)).is_some_and(|c| c.sha256 == f.sha256 && c.size == f.size)
    }
    fn fat(&mut self) -> &mut Fat { self.fat.as_mut().expect("FAT montada") }

    pub fn work(&mut self, disk: &mut dyn Block, src: &mut dyn Fetch, budget: usize) -> Result<crate::install::Progress, InstallError> {
        use crate::install::Progress;
        let mut spent = 0usize;
        let first_step = self.step();
        while spent < budget.max(1) {
            // um passo novo por chamada: a tela mostra cada um marcado, mesmo os rapidos
            if self.step() != first_step { return Ok(Progress::Working); }
            match core::mem::replace(&mut self.phase, Phase::Done) {
                Phase::Mount => {
                    let (fat, _) = mount_esp(disk)?;
                    self.fat = Some(fat);
                    self.done_bytes = 0;
                    self.phase = Phase::Verify { file: 0, off: 0, h: Sha256::new() };
                    spent += 64 << 10;
                }
                Phase::Prepare => {
                    let (fat, _) = mount_esp(disk)?;
                    self.fat = Some(fat);
                    let t = self.target;
                    // o slot de destino pode ter uma versão velha (ou uma atualização interrompida). C22.8: os arquivos que
                    // esta versão também tem ficam (cada pedaço é conferido pelo SHA-256 antes de ser aproveitado: uma
                    // queda de rede no meio não recomeça tudo do zero); o resto sai, e o boot.cfg/manifesto sempre (o
                    // slot só volta a ser inicializável no fim, no Arm)
                    let dir = format!("/feros/{t}");
                    mkdir_ok(self.fat(), disk, "/feros")?;
                    mkdir_ok(self.fat(), disk, &dir)?;
                    let keep: Vec<String> = self.manifest.files.iter().map(|f| f.file.to_ascii_lowercase()).collect();
                    let old: Vec<String> = self.fat().list(disk, &dir)?.into_iter().filter(|e| !e.dir).map(|e| e.name)
                        .filter(|n| !keep.contains(&n.to_ascii_lowercase())).collect();
                    for n in old { self.fat().unlink(disk, &format!("{dir}/{n}"))?; }
                    self.fat().sync(disk)?;
                    self.log.push(format!("slot {t} limpo; {} a baixar", crate::human_size(self.download_bytes())));
                    self.phase = Phase::Fetch { file: 0, part: 0 };
                    spent += 64 << 10;
                }
                Phase::Fetch { file, part } => {
                    let Some(f) = self.manifest.files.get(file).cloned() else {
                        if self.resumed_parts > 0 { self.log.push(format!("{} pedaço(s) aproveitados de uma tentativa anterior (conferidos pelo SHA-256)", self.resumed_parts)); }
                        self.done_bytes = 0;
                        self.phase = Phase::Verify { file: 0, off: 0, h: Sha256::new() };
                        continue;
                    };
                    let path = format!("/feros/{}/{}", self.target, f.file);
                    if part == 0 {
                        // C22.8: um arquivo de uma tentativa anterior fica (os pedaços certos são aproveitados), a não ser
                        // que esteja maior que o novo (sobraria lixo no fim)
                        let size = self.fat().stat(disk, &path).ok().filter(|s| !s.0).map(|s| s.1);
                        if size.is_none_or(|s| s > f.size) { self.fat().create(disk, &path)?; }
                    }
                    if self.unchanged(&f) {
                        // igual ao do slot em uso: cópia local, sem rede
                        let from = format!("/feros/{}/{}", self.slot, f.file);
                        let off = part as u64 * LOCAL_STEP as u64;
                        let n = (f.size - off).min(LOCAL_STEP as u64) as usize;
                        let mut buf = alloc::vec![0u8; n];
                        let got = self.fat().read(disk, &from, off, &mut buf)?;
                        if got != n { return Err(InstallError::Disk(format!("{from} menor que o manifesto"))); }
                        if n > 0 { self.fat().write(disk, &path, off, &buf)?; }
                        self.done_bytes += n as u64;
                        spent += n.max(512);
                        self.phase = if off + (n as u64) < f.size { Phase::Fetch { file, part: part + 1 } } else { Phase::Fetch { file: file + 1, part: 0 } };
                        continue;
                    }
                    let chunk = self.manifest.chunk;
                    let parts = f.size.div_ceil(chunk).max(1) as usize;
                    if self.reusable_part(&f, part) {
                        // o arquivo mudou, mas este pedaço não: lê do slot em uso e confere o SHA-256 antes de gravar
                        let from = format!("/feros/{}/{}", self.slot, f.file);
                        let off = part as u64 * chunk;
                        let n = (f.size - off).min(chunk) as usize;
                        let mut buf = alloc::vec![0u8; n];
                        let got = self.fat().read(disk, &from, off, &mut buf)?;
                        if got == n && f.parts.get(part).is_some_and(|h| &crate::sha256_hex(&buf) == h) {
                            self.fat().write(disk, &path, off, &buf)?;
                            self.done_bytes += n as u64;
                            spent += n.max(512);
                            self.phase = if part + 1 < parts { Phase::Fetch { file, part: part + 1 } } else { Phase::Fetch { file: file + 1, part: 0 } };
                            continue;
                        }
                        // o disco não tem o que o manifesto diz (estragou?): baixa este pedaço
                    }
                    // C22.8: já baixado numa tentativa anterior (interrompida)? Confere o SHA-256 do pedaço no destino
                    {
                        let off = part as u64 * chunk;
                        let n = (f.size - off).min(chunk) as usize;
                        if n > 0 && self.fat().stat(disk, &path).is_ok_and(|s| s.1 >= off + n as u64) {
                            let mut buf = alloc::vec![0u8; n];
                            let got = self.fat().read(disk, &path, off, &mut buf)?;
                            if got == n && f.parts.get(part).is_some_and(|h| &crate::sha256_hex(&buf) == h) {
                                self.done_bytes += n as u64;
                                self.resumed_parts += 1;
                                spent += n;
                                self.phase = if part + 1 < parts { Phase::Fetch { file, part: part + 1 } } else { Phase::Fetch { file: file + 1, part: 0 } };
                                continue;
                            }
                        }
                    }
                    match src.chunk(&f, part, chunk) {
                        Poll::Pending => { self.phase = Phase::Fetch { file, part }; return Ok(Progress::Working); }
                        Poll::Ready(Err(e)) => return Err(InstallError::Media(format!("{}: {e}", f.file))),
                        Poll::Ready(Ok(data)) => {
                            let expect = (f.size - part as u64 * chunk).min(chunk) as usize;
                            if data.len() != expect { return Err(InstallError::Verify(format!("{} bloco {part}: tamanho {} (esperado {expect})", f.file, data.len()))); }
                            if let Some(h) = f.parts.get(part) {
                                if &crate::sha256_hex(&data) != h { return Err(InstallError::Verify(format!("{} bloco {part}: SHA-256 não confere", f.file))); }
                            }
                            if !data.is_empty() { self.fat().write(disk, &path, part as u64 * chunk, &data)?; }
                            self.done_bytes += data.len() as u64;
                            self.fetched_bytes += data.len() as u64;
                            spent += data.len().max(512);
                            self.phase = if part + 1 < parts { Phase::Fetch { file, part: part + 1 } } else { Phase::Fetch { file: file + 1, part: 0 } };
                        }
                    }
                }
                Phase::Verify { file, off, mut h } => {
                    let Some(f) = self.manifest.files.get(file).cloned() else { self.phase = Phase::Arm; continue; };
                    let path = format!("/feros/{}/{}", self.target, f.file);
                    let n = ((f.size - off) as usize).min(if budget < IO_CHUNK { LOCAL_STEP } else { IO_CHUNK });
                    let mut buf = alloc::vec![0u8; n];
                    let got = self.fat().read(disk, &path, off, &mut buf)?;
                    if got != n { return Err(InstallError::Verify(format!("{} ficou menor no disco", f.file))); }
                    h.update(&buf);
                    self.done_bytes += n as u64;
                    spent += n.max(512);
                    if off + n as u64 >= f.size {
                        if crate::hex(&h.finalize()) != f.sha256 { return Err(InstallError::Verify(format!("{} gravado com conteúdo diferente", f.file))); }
                        self.phase = Phase::Verify { file: file + 1, off: 0, h: Sha256::new() };
                    } else {
                        self.phase = Phase::Verify { file, off: off + n as u64, h };
                    }
                }
                Phase::Arm => {
                    let t = self.target;
                    let cfg = grub::slot_boot_cfg(t, &self.manifest);
                    let full = self.manifest.full_text();
                    write_file(self.fat(), disk, &format!("/feros/{t}/boot.cfg"), cfg.as_bytes())?;
                    write_file(self.fat(), disk, &format!("/feros/{t}/manifest.txt"), full.as_bytes())?;
                    if self.stage_only {
                        // pronto e conferido, mas o boot continua no slot em uso até a pessoa mandar instalar
                        self.fat().sync(disk)?;
                        self.fat = None;
                        self.log.push(format!("slot {t} preparado com o build {} (conferido); instala quando a pessoa quiser", self.manifest.build));
                        self.phase = Phase::Done;
                        return Ok(Progress::Done);
                    }
                    let mut env = Env::parse(&read_file(self.fat(), disk, "/boot/grub/grubenv", 4096)?);
                    env.arm_trial(t);
                    let mut fat = self.fat.take().expect("FAT montada");
                    write_env(&mut fat, disk, &env)?;
                    self.log.push(format!("slot {t} pronto com o build {}; o próximo boot o testa", self.manifest.build));
                    self.phase = Phase::Done;
                    return Ok(Progress::Done);
                }
                Phase::Done => { self.phase = Phase::Done; return Ok(Progress::Done); }
            }
        }
        Ok(Progress::Working)
    }
}

impl core::fmt::Debug for Updater {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "Updater({} -> slot {})", self.manifest.build, self.target) }
}

pub fn describe_err(e: &InstallError) -> String { e.to_string() }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::{installed_disk, media, SECRET};
    use crate::install::{MemMedia, Progress};
    use alloc::vec;

    /// Rede de mentira: entrega um bloco por chamada e conta os bytes.
    struct Net { media: MemMedia, delivered: u64, pending_once: bool }
    impl Fetch for Net {
        fn chunk(&mut self, file: &FileEntry, index: usize, chunk: u64) -> Poll<Result<Vec<u8>, String>> {
            if self.pending_once { self.pending_once = false; return Poll::Pending; }
            self.pending_once = true;
            let r = MediaFetch(&mut self.media).chunk(file, index, chunk);
            if let Poll::Ready(Ok(v)) = &r { self.delivered += v.len() as u64; }
            r
        }
    }

    fn run(u: &mut Updater, d: &mut dyn Block, src: &mut dyn Fetch) -> Result<(), InstallError> {
        for _ in 0..10_000 { if u.work(d, src, 256 * 1024)? == Progress::Done { return Ok(()); } }
        panic!("nao terminou");
    }

    #[test]
    fn background_download_stages_without_arming_and_install_later_verifies_then_arms() {
        let (mut d, _) = installed_disk();
        let inst = read_installed(&mut d).unwrap();
        let gui2: Vec<u8> = (0..2_600_000u32).map(|i| (i * 31 % 256) as u8).collect();
        let (text, m2) = media("20261204.0900", &gui2);
        let pk = crate::manifest::public_key_of(&SECRET);
        let mut u = Updater::new(&text, &pk, &inst, false, false).unwrap().staged();
        let mut net = Net { media: m2, delivered: 0, pending_once: false };
        run(&mut u, &mut d, &mut net).unwrap();
        let after = read_installed(&mut d).unwrap();
        assert_eq!(after.env.get("fer_try"), "", "baixou mas NAO armou o teste");
        assert_eq!(after.slot, 'A');
        assert_eq!(after.other.as_ref().unwrap().build, "20261204.0900", "a versao nova esta pronta no slot B");
        // a pessoa manda instalar: confere tudo de novo e arma
        let mut ins = Updater::install_staged(&pk, &after).unwrap();
        let mut nothing = Net { media: MemMedia { files: Vec::new() }, delivered: 0, pending_once: false };
        run(&mut ins, &mut d, &mut nothing).unwrap();
        assert_eq!(nothing.delivered, 0, "nada baixado de novo");
        let armed = read_installed(&mut d).unwrap();
        assert_eq!(armed.env.slot_var("fer_try"), Some('B'));
    }

    /// C22.8: a rede cai no meio (o aparelho no Wi-Fi): a 2ª tentativa aproveita os pedaços já gravados no slot livre
    /// (conferidos pelo SHA-256) e baixa só o resto; um pedaço estragado no disco é baixado de novo.
    #[test]
    fn c228_atualizacao_interrompida_continua_de_onde_parou() {
        struct Cut { media: MemMedia, left: u32, delivered: u64 }
        impl Fetch for Cut {
            fn chunk(&mut self, file: &FileEntry, index: usize, chunk: u64) -> Poll<Result<Vec<u8>, String>> {
                if self.left == 0 { return Poll::Ready(Err("conexao cortada".into())); }
                self.left -= 1;
                let r = MediaFetch(&mut self.media).chunk(file, index, chunk);
                if let Poll::Ready(Ok(v)) = &r { self.delivered += v.len() as u64; }
                r
            }
        }
        let (mut d, _) = installed_disk();
        let inst = read_installed(&mut d).unwrap();
        let gui2: Vec<u8> = (0..2_600_000u32).map(|i| (i * 13 % 251) as u8).collect();
        let (text, m2) = media("20261204.1000", &gui2);
        let pk = crate::manifest::public_key_of(&SECRET);
        let mut u = Updater::new(&text, &pk, &inst, false, false).unwrap().staged();
        let total_dl = u.download_bytes();
        let mut cut = Cut { media: MemMedia { files: m2.files.clone() }, left: 2, delivered: 0 };
        assert!(run_until_err(&mut u, &mut d, &mut cut).is_err(), "a rede caiu no 3º pedaço");
        let first = cut.delivered;
        assert!(first > 0 && first < total_dl);
        // estraga um byte do 2º pedaço já gravado: esse tem que vir de novo
        {
            let (mut fat, _) = mount_esp(&mut d).unwrap();
            let gname = Manifest::parse(&text).unwrap().files.iter().find(|f| f.size == gui2.len() as u64).unwrap().file.clone();
            fat.write(&mut d, &format!("/feros/B/{gname}"), (1 << 20) + 5, b"Z").unwrap();
            fat.sync(&mut d).unwrap();
        }
        let mut u2 = Updater::new(&text, &pk, &read_installed(&mut d).unwrap(), false, false).unwrap().staged();
        let mut net = Net { media: m2, delivered: 0, pending_once: false };
        run(&mut u2, &mut d, &mut net).unwrap();
        assert_eq!(u2.resumed_parts, 1, "o 1º pedaço foi aproveitado; o 2º (estragado) veio de novo");
        assert_eq!(net.delivered, total_dl - (1 << 20), "a 2ª tentativa baixou só o que faltava");
        assert_eq!(read_installed(&mut d).unwrap().other.unwrap().build, "20261204.1000", "versão completa e conferida no slot B");
    }

    fn run_until_err(u: &mut Updater, d: &mut dyn Block, src: &mut dyn Fetch) -> Result<(), InstallError> {
        for _ in 0..10_000 { if u.work(d, src, 256 * 1024)? == Progress::Done { return Ok(()); } }
        panic!("nao terminou");
    }

    #[test]
    fn staged_install_refuses_a_tampered_slot_a_quarantined_build_and_a_foreign_key() {
        let (mut d, _) = installed_disk();
        let inst = read_installed(&mut d).unwrap();
        let gui2: Vec<u8> = (0..2_600_000u32).map(|i| (i * 7 % 256) as u8).collect();
        let (text, m2) = media("20261204.0930", &gui2);
        let pk = crate::manifest::public_key_of(&SECRET);
        let mut u = Updater::new(&text, &pk, &inst, false, false).unwrap().staged();
        run(&mut u, &mut d, &mut Net { media: m2, delivered: 0, pending_once: false }).unwrap();
        // chave errada: recusa antes de qualquer coisa
        let other_pk = crate::manifest::public_key_of(&[9u8; 32]);
        assert!(Updater::install_staged(&other_pk, &read_installed(&mut d).unwrap()).is_err());
        // alguem mexeu num arquivo do slot B depois do download: a releitura pega
        {
            let (mut fat, _) = mount_esp(&mut d).unwrap();
            let gname = read_installed(&mut d).unwrap().other.unwrap().files.iter().find(|f| f.size > 1000).unwrap().file.clone();
            fat.write(&mut d, &format!("/feros/B/{gname}"), 10, b"XX").unwrap();
            fat.sync(&mut d).unwrap();
        }
        let mut ins = Updater::install_staged(&pk, &read_installed(&mut d).unwrap()).unwrap();
        let e = run(&mut ins, &mut d, &mut Net { media: MemMedia { files: Vec::new() }, delivered: 0, pending_once: false }).unwrap_err();
        assert!(matches!(e, InstallError::Verify(_)), "{e:?}");
        assert_eq!(read_installed(&mut d).unwrap().env.get("fer_try"), "", "nao armou");
        // versao que ja falhou (quarentena): nao instala de novo
        let mut q = read_installed(&mut d).unwrap();
        q.env.set("fer_bad", "B");
        assert!(Updater::install_staged(&pk, &q).is_err());
    }

    #[test]
    fn network_update_downloads_only_what_changed_and_arms_the_trial() {
        let (mut d, _) = installed_disk();
        let inst = read_installed(&mut d).unwrap();
        assert_eq!((inst.slot, inst.manifest.as_ref().unwrap().build.as_str()), ('A', "20261128.2000"));
        // versao nova: so o gui mudou (o kernel e o disk sao iguais)
        let gui2: Vec<u8> = (0..2_600_000u32).map(|i| (i * 31 % 256) as u8).collect();
        let (text, m2) = media("20261203.1530", &gui2);
        let pk = crate::manifest::public_key_of(&SECRET);
        let mut u = Updater::new(&text, &pk, &inst, false, false).unwrap();
        assert_eq!(u.target, 'B');
        assert_eq!(u.download_bytes(), 2_600_000);
        let mut net = Net { media: m2, delivered: 0, pending_once: true };
        run(&mut u, &mut d, &mut net).unwrap();
        assert_eq!(net.delivered, 2_600_000, "o kernel veio do slot A, nao da rede");
        assert_eq!(u.fetched_bytes, 2_600_000);
        let after = read_installed(&mut d).unwrap();
        assert_eq!(after.env.slot_var("fer_try"), Some('B'));
        assert_eq!(after.slot, 'A', "ate confirmar, o padrao continua sendo o A");
        assert_eq!(after.other.unwrap().build, "20261203.1530");
        // GRUB tenta o B; a interface sobe e confirma
        let (mut fat, _) = mount_esp(&mut d).unwrap();
        let mut env = after.env.clone();
        env.set("fer_try", ""); env.set("fer_trying", "B");
        let raw = env.encode().unwrap();
        fat.write(&mut d, "/boot/grub/grubenv", 0, &raw).unwrap();
        assert!(commit_boot(&mut d, 'B').unwrap());
        let fin = read_installed(&mut d).unwrap();
        assert_eq!((fin.slot, fin.manifest.unwrap().build.as_str()), ('B', "20261203.1530"));
        assert!(!commit_boot(&mut d, 'B').unwrap(), "confirmar de novo nao reescreve nada");
    }

    #[test]
    fn a_changed_file_downloads_only_the_chunks_that_changed() {
        let (mut d, _) = installed_disk();
        let inst = read_installed(&mut d).unwrap();
        // o mesmo gui da versao instalada com uns bytes trocados no pedaco 1 (de 3 pedacos de 1 MiB)
        let mut gui2: Vec<u8> = (0..2_500_000u32).map(|i| (i * 13 % 256) as u8).collect();
        for b in &mut gui2[1_100_000..1_100_100] { *b ^= 0x5A; }
        let (text, m2) = media("20261203.1531", &gui2);
        let pk = crate::manifest::public_key_of(&SECRET);
        let mut u = Updater::new(&text, &pk, &inst, false, false).unwrap();
        assert_eq!(u.download_bytes(), 1 << 20, "so o pedaco 1");
        let mut net = Net { media: m2, delivered: 0, pending_once: false };
        run(&mut u, &mut d, &mut net).unwrap();
        assert_eq!(net.delivered, 1 << 20);
        assert_eq!(u.fetched_bytes, 1 << 20);
        // o arquivo inteiro do slot B confere (a etapa Verificar relê tudo contra o SHA-256 do manifesto)
        assert_eq!(read_installed(&mut d).unwrap().other.unwrap().build, "20261203.1531");
    }

    #[test]
    fn same_or_older_version_is_refused_and_a_corrupt_chunk_stops_the_update() {
        let (mut d, text) = installed_disk();
        let inst = read_installed(&mut d).unwrap();
        let pk = crate::manifest::public_key_of(&SECRET);
        assert!(Updater::new(&text, &pk, &inst, false, false).is_err());
        assert!(Updater::new(&text, &pk, &inst, true, true).is_ok(), "reinstalar da mídia pode");
        let (text2, mut m2) = media("20261203.1530", &vec![5u8; 1_500_000]);
        m2.files[2].1[1_200_000] ^= 0xFF; // bloco 1 do gui chega estragado
        let mut u = Updater::new(&text2, &pk, &inst, false, false).unwrap();
        let mut net = Net { media: m2, delivered: 0, pending_once: false };
        let e = run(&mut u, &mut d, &mut net).unwrap_err();
        assert!(e.to_string().contains("bloco 1"), "{e}");
        let still = read_installed(&mut d).unwrap();
        assert_eq!(still.env.slot_var("fer_try"), None, "nada armado: o proximo boot continua no A");
        assert_eq!(still.manifest.unwrap().build, "20261128.2000");
    }
}
