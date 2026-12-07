//! Normalizacao lexica de caminhos absolutos (sem symlinks, `..` e lexico).
use super::{VfsError, NAME_MAX, PATH_MAX};

/// Caminho normalizado em buffer fixo: sempre comeca com `/`, sem `.`/`..`,
/// sem barras duplicadas e sem barra final (exceto a raiz `/`).
#[derive(Clone, Copy)]
pub struct PathBuf {
    buf: [u8; PATH_MAX],
    len: usize,
}

impl PathBuf {
    pub const fn root() -> Self {
        let mut buf = [0u8; PATH_MAX];
        buf[0] = b'/';
        Self { buf, len: 1 }
    }
    pub fn as_str(&self) -> &str { core::str::from_utf8(&self.buf[..self.len]).unwrap_or("/") }
    pub fn is_root(&self) -> bool { self.len == 1 }

    fn push(&mut self, comp: &str) -> Result<(), VfsError> {
        let extra = comp.len() + if self.len == 1 { 0 } else { 1 };
        if self.len + extra > PATH_MAX { return Err(VfsError::NameTooLong); }
        if self.len != 1 { self.buf[self.len] = b'/'; self.len += 1; }
        self.buf[self.len..self.len + comp.len()].copy_from_slice(comp.as_bytes());
        self.len += comp.len();
        Ok(())
    }
    fn pop(&mut self) {
        if self.len == 1 { return; }
        while self.len > 1 && self.buf[self.len - 1] != b'/' { self.len -= 1; }
        if self.len > 1 { self.len -= 1; }
    }

    /// Normaliza um caminho absoluto fornecido pelo chamador.
    pub fn normalize(path: &str) -> Result<Self, VfsError> {
        if path.is_empty() || !path.starts_with('/') { return Err(VfsError::InvalidArgument); }
        let mut out = Self::root();
        for comp in path.split('/') {
            match comp {
                "" | "." => {}
                ".." => out.pop(),
                c => {
                    if c.len() > NAME_MAX { return Err(VfsError::NameTooLong); }
                    if c.bytes().any(|b| b < 0x20 || b == 0x7f) { return Err(VfsError::InvalidArgument); }
                    out.push(c)?;
                }
            }
        }
        Ok(out)
    }

    /// Separa `(pai, ultimo_componente)`. Erro para a raiz.
    pub fn split_parent(&self) -> Result<(PathBuf, &str), VfsError> {
        if self.is_root() { return Err(VfsError::InvalidArgument); }
        let s = self.as_str();
        let idx = s.rfind('/').unwrap_or(0);
        let mut parent = *self;
        parent.len = if idx == 0 { 1 } else { idx };
        Ok((parent, &s[idx + 1..]))
    }

    /// Se `prefix` e ancestral (ou igual) a `self`, devolve o resto (sem a barra inicial).
    pub fn strip_prefix<'a>(&'a self, prefix: &PathBuf) -> Option<&'a str> {
        let (s, p) = (self.as_str(), prefix.as_str());
        if p == "/" { return Some(&s[1..]); }
        if s == p { return Some(""); }
        if s.len() > p.len() && s.starts_with(p) && s.as_bytes()[p.len()] == b'/' {
            return Some(&s[p.len() + 1..]);
        }
        None
    }
}

impl PartialEq for PathBuf {
    fn eq(&self, other: &Self) -> bool { self.as_str() == other.as_str() }
}
impl Eq for PathBuf {}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;
    fn n(p: &str) -> Result<std::string::String, VfsError> { PathBuf::normalize(p).map(|x| x.as_str().into()) }
    #[test]
    fn normalizes_dots_and_slashes() {
        assert_eq!(n("/").unwrap(), "/");
        assert_eq!(n("//a///b/").unwrap(), "/a/b");
        assert_eq!(n("/a/./b/../c").unwrap(), "/a/c");
        assert_eq!(n("/../..").unwrap(), "/");
        assert_eq!(n("/a/..").unwrap(), "/");
    }
    #[test]
    fn rejects_relative_empty_control_and_long() {
        assert_eq!(n(""), Err(VfsError::InvalidArgument));
        assert_eq!(n("a/b"), Err(VfsError::InvalidArgument));
        assert_eq!(n("/a\nb"), Err(VfsError::InvalidArgument));
        let long = std::format!("/{}", "x".repeat(NAME_MAX + 1));
        assert_eq!(n(&long), Err(VfsError::NameTooLong));
        let deep = "/abcdefghij".repeat(30);
        assert_eq!(n(&deep), Err(VfsError::NameTooLong));
    }
    #[test]
    fn split_and_prefix() {
        let p = PathBuf::normalize("/a/b/c").unwrap();
        let (parent, name) = p.split_parent().unwrap();
        assert_eq!((parent.as_str(), name), ("/a/b", "c"));
        let top = PathBuf::normalize("/x").unwrap();
        assert_eq!(top.split_parent().unwrap().0.as_str(), "/");
        assert!(PathBuf::root().split_parent().is_err());
        let tmp = PathBuf::normalize("/tmp").unwrap();
        assert_eq!(PathBuf::normalize("/tmp/f").unwrap().strip_prefix(&tmp), Some("f"));
        assert_eq!(PathBuf::normalize("/tmp").unwrap().strip_prefix(&tmp), Some(""));
        assert_eq!(PathBuf::normalize("/tmpx").unwrap().strip_prefix(&tmp), None);
        assert_eq!(PathBuf::normalize("/a/b").unwrap().strip_prefix(&PathBuf::root()), Some("a/b"));
    }
}
