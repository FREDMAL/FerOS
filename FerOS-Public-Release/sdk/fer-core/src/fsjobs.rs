//! Operações de arquivo em segundo plano: **copiar, mover e excluir** (arquivos e pastas, com recursão).
//!
//! O núcleo é puro: o sistema operacional entra pelo trait [`Vfs`] (o laço principal da GUI o implementa com as syscalls;
//! os testes usam um sistema de arquivos em memória). O trabalho é feito em fatias (`step` com um orçamento de bytes) para
//! a interface nunca travar enquanto copia.
//!
//! Regras de segurança, todas testadas:
//! - **nunca sobrescreve**: se o nome já existe no destino, cria `nome-copia`, `nome-copia-2`…;
//! - **mover = copiar tudo + só então apagar a origem**; se qualquer arquivo falhar, a origem fica intacta;
//! - uma cópia que falha no meio apaga o arquivo parcial;
//! - não deixa copiar/mover uma pasta para dentro dela mesma;
//! - nomes são ajustados ao que o sistema de arquivos aceita (sem espaços, sem acentos, tamanho máximo).
use alloc::{format, string::String, vec::Vec};

/// Uma entrada de diretório.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

pub const ENOENT: i64 = 2;
pub const EEXIST: i64 = 17;
pub const EINVAL: i64 = 22;
pub const EFBIG: i64 = 27;
pub const ENOSPC: i64 = 28;
pub const ENOTEMPTY: i64 = 39;

/// O que o sistema operacional precisa oferecer. Erros são `errno` positivos.
pub trait Vfs {
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, i64>;
    /// `(é pasta, tamanho)`; `Err(ENOENT)` se não existe.
    fn stat(&mut self, path: &str) -> Result<(bool, u64), i64>;
    fn open_read(&mut self, path: &str) -> Result<u64, i64>;
    /// Cria o arquivo (ou zera, se já existir).
    fn open_write(&mut self, path: &str) -> Result<u64, i64>;
    fn read(&mut self, h: u64, buf: &mut [u8]) -> Result<usize, i64>;
    fn write(&mut self, h: u64, buf: &[u8]) -> Result<usize, i64>;
    fn close(&mut self, h: u64);
    fn mkdir(&mut self, path: &str) -> Result<(), i64>;
    fn unlink(&mut self, path: &str) -> Result<(), i64>;
    fn rmdir(&mut self, path: &str) -> Result<(), i64>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Copy,
    Move,
    Delete,
    /// Cria a pasta `srcs[0]` (caminho completo).
    NewDir,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Debug)]
enum Task {
    Mkdir(String),
    File { src: String, dst: String, size: u64 },
    Remove { path: String, dir: bool },
}

struct Cur {
    rd: u64,
    wr: u64,
    dst: String,
    left: u64,
    buf: Vec<u8>,
}

pub struct Job {
    pub kind: Kind,
    srcs: Vec<String>,
    dest: String,
    planned: bool,
    /// Tarefas em ordem de execução (a próxima é a da frente; guardadas invertidas para `pop`).
    todo: Vec<Task>,
    cur: Option<Cur>,
    pub files_done: u32,
    pub files_total: u32,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// Primeira falha: (caminho, errno).
    pub failed: Option<(String, i64)>,
    /// Quantos itens de nível superior foram tratados (para a mensagem final).
    pub items: u32,
    pub skipped: u32,
    done: bool,
}

pub fn join(dir: &str, name: &str) -> String {
    if dir == "/" { format!("/{}", name) } else { format!("{}/{}", dir, name) }
}
pub fn parent(path: &str) -> String {
    match path.rfind('/') { Some(0) | None => "/".into(), Some(i) => path[..i].into() }
}
pub fn base(path: &str) -> &str { path.rsplit('/').next().unwrap_or(path) }

/// Unidade de um caminho: cada pendrive montado em `/usb/<nome>` é uma unidade; todo o resto é o disco do sistema (`/`).
/// Mover dentro da mesma unidade move; entre unidades, copia.
pub fn volume(path: &str) -> String {
    let mut it = path.trim_start_matches('/').split('/');
    match (it.next(), it.next()) {
        (Some("usb"), Some(n)) if !n.is_empty() => format!("/usb/{}", n),
        _ => "/".into(),
    }
}

/// Maior nome que o sistema de arquivos aceita (o kernel limita a ~56 bytes; deixo folga para o sufixo `-copia-NN`).
pub const NAME_BUDGET: usize = 44;

