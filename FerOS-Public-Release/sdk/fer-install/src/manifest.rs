//! Manifesto assinado de uma versão do FerOS (mídia de instalação ou repositório de atualização).
//!
//! ```text
//! feros-manifest 1
//! build 20261203.1530
//! version 0.26.0
//! chunk 1048576
//! file kernel feros-x86_64.elf 2311824 <sha256>     ← módulo GRUB "kernel" = o próprio kernel (multiboot2)
//! file gui gui.nximg 24790625 <sha256>              ← módulo2 ... gui
//! boot BOOTX64.EFI 4194304 <sha256>                 ← carregador UEFI (GRUB)
//! part gui.nximg 0 <sha256>                         ← SHA-256 de cada bloco de `chunk` bytes (downloads)
//! signature <128 hex>                               ← Ed25519 sobre todos os bytes ANTES desta linha
//! ```
use alloc::{string::String, vec::Vec};

pub const MAGIC: &str = "feros-manifest 1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// Nome do módulo GRUB (`kernel` para o kernel; vazio para o carregador EFI).
    pub module: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub parts: Vec<String>,
}
impl FileEntry {
    pub fn is_kernel(&self) -> bool { self.module == "kernel" }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub build: String,
    pub version: String,
    pub chunk: u64,
    /// Kernel e módulos, na ordem em que o GRUB os carrega.
    pub files: Vec<FileEntry>,
    /// Carregador UEFI.
    pub boot: Option<FileEntry>,
    /// Texto exato que foi assinado e a assinatura.
    pub signed_text: String,
    pub signature: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError { Format(String), NoSignature, BadSignature, BadKey }

impl core::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            ManifestError::Format(s) => write!(f, "manifesto inválido: {s}"),
            ManifestError::NoSignature => f.write_str("manifesto sem assinatura"),
            ManifestError::BadSignature => f.write_str("assinatura do manifesto não confere"),
            ManifestError::BadKey => f.write_str("chave pública inválida"),
        }
    }
}

fn bad(s: &str) -> ManifestError { ManifestError::Format(s.into()) }

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
        let sig_at = text.find("\nsignature ").map(|i| i + 1).ok_or(ManifestError::NoSignature)?;
        let signed_text = &text[..sig_at];
        let sig_line = text[sig_at..].lines().next().unwrap_or("");
        let signature = crate::unhex(sig_line.trim_start_matches("signature ").trim()).ok_or(bad("assinatura não é hexadecimal"))?;
        if signature.len() != 64 { return Err(bad("assinatura com tamanho errado")); }
        let mut lines = signed_text.lines();
        if lines.next() != Some(MAGIC) { return Err(bad("cabeçalho")); }
        let mut m = Manifest { build: String::new(), version: String::new(), chunk: 1 << 20, files: Vec::new(), boot: None, signed_text: signed_text.into(), signature };
        for line in lines {
            let w: Vec<&str> = line.split_ascii_whitespace().collect();
            match w.as_slice() {
                [] => {}
                ["build", b] => m.build = (*b).into(),
                ["version", v] => m.version = (*v).into(),
                ["chunk", c] => m.chunk = c.parse().map_err(|_| bad("chunk"))?,
                ["file", module, file, size, sha] => {
                    check_name(file)?;
                    if !module.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') { return Err(bad("nome de módulo")); }
                    m.files.push(FileEntry { module: (*module).into(), file: (*file).into(), size: size.parse().map_err(|_| bad("tamanho"))?, sha256: check_sha(sha)?, parts: Vec::new() });
                }
                ["boot", file, size, sha] => {
                    check_name(file)?;
                    m.boot = Some(FileEntry { module: String::new(), file: (*file).into(), size: size.parse().map_err(|_| bad("tamanho"))?, sha256: check_sha(sha)?, parts: Vec::new() });
                }
                ["part", file, idx, sha] => {
                    let idx: usize = idx.parse().map_err(|_| bad("índice de bloco"))?;
                    let sha = check_sha(sha)?;
                    let e = m.files.iter_mut().chain(m.boot.iter_mut()).find(|e| e.file == *file).ok_or(bad("bloco de arquivo desconhecido"))?;
                    if idx != e.parts.len() { return Err(bad("blocos fora de ordem")); }
                    e.parts.push(sha);
                }
                _ => return Err(ManifestError::Format(alloc::format!("linha desconhecida: {}", line.chars().take(40).collect::<String>()))),
            }
        }
        if m.build.is_empty() || build_number(&m.build).is_none() { return Err(bad("build")); }
        if m.chunk == 0 || m.chunk % 512 != 0 { return Err(bad("chunk")); }
        if !m.files.iter().any(|f| f.is_kernel()) { return Err(bad("sem kernel")); }
        for f in m.files.iter().chain(m.boot.iter()) {
            if !f.parts.is_empty() && f.parts.len() as u64 != f.size.div_ceil(m.chunk).max(1) { return Err(bad("número de blocos")); }
        }
        Ok(m)
    }

    /// Confere a assinatura Ed25519 com a chave pública do FerOS embutida no sistema.
    pub fn verify(&self, public_key: &[u8; 32]) -> Result<(), ManifestError> {
        use ed25519_dalek::{Signature, Verifier, VerifyingKey};
        let key = VerifyingKey::from_bytes(public_key).map_err(|_| ManifestError::BadKey)?;
        let sig = Signature::from_slice(&self.signature).map_err(|_| ManifestError::BadSignature)?;
        key.verify(self.signed_text.as_bytes(), &sig).map_err(|_| ManifestError::BadSignature)
    }

    pub fn file(&self, name: &str) -> Option<&FileEntry> { self.files.iter().chain(self.boot.iter()).find(|f| f.file == name) }
    pub fn total_bytes(&self) -> u64 { self.files.iter().chain(self.boot.iter()).map(|f| f.size).sum() }
    /// Texto completo (assinado + linha da assinatura), para gravar junto com a versão instalada.
    pub fn full_text(&self) -> String { let mut s = self.signed_text.clone(); s.push_str("signature "); s.push_str(&crate::hex(&self.signature)); s.push('\n'); s }
    pub fn is_newer_than(&self, build: &str) -> bool {
        match (build_number(&self.build), build_number(build)) { (Some(a), Some(b)) => a > b, (Some(_), None) => true, _ => false }
    }
}