/// Ajusta um nome ao que o sistema de arquivos do Fer aceita: só bytes ASCII visíveis (0x21..0x7E), sem `/`; espaços
/// viram `_`, letras acentuadas perdem o acento, o resto vira `_`; se passar de `NAME_BUDGET`, corta o miolo e guarda a extensão.
pub fn sanitize(name: &str) -> String {
    let mut s = String::new();
    for ch in name.chars() {
        let c = match ch {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a', 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'A',
            'é' | 'è' | 'ê' | 'ë' => 'e', 'É' | 'È' | 'Ê' | 'Ë' => 'E',
            'í' | 'ì' | 'î' | 'ï' => 'i', 'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o', 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'O',
            'ú' | 'ù' | 'û' | 'ü' => 'u', 'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
            'ç' => 'c', 'Ç' => 'C', 'ñ' => 'n', 'Ñ' => 'N',
            c if c == '/' || c == '\\' => '_',
            c if (c as u32) > 0x20 && (c as u32) < 0x7f => c,
            _ => '_',
        };
        s.push(c);
    }
    let s = s.trim_matches('.').to_string_nonempty();
    if s.len() <= NAME_BUDGET { return s; }
    // mantém a extensão (até 8 bytes) e corta o miolo
    let (stem, ext) = match s.rfind('.') { Some(i) if s.len() - i <= 9 && i > 0 => (&s[..i], &s[i..]), _ => (&s[..], "") };
    let keep = NAME_BUDGET.saturating_sub(ext.len()).max(1);
    format!("{}{}", &stem[..keep.min(stem.len())], ext)
}

trait NonEmpty { fn to_string_nonempty(&self) -> String; }
impl NonEmpty for str {
    fn to_string_nonempty(&self) -> String { if self.is_empty() { "_".into() } else { self.into() } }
}

/// `nome` → `nome-copia` → `nome-copia-2`… (a extensão fica no fim) até achar um nome livre em `dir`.
pub fn unique_name<V: Vfs>(v: &mut V, dir: &str, name: &str) -> String {
    let name = sanitize(name);
    if v.stat(&join(dir, &name)).is_err() { return name; }
    let (stem, ext) = match name.rfind('.') { Some(i) if i > 0 && name.len() - i <= 9 => (&name[..i], &name[i..]), _ => (&name[..], "") };
    let mut k = 1u32;
    loop {
        let suffix = if k == 1 { "-copia".into() } else { format!("-copia-{}", k) };
        let room = NAME_BUDGET.saturating_sub(ext.len() + suffix.len()).max(1);
        let cand = format!("{}{}{}", &stem[..room.min(stem.len())], suffix, ext);
        if v.stat(&join(dir, &cand)).is_err() { return cand; }
        k += 1;
        if k > 9999 { return cand; }
    }
}

/// Texto curto em português para um `errno`.
pub fn errno_text(e: i64) -> String {
    match e {
        ENOENT => "não encontrado".into(),
        EEXIST => "já existe".into(),
        EINVAL => "operação inválida (ex.: pasta para dentro dela mesma)".into(),
        EFBIG => "arquivo grande demais para esta unidade".into(),
        ENOSPC => "sem espaço".into(),
        ENOTEMPTY => "pasta não está vazia".into(),
        13 => "sem permissão".into(),
        21 => "é uma pasta".into(),
        20 => "não é uma pasta".into(),
        e => format!("erro {}", e),
    }
}

impl Job {
    pub fn new(kind: Kind, srcs: Vec<String>, dest: &str) -> Job {
        Job { kind, srcs, dest: dest.into(), planned: false, todo: Vec::new(), cur: None, files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0, failed: None, items: 0, skipped: 0, done: false }
    }

    /// Porcentagem concluída (0..=100) pelos bytes; sem bytes, pelos arquivos.
    pub fn percent(&self) -> u32 {
        if self.bytes_total > 0 { (self.bytes_done.min(self.bytes_total) * 100 / self.bytes_total) as u32 }
        else if self.files_total > 0 { self.files_done * 100 / self.files_total }
        else { 0 }
    }

    fn fail<V: Vfs>(&mut self, v: &mut V, path: &str, e: i64) -> Status {
        if let Some(c) = self.cur.take() {
            v.close(c.rd);
            v.close(c.wr);
            let _ = v.unlink(&c.dst); // não deixa arquivo pela metade
        }
        self.todo.clear();
        self.failed = Some((path.into(), e));
        self.done = true;
        Status::Failed
    }

    /// Expande uma origem (arquivo ou pasta) em tarefas de cópia para dentro de `dst_dir`, com o nome final `final_name`.
    fn plan_copy<V: Vfs>(&mut self, v: &mut V, src: &str, dst_dir: &str, final_name: &str, out: &mut Vec<Task>) -> Result<(), i64> {
        let (dir, size) = v.stat(src)?;
        let dst = join(dst_dir, final_name);
        if !dir {
            out.push(Task::File { src: src.into(), dst, size });
            self.files_total += 1;
            self.bytes_total += size;
            return Ok(());
        }
        out.push(Task::Mkdir(dst.clone()));
        let mut kids = v.list(src)?;
        kids.retain(|e| e.name != "." && e.name != "..");
        for k in kids {
            let s = join(src, &k.name);
            let n = sanitize(&k.name);
            // dentro de uma pasta recém-criada não há colisão; se dois nomes viram o mesmo depois de ajustar, desambigua
            let mut name = n.clone();
            let mut i = 2;
            while out.iter().any(|t| matches!(t, Task::File { dst: d, .. } | Task::Mkdir(d) if *d == join(&dst, &name))) {
                name = format!("{}-{}", n, i);
                i += 1;
            }
            self.plan_copy(v, &s, &dst, &name, out)?;
        }
        Ok(())
    }

    /// Tarefas para apagar `path` (filhos antes da pasta).
    fn plan_remove<V: Vfs>(&mut self, v: &mut V, path: &str, out: &mut Vec<Task>) -> Result<(), i64> {
        let (dir, _) = v.stat(path)?;
        if dir {
            let mut kids = v.list(path)?;
            kids.retain(|e| e.name != "." && e.name != "..");
            for k in kids { self.plan_remove(v, &join(path, &k.name), out)?; }
        }
        out.push(Task::Remove { path: path.into(), dir });
        Ok(())
    }

    fn plan<V: Vfs>(&mut self, v: &mut V) -> Result<(), (String, i64)> {
        let mut tasks: Vec<Task> = Vec::new();
        let mut removals: Vec<Task> = Vec::new();
        let srcs = self.srcs.clone();
        for src in &srcs {
            let name = base(src);
            if self.kind == Kind::NewDir {
                tasks.push(Task::Mkdir(src.clone()));
                self.items += 1;
                continue;
            }
            if self.kind == Kind::Delete {
                self.plan_remove(v, src, &mut tasks).map_err(|e| (src.clone(), e))?;
                self.items += 1;
                continue;
            }
            // pasta para dentro dela mesma
            let (is_dir, _) = v.stat(src).map_err(|e| (src.clone(), e))?;
            if is_dir && (self.dest == *src || self.dest.starts_with(&format!("{}/", src))) { return Err((src.clone(), EINVAL)); }
            // mover para a pasta onde já está: nada a fazer
            if self.kind == Kind::Move && parent(src) == self.dest { self.skipped += 1; continue; }
            let final_name = unique_name(v, &self.dest, name);
            // o nome já é único no destino; entre as origens deste lote também precisa ser
            let mut final_name = final_name;
            let mut i = 2;
            while tasks.iter().any(|t| matches!(t, Task::File { dst: d, .. } | Task::Mkdir(d) if *d == join(&self.dest, &final_name))) {
                final_name = format!("{}-{}", sanitize(name), i);
                i += 1;
            }
            self.plan_copy(v, src, &self.dest.clone(), &final_name, &mut tasks).map_err(|e| (src.clone(), e))?;
            self.items += 1;
            if self.kind == Kind::Move { self.plan_remove(v, src, &mut removals).map_err(|e| (src.clone(), e))?; }
        }
        // apagar a origem só depois de copiar tudo (mover)
        tasks.extend(removals);
        tasks.reverse();
        self.todo = tasks;
        if self.kind == Kind::Delete { self.files_total = self.todo.iter().filter(|t| matches!(t, Task::Remove { dir: false, .. })).count() as u32; }
        Ok(())
    }