/// "20261203.1530" -> 202612031530.
pub fn build_number(build: &str) -> Option<u64> {
    let (d, t) = build.split_once('.')?;
    if d.len() != 8 || t.len() != 4 || !d.bytes().chain(t.bytes()).all(|c| c.is_ascii_digit()) { return None; }
    alloc::format!("{d}{t}").parse().ok()
}

fn check_name(n: &str) -> Result<(), ManifestError> {
    // nomes curtos e simples: viram arquivos na FAT32 e caminhos no grub.cfg
    if n.is_empty() || n.len() > 64 || n.starts_with('.') || !n.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)) {
        return Err(bad("nome de arquivo"));
    }
    Ok(())
}
fn check_sha(s: &str) -> Result<String, ManifestError> {
    if s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()) { Ok(s.to_ascii_lowercase()) } else { Err(bad("sha256")) }
}

/// Monta e assina um manifesto (o build usa o mesmo formato a partir do Python; isto serve aos testes e ferramentas).
pub fn build_signed(build: &str, version: &str, chunk: u64, files: &[(&str, &str, &[u8])], boot: Option<(&str, &[u8])>, secret: &[u8; 32]) -> String {
    use ed25519_dalek::{Signer, SigningKey};
    let mut t = String::from(MAGIC);
    t.push('\n');
    t.push_str(&alloc::format!("build {build}\nversion {version}\nchunk {chunk}\n"));
    for (module, file, data) in files { t.push_str(&alloc::format!("file {module} {file} {} {}\n", data.len(), crate::sha256_hex(data))); }
    if let Some((file, data)) = boot { t.push_str(&alloc::format!("boot {file} {} {}\n", data.len(), crate::sha256_hex(data))); }
    let all = files.iter().map(|(_, f, d)| (*f, *d)).chain(boot);
    for (file, data) in all {
        let n = (data.len() as u64).div_ceil(chunk).max(1);
        for i in 0..n {
            let a = (i * chunk) as usize;
            let z = ((i + 1) * chunk).min(data.len() as u64) as usize;
            t.push_str(&alloc::format!("part {file} {i} {}\n", crate::sha256_hex(&data[a.min(data.len())..z])));
        }
    }
    let sig = SigningKey::from_bytes(secret).sign(t.as_bytes());
    t.push_str("signature ");
    t.push_str(&crate::hex(&sig.to_bytes()));
    t.push('\n');
    t
}

pub fn public_key_of(secret: &[u8; 32]) -> [u8; 32] { ed25519_dalek::SigningKey::from_bytes(secret).verifying_key().to_bytes() }


#[cfg(test)]
mod tests {
    use super::*;
    const SECRET: [u8; 32] = [7; 32];

    fn sample() -> String {
        build_signed("20261203.1530", "0.26.0", 1024, &[("kernel", "feros-x86_64.elf", b"KERNEL!"), ("gui", "gui.nximg", &[9u8; 3000])], Some(("BOOTX64.EFI", b"EFI")), &SECRET)
    }

    #[test]
    fn signed_manifest_parses_and_verifies() {
        let m = Manifest::parse(&sample()).unwrap();
        assert_eq!(m.build, "20261203.1530");
        assert_eq!(m.files.len(), 2);
        assert!(m.files[0].is_kernel());
        assert_eq!(m.file("gui.nximg").unwrap().parts.len(), 3);
        assert_eq!(m.boot.as_ref().unwrap().file, "BOOTX64.EFI");
        m.verify(&public_key_of(&SECRET)).unwrap();
        assert_eq!(m.verify(&public_key_of(&[8; 32])), Err(ManifestError::BadSignature), "outra chave");
        assert_eq!(Manifest::parse(&m.full_text()).unwrap(), m);
        assert!(m.is_newer_than("20261128.2000") && !m.is_newer_than("20261203.1530"));
    }

    #[test]
    fn tampering_is_caught() {
        let t = sample().replace("version 0.26.0", "version 0.26.1");
        let m = Manifest::parse(&t).unwrap();
        assert_eq!(m.verify(&public_key_of(&SECRET)), Err(ManifestError::BadSignature));
        assert!(Manifest::parse(&sample().replace("gui.nximg 3000", "../gui 3000")).is_err());
        assert_eq!(Manifest::parse("feros-manifest 1\nbuild 20261203.1530\n"), Err(ManifestError::NoSignature));
        assert_eq!(build_number("2026120.1530"), None);
    }
}