    /// Faz um pouco de trabalho (até ~`budget` bytes copiados) e devolve se ainda falta.
    pub fn step<V: Vfs>(&mut self, v: &mut V, budget: usize) -> Status {
        if self.done { return if self.failed.is_some() { Status::Failed } else { Status::Done }; }
        if !self.planned {
            self.planned = true;
            if let Err((p, e)) = self.plan(v) { return self.fail(v, &p, e); }
        }
        let mut left = budget.max(1);
        while left > 0 {
            if let Some(mut c) = self.cur.take() {
                let want = (c.left as usize).min(c.buf.len()).min(left.max(4096));
                let n = match v.read(c.rd, &mut c.buf[..want]) { Ok(n) => n, Err(e) => { let d = c.dst.clone(); self.cur = Some(c); return self.fail(v, &d, e); } };
                if n == 0 {
                    // fim do arquivo (o tamanho listado pode ter mudado): fecha
                    v.close(c.rd);
                    v.close(c.wr);
                    self.files_done += 1;
                    continue;
                }
                let mut off = 0;
                while off < n {
                    match v.write(c.wr, &c.buf[off..n]) {
                        Ok(0) => { let d = c.dst.clone(); self.cur = Some(c); return self.fail(v, &d, ENOSPC); }
                        Ok(w) => off += w,
                        Err(e) => { let d = c.dst.clone(); self.cur = Some(c); return self.fail(v, &d, e); }
                    }
                }
                c.left = c.left.saturating_sub(n as u64);
                self.bytes_done += n as u64;
                left = left.saturating_sub(n);
                if c.left == 0 {
                    v.close(c.rd);
                    v.close(c.wr);
                    self.files_done += 1;
                } else {
                    self.cur = Some(c);
                }
                continue;
            }
            let Some(t) = self.todo.pop() else {
                self.done = true;
                return if self.failed.is_some() { Status::Failed } else { Status::Done };
            };
            left = left.saturating_sub(512); // tarefas pequenas também custam
            match t {
                Task::Mkdir(p) => match v.mkdir(&p) { Ok(()) | Err(EEXIST) => {} Err(e) => return self.fail(v, &p, e) },
                Task::File { src, dst, size } => {
                    let rd = match v.open_read(&src) { Ok(h) => h, Err(e) => return self.fail(v, &src, e) };
                    let wr = match v.open_write(&dst) { Ok(h) => h, Err(e) => { v.close(rd); return self.fail(v, &dst, e); } };
                    if size == 0 {
                        v.close(rd);
                        v.close(wr);
                        self.files_done += 1;
                    } else {
                        self.cur = Some(Cur { rd, wr, dst, left: size, buf: alloc::vec![0u8; 16 * 1024] });
                    }
                }
                Task::Remove { path, dir } => {
                    let r = if dir { v.rmdir(&path) } else { v.unlink(&path) };
                    match r { Ok(()) | Err(ENOENT) => { if !dir && self.kind == Kind::Delete { self.files_done += 1; } } Err(e) => return self.fail(v, &path, e) }
                }
            }
        }
        Status::Running
    }

    /// Mensagem final para o aviso da tela.
    pub fn summary(&self) -> String {
        let n = self.items;
        let itens = |n: u32| if n == 1 { "1 item".into() } else { format!("{} itens", n) };
        if let Some((p, e)) = &self.failed {
            let verbo = match self.kind { Kind::Copy => "copiar", Kind::Move => "mover", Kind::Delete => "excluir", Kind::NewDir => "criar a pasta" };
            return format!("Não consegui {} {}: {}", verbo, base(p), errno_text(*e));
        }
        if n == 0 && self.skipped > 0 { return "Já está nesta pasta".into(); }
        match self.kind {
            Kind::Copy => format!("Copiado: {}", itens(n)),
            Kind::Move => format!("Movido: {}", itens(n)),
            Kind::Delete => format!("Excluído: {}", itens(n)),
            Kind::NewDir => "Pasta criada".into(),
        }
    }
}

#[cfg(test)]
pub mod mem {
    //! Sistema de arquivos em memória para os testes (com os mesmos limites do RamFs do kernel, ajustáveis).
    use super::*;
    use alloc::collections::BTreeMap;
    use alloc::string::ToString;

    #[derive(Clone, Debug)]
    pub enum Node { Dir, File(Vec<u8>) }

    pub struct MemVfs {
        pub nodes: BTreeMap<String, Node>,
        pub file_max: usize,
        pub node_max: usize,
        next: u64,
        handles: BTreeMap<u64, (String, usize, bool)>,
        pub reads_chunk_max: usize,
    }
    impl MemVfs {
        pub fn new() -> MemVfs {
            let mut nodes = BTreeMap::new();
            nodes.insert("/".into(), Node::Dir);
            MemVfs { nodes, file_max: usize::MAX, node_max: usize::MAX, next: 1, handles: BTreeMap::new(), reads_chunk_max: usize::MAX }
        }
        pub fn dir(&mut self, p: &str) { self.nodes.insert(p.into(), Node::Dir); }
        pub fn file(&mut self, p: &str, data: &[u8]) { self.nodes.insert(p.into(), Node::File(data.to_vec())); }
        pub fn get(&self, p: &str) -> Option<&Vec<u8>> { match self.nodes.get(p) { Some(Node::File(d)) => Some(d), _ => None } }
        pub fn open_handles(&self) -> usize { self.handles.len() }
    }
    impl Vfs for MemVfs {
        fn list(&mut self, path: &str) -> Result<Vec<Entry>, i64> {
            match self.nodes.get(path) { Some(Node::Dir) => {} Some(_) => return Err(20), None => return Err(ENOENT) }
            let pre = if path == "/" { "/".to_string() } else { format!("{}/", path) };
            Ok(self.nodes.iter().filter(|(k, _)| k.starts_with(&pre) && k.len() > pre.len() && !k[pre.len()..].contains('/'))
                .map(|(k, n)| Entry { name: k[pre.len()..].into(), dir: matches!(n, Node::Dir), size: if let Node::File(d) = n { d.len() as u64 } else { 0 } }).collect())
        }
        fn stat(&mut self, path: &str) -> Result<(bool, u64), i64> {
            match self.nodes.get(path) { Some(Node::Dir) => Ok((true, 0)), Some(Node::File(d)) => Ok((false, d.len() as u64)), None => Err(ENOENT) }
        }
        fn open_read(&mut self, path: &str) -> Result<u64, i64> {
            match self.nodes.get(path) { Some(Node::File(_)) => {} Some(_) => return Err(21), None => return Err(ENOENT) }
            let h = self.next; self.next += 1; self.handles.insert(h, (path.into(), 0, false)); Ok(h)
        }
        fn open_write(&mut self, path: &str) -> Result<u64, i64> {
            if !self.nodes.contains_key(path) && self.nodes.len() >= self.node_max { return Err(ENOSPC); }
            if !self.nodes.contains_key(&parent(path)) { return Err(ENOENT); }
            self.nodes.insert(path.into(), Node::File(Vec::new()));
            let h = self.next; self.next += 1; self.handles.insert(h, (path.into(), 0, true)); Ok(h)
        }
        fn read(&mut self, h: u64, buf: &mut [u8]) -> Result<usize, i64> {
            let (p, off, _) = self.handles.get(&h).cloned().ok_or(9i64)?;
            let Some(Node::File(d)) = self.nodes.get(&p) else { return Err(ENOENT) };
            let n = buf.len().min(d.len() - off).min(self.reads_chunk_max);
            buf[..n].copy_from_slice(&d[off..off + n]);
            self.handles.get_mut(&h).unwrap().1 += n;
            Ok(n)
        }
        fn write(&mut self, h: u64, buf: &[u8]) -> Result<usize, i64> {
            let (p, off, w) = self.handles.get(&h).cloned().ok_or(9i64)?;
            if !w { return Err(9); }
            let Some(Node::File(d)) = self.nodes.get_mut(&p) else { return Err(ENOENT) };
            if off + buf.len() > self.file_max { return Err(EFBIG); }
            d.extend_from_slice(buf);
            self.handles.get_mut(&h).unwrap().1 += buf.len();
            Ok(buf.len())
        }
        fn close(&mut self, h: u64) { self.handles.remove(&h); }
        fn mkdir(&mut self, path: &str) -> Result<(), i64> {
            if self.nodes.contains_key(path) { return Err(EEXIST); }
            if self.nodes.len() >= self.node_max { return Err(ENOSPC); }
            if !self.nodes.contains_key(&parent(path)) { return Err(ENOENT); }
            self.nodes.insert(path.into(), Node::Dir); Ok(())
        }
        fn unlink(&mut self, path: &str) -> Result<(), i64> {
            match self.nodes.get(path) { Some(Node::File(_)) => { self.nodes.remove(path); Ok(()) } Some(_) => Err(21), None => Err(ENOENT) }
        }
        fn rmdir(&mut self, path: &str) -> Result<(), i64> {
            if self.list(path)?.len() > 0 { return Err(ENOTEMPTY); }
            self.nodes.remove(path); Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mem::*;
    use super::*;

    fn run(j: &mut Job, v: &mut MemVfs, budget: usize) -> (Status, u32) {
        let mut steps = 0;
        loop {
            steps += 1;
            match j.step(v, budget) { Status::Running if steps < 100_000 => {} s => return (s, steps) }
        }
    }
    fn pattern(n: usize) -> Vec<u8> { (0..n).map(|i| (i * 31 % 251) as u8).collect() }

    #[test]
    fn copies_a_file_byte_for_byte_and_keeps_the_original() {
        let mut v = MemVfs::new();
        v.dir("/usb"); v.dir("/imagens");
        v.file("/usb/foto.jpg", &pattern(100_000));
        let mut j = Job::new(Kind::Copy, alloc::vec!["/usb/foto.jpg".into()], "/imagens");
        assert_eq!(run(&mut j, &mut v, 32 * 1024).0, Status::Done);
        assert_eq!(v.get("/imagens/foto.jpg"), Some(&pattern(100_000)));
        assert!(v.get("/usb/foto.jpg").is_some(), "copiar nao apaga a origem");
        assert_eq!(j.percent(), 100);
        assert_eq!(j.summary(), "Copiado: 1 item");
        assert_eq!(v.open_handles(), 0, "nada de descritor vazando");
    }

    #[test]
    fn work_is_sliced_by_the_budget_so_the_ui_never_blocks() {
        let mut v = MemVfs::new();
        v.dir("/a"); v.dir("/b");
        v.file("/a/x.bin", &pattern(200_000));
        let mut j = Job::new(Kind::Copy, alloc::vec!["/a/x.bin".into()], "/b");
        let (s, steps) = run(&mut j, &mut v, 16 * 1024);
        assert_eq!(s, Status::Done);
        assert!(steps >= 10, "200 KB com 16 KB por fatia sao varias fatias ({steps})");
        let mut j2 = Job::new(Kind::Copy, alloc::vec!["/a/x.bin".into()], "/b");
        j2.step(&mut v, 16 * 1024);
        assert!(j2.percent() > 0 && j2.percent() < 100, "progresso parcial visivel ({})", j2.percent());
    }

    #[test]
    fn copies_folders_recursively_with_empty_ones_too() {
        let mut v = MemVfs::new();
        v.dir("/usb"); v.dir("/usb/fotos"); v.dir("/usb/fotos/2024"); v.dir("/usb/fotos/vazia"); v.dir("/documentos");
        v.file("/usb/fotos/a.txt", b"aaa"); v.file("/usb/fotos/2024/b.txt", b"bbbb");
        let mut j = Job::new(Kind::Copy, alloc::vec!["/usb/fotos".into()], "/documentos");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Done);
        assert_eq!(v.get("/documentos/fotos/a.txt").map(|d| d.as_slice()), Some(&b"aaa"[..]));
        assert_eq!(v.get("/documentos/fotos/2024/b.txt").map(|d| d.as_slice()), Some(&b"bbbb"[..]));
        assert!(matches!(v.nodes.get("/documentos/fotos/vazia"), Some(Node::Dir)));
        assert_eq!((j.files_done, j.files_total), (2, 2));
    }

    #[test]
    fn never_overwrites_and_picks_a_free_name() {
        let mut v = MemVfs::new();
        v.dir("/a"); v.dir("/b");
        v.file("/a/foto.jpg", b"novo"); v.file("/b/foto.jpg", b"antigo"); v.file("/b/foto-copia.jpg", b"antigo2");
        let mut j = Job::new(Kind::Copy, alloc::vec!["/a/foto.jpg".into()], "/b");
        run(&mut j, &mut v, 1 << 20);
        assert_eq!(v.get("/b/foto.jpg").map(|d| d.as_slice()), Some(&b"antigo"[..]), "o existente continua");
        assert_eq!(v.get("/b/foto-copia.jpg").map(|d| d.as_slice()), Some(&b"antigo2"[..]));
        assert_eq!(v.get("/b/foto-copia-2.jpg").map(|d| d.as_slice()), Some(&b"novo"[..]));
    }

    #[test]
    fn copying_into_the_same_folder_makes_a_copy_not_an_overwrite() {
        let mut v = MemVfs::new();
        v.dir("/d"); v.file("/d/nota.txt", b"x");
        let mut j = Job::new(Kind::Copy, alloc::vec!["/d/nota.txt".into()], "/d");
        run(&mut j, &mut v, 1 << 20);
        assert_eq!(v.get("/d/nota-copia.txt").map(|d| d.as_slice()), Some(&b"x"[..]));
        assert_eq!(v.get("/d/nota.txt").map(|d| d.as_slice()), Some(&b"x"[..]));
    }

    #[test]
    fn move_copies_everything_first_and_then_removes_the_source() {
        let mut v = MemVfs::new();
        v.dir("/usb"); v.dir("/usb/p"); v.dir("/videos");
        v.file("/usb/p/v.bin", &pattern(50_000)); v.file("/usb/solto.txt", b"s");
        let mut j = Job::new(Kind::Move, alloc::vec!["/usb/p".into(), "/usb/solto.txt".into()], "/videos");
        assert_eq!(run(&mut j, &mut v, 8 * 1024).0, Status::Done);
        assert_eq!(v.get("/videos/p/v.bin"), Some(&pattern(50_000)));
        assert_eq!(v.get("/videos/solto.txt").map(|d| d.as_slice()), Some(&b"s"[..]));
        assert!(!v.nodes.contains_key("/usb/p") && !v.nodes.contains_key("/usb/p/v.bin") && !v.nodes.contains_key("/usb/solto.txt"));
        assert_eq!(j.summary(), "Movido: 2 itens");
    }

    #[test]
    fn a_failed_move_leaves_the_source_untouched_and_removes_the_partial_copy() {
        let mut v = MemVfs::new();
        v.dir("/a"); v.dir("/b");
        v.file("/a/pequeno.txt", b"ok"); v.file("/a/grande.bin", &pattern(40_000));
        v.file_max = 16 * 1024; // como o RamFs raiz do Surface Go
        let mut j = Job::new(Kind::Move, alloc::vec!["/a/pequeno.txt".into(), "/a/grande.bin".into()], "/b");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Failed);
        assert_eq!(j.failed.as_ref().map(|f| f.1), Some(EFBIG));
        assert!(v.get("/a/grande.bin").is_some() && v.get("/a/pequeno.txt").is_some(), "origem intacta");
        assert!(!v.nodes.contains_key("/b/grande.bin"), "sem arquivo parcial");
        assert_eq!(v.open_handles(), 0);
        assert!(j.summary().contains("grande.bin") && j.summary().contains("grande demais"), "{}", j.summary());
    }

    #[test]
    fn out_of_nodes_is_reported_as_no_space() {
        let mut v = MemVfs::new();
        v.dir("/a"); v.dir("/b");
        for i in 0..5 { v.file(&format!("/a/f{i}"), b"x"); }
        v.node_max = v.nodes.len() + 2;
        let mut j = Job::new(Kind::Copy, alloc::vec!["/a".into()], "/b");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Failed);
        assert_eq!(j.failed.as_ref().map(|f| f.1), Some(ENOSPC));
    }

    #[test]
    fn a_folder_cannot_go_into_itself_or_its_children() {
        let mut v = MemVfs::new();
        v.dir("/a"); v.dir("/a/b"); v.file("/a/x", b"1");
        for dest in ["/a", "/a/b"] {
            let mut j = Job::new(Kind::Copy, alloc::vec!["/a".into()], dest);
            assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Failed, "{dest}");
            assert_eq!(j.failed.as_ref().map(|f| f.1), Some(EINVAL));
        }
        assert!(v.nodes.contains_key("/a/x"));
        // "/ab" NAO e filho de "/a"
        v.dir("/ab");
        let mut j = Job::new(Kind::Copy, alloc::vec!["/a".into()], "/ab");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Done);
    }

    #[test]
    fn moving_into_the_folder_it_is_already_in_does_nothing() {
        let mut v = MemVfs::new();
        v.dir("/d"); v.file("/d/a.txt", b"a");
        let mut j = Job::new(Kind::Move, alloc::vec!["/d/a.txt".into()], "/d");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Done);
        assert_eq!(v.get("/d/a.txt").map(|d| d.as_slice()), Some(&b"a"[..]));
        assert_eq!(j.summary(), "Já está nesta pasta");
    }

    #[test]
    fn delete_removes_files_and_whole_folders_children_first() {
        let mut v = MemVfs::new();
        v.dir("/d"); v.dir("/d/s"); v.dir("/d/s/t"); v.file("/d/s/t/x", b"1"); v.file("/d/s/y", b"2"); v.file("/d/z", b"3"); v.file("/keep", b"k");
        let mut j = Job::new(Kind::Delete, alloc::vec!["/d".into()], "/");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Done);
        assert!(v.nodes.keys().all(|k| !k.starts_with("/d")), "{:?}", v.nodes.keys().collect::<Vec<_>>());
        assert!(v.get("/keep").is_some());
        assert_eq!(j.summary(), "Excluído: 1 item");
    }

    #[test]
    fn names_are_adjusted_to_what_the_kernel_accepts() {
        assert_eq!(sanitize("Minha Foto Ação.JPG"), "Minha_Foto_Acao.JPG");
        assert_eq!(sanitize("a/b\\c"), "a_b_c");
        assert_eq!(sanitize("  "), "__");
        assert_eq!(sanitize("..."), "_");
        let long = format!("{}.mp4", "x".repeat(100));
        let s = sanitize(&long);
        assert!(s.len() <= NAME_BUDGET && s.ends_with(".mp4"), "{s}");
        assert!(sanitize("日本語.txt").bytes().all(|b| (0x21..0x7f).contains(&b)));
    }

    #[test]
    fn copying_a_file_with_spaces_creates_a_valid_name() {
        let mut v = MemVfs::new();
        v.dir("/usb"); v.dir("/musicas");
        v.file("/usb/Minha Música 1.mp3", b"m");
        let mut j = Job::new(Kind::Copy, alloc::vec!["/usb/Minha Música 1.mp3".into()], "/musicas");
        run(&mut j, &mut v, 1 << 20);
        assert!(v.get("/musicas/Minha_Musica_1.mp3").is_some());
    }

    #[test]
    fn empty_files_and_short_reads_are_handled() {
        let mut v = MemVfs::new();
        v.dir("/a"); v.dir("/b");
        v.file("/a/vazio", b""); v.file("/a/x", &pattern(10_000));
        v.reads_chunk_max = 777; // leitura devolve menos do que pedido
        let mut j = Job::new(Kind::Copy, alloc::vec!["/a/vazio".into(), "/a/x".into()], "/b");
        assert_eq!(run(&mut j, &mut v, 4096).0, Status::Done);
        assert_eq!(v.get("/b/vazio").map(|d| d.len()), Some(0));
        assert_eq!(v.get("/b/x"), Some(&pattern(10_000)));
    }

    #[test]
    fn new_dir_creates_exactly_that_folder_and_reports_clashes() {
        let mut v = MemVfs::new();
        v.dir("/d");
        let mut j = Job::new(Kind::NewDir, alloc::vec!["/d/nova-pasta".into()], "/d");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Done);
        assert!(matches!(v.nodes.get("/d/nova-pasta"), Some(Node::Dir)));
        assert_eq!(j.summary(), "Pasta criada");
        let mut j = Job::new(Kind::NewDir, alloc::vec!["/sempai/x".into()], "/");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Failed);
    }

    #[test]
    fn volumes_are_the_usb_drives_and_the_system() {
        assert_eq!(volume("/imagens/a.jpg"), "/");
        assert_eq!(volume("/usb/PEN/fotos/a.jpg"), "/usb/PEN");
        assert_eq!(volume("/usb"), "/");
        assert_eq!(volume("/usb/PEN"), "/usb/PEN");
        assert_ne!(volume("/usb/A/x"), volume("/usb/B/x"));
        assert_eq!(volume("/usbx/y"), "/");
    }

    #[test]
    fn a_missing_source_fails_cleanly() {
        let mut v = MemVfs::new();
        v.dir("/b");
        let mut j = Job::new(Kind::Copy, alloc::vec!["/nao/existe".into()], "/b");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Failed);
        assert_eq!(j.failed.as_ref().map(|f| f.1), Some(ENOENT));
    }

    #[test]
    fn two_sources_with_the_same_name_in_one_batch_do_not_collide() {
        let mut v = MemVfs::new();
        v.dir("/a"); v.dir("/c"); v.dir("/b");
        v.file("/a/x.txt", b"1"); v.file("/c/x.txt", b"2");
        let mut j = Job::new(Kind::Copy, alloc::vec!["/a/x.txt".into(), "/c/x.txt".into()], "/b");
        assert_eq!(run(&mut j, &mut v, 1 << 20).0, Status::Done);
        let mut got: Vec<&Vec<u8>> = ["/b/x.txt", "/b/x.txt-2"].iter().filter_map(|p| v.get(p)).collect();
        got.sort();
        assert_eq!(got.len(), 2, "{:?}", v.nodes.keys().collect::<Vec<_>>());
    }
}
