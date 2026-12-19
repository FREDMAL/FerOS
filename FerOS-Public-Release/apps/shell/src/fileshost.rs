//! **Atendente do Arquivos em processo próprio** (C3.185). O processo `files-app` lê as pastas do sistema sozinho; os
//! pendrives são daqui (o driver USB mora na GUI). Ele escreve o pedido na caixa de correio do fim da superfície e manda
//! `FsCall(seq)`; aqui o pedido é **copiado antes de ser lido** (o processo pode mexer na caixa ao mesmo tempo),
//! conferido (`filesproto::read_request`: só caminhos `/usb/...`, sem `..`) e:
//! - a lista de pendrives, abrir um arquivo, as Configurações e o ⏏ são respondidos na hora;
//! - o resto (listar, ler, gravar, criar, apagar no pendrive) vira uma tarefa de USB, como as listagens do Arquivos de
//!   dentro: a tela não para se o pendrive demorar, e o supervisor de drivers conta o tempo.
//!
//! Só os arquivos que **este processo abriu** podem ser lidos, gravados ou fechados por ele (no máximo 16 abertos).
//! Quando o processo some, o que ficou aberto é fechado aqui.
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use fer_core::filesproto::{self as fp, Op};
use fer_core::fsjobs::Vfs;
use fer_rt::{println, sys};

const MAX_OPEN: usize = 16;

/// C3.187: quem a caixa de correio atende. O Arquivos pede abrir arquivos, Configurações e o ⏏; o Imagens e o Vídeos,
/// os pedidos de controle deles (`Op::Ctl`). Os de pendrive são iguais para todos.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Who { Files, Media(fer_core::shell::RemoteApp) }
impl Who {
    fn done(self, shell: &mut fer_core::shell::Shell, seq: u32) {
        match self { Who::Files => shell.files_fs_done(seq), Who::Media(a) => shell.remote_fs_done(a, seq) }
    }
    /// Numero da tarefa de USB (para a resposta voltar ao atendente certo).
    pub fn id(self) -> u8 { match self { Who::Files => 0, Who::Media(fer_core::shell::RemoteApp::Photos) => 1, Who::Media(fer_core::shell::RemoteApp::Videos) => 2 } }
}
const EMFILE: i64 = 24;

pub struct FilesHost {
    pending: VecDeque<u32>,
    /// Pedido de pendrive esperando a vez de virar tarefa de USB: `(seq, pedido, quanto cabe na resposta)`.
    pub ready: Option<(u32, Op, usize)>,
    handles: Vec<u64>,
    orphans: Vec<u64>,
    /// Muda a cada processo novo: resposta de tarefa de um processo que já morreu não vai para o seguinte.
    pub gen: u32,
    pub who: Who,
}

/// A caixa de correio do processo `pid`: o que vem depois das `largura` linhas do quadro.
fn mailbox(apps: &fer_rt::app::AppManager, pid: u32) -> Option<&'static mut [u8]> {
    let s = apps.surface_for_pid(pid)?;
    let (sw, sh) = (s.width as usize, s.height as usize);
    if sh <= sw { return None; }
    let (total, off) = (sw * sh * 4, sw * sw * 4);
    if total - off < fp::MIN { return None; }
    sys::app_surface_validate(pid, s.va, total).ok()?;
    // SEGURANCA: o kernel acabou de confirmar que `va` e uma superficie de `sw`x`sh` pixels deste filho, mapeada aqui;
    // a caixa sao os ultimos `total - off` bytes dela. O filho pode escrever ao mesmo tempo: quem le copia antes.
    Some(unsafe { core::slice::from_raw_parts_mut((s.va as *mut u8).add(off), total - off) })
}

/// Quadro novo de um app com caixa de correio: as `largura` primeiras linhas da superfície (o resto é a caixa).
pub fn frame(apps: &fer_rt::app::AppManager, shell: &mut fer_core::shell::Shell, pid: u32, f: (usize, usize, usize, usize, usize)) { frame_for(Who::Files, apps, shell, pid, f) }
pub fn frame_for(who: Who, apps: &fer_rt::app::AppManager, shell: &mut fer_core::shell::Shell, pid: u32, f: (usize, usize, usize, usize, usize)) {
    let (w, h, stride, y0, y1) = f;
    let Some(s) = apps.surface_for_pid(pid) else { return };
    let (sw, sh) = (s.width as usize, s.height as usize);
    if stride != sw || w > sw || h > sw || sh < sw { return; }
    if sys::app_surface_validate(pid, s.va, sw * sh * 4).is_err() { return; }
    // SEGURANCA: superficie de `sw`x`sh` pixels deste filho, confirmada pelo kernel; o quadro sao as `sw` primeiras linhas
    let src = unsafe { core::slice::from_raw_parts(s.va as *const u32, sw * sw) };
    match who { Who::Files => shell.files_frame(w, h, stride, y0, y1, src), Who::Media(a) => shell.remote_frame(a, w, h, stride, y0, y1, src) }
}

impl FilesHost {
    pub fn new() -> FilesHost { Self::for_app(Who::Files) }
    pub fn for_app(who: Who) -> FilesHost { FilesHost { pending: VecDeque::new(), ready: None, handles: Vec::new(), orphans: Vec::new(), gen: 1, who } }
    /// `FsCall(seq)` chegou.
    pub fn call(&mut self, seq: u32) { if self.pending.len() < 16 && !self.pending.contains(&seq) { self.pending.push_back(seq); } }
    /// O processo foi encerrado, morreu ou abriu de novo: esquece os pedidos e fecha (depois) o que ele deixou aberto.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.ready = None;
        self.orphans.append(&mut self.handles);
        self.gen = self.gen.wrapping_add(1);
    }
    /// Arquivos de pendrive abertos pelo processo (uma cópia em andamento).
    pub fn copying(&self) -> bool { !self.handles.is_empty() }
    /// Arquivos que ficaram abertos por um processo que sumiu (fechar quando nenhuma tarefa de USB rodar).
    pub fn take_orphans(&mut self) -> Vec<u64> { core::mem::take(&mut self.orphans) }

    /// Lê os pedidos anunciados. Os que não mexem no pendrive são respondidos já; o primeiro que mexe fica em
    /// `ready` até a GUI poder começar uma tarefa de USB.
    pub fn serve(&mut self, apps: &fer_rt::app::AppManager, shell: &mut fer_core::shell::Shell, pid: u32, usb_ok: bool, eject_pending: &mut Vec<String>) {
        while self.ready.is_none() {
            let Some(seq) = self.pending.pop_front() else { break };
            let Some(mb) = mailbox(apps, pid) else { println!("[arquivos] pedido {} sem caixa de correio valida", seq); continue };
            let mut hdr = [0u8; fp::HDR];
            hdr.copy_from_slice(&mb[..fp::HDR]);
            let n = fp::request_bytes(mb.len(), &hdr);
            let copy: Vec<u8> = mb[..n].into();
            let cap = fp::data_cap(mb.len());
            let who = self.who;
            let mut reply = |r: i64, d: &[u8], shell: &mut fer_core::shell::Shell| { fp::write_reply(mb, seq, r, d); who.done(shell, seq); };
            let op = match fp::read_request(&copy, seq) {
                Ok(op) => op,
                Err(e) => { println!("[arquivos] pedido {} recusado (erro {})", seq, e); reply(-e, &[], shell); continue; }
            };
            match op {
                // C3.187: pedidos de controle do Imagens e do Vídeos (o Arquivos não tem)
                Op::Ctl { code, a0, a1, data } => match who {
                    Who::Media(a) => { let (r, d) = shell.remote_ctl(a, code, a0, a1, &data); reply(r, &d, shell); }
                    Who::Files if code == fp::CTL_CLIP_TAKE => { let t = shell.files_take_clip(); reply(0, t.as_bytes(), shell); } // C27.5
                    Who::Files => reply(-fp::EINVAL, &[], shell),
                },
                Op::Open { .. } | Op::OpenSettings | Op::Eject(_) if who != Who::Files => reply(-fp::EINVAL, &[], shell),
                Op::Drives => { let names = shell.usb_drives().join("\n"); reply(0, names.as_bytes(), shell); }
                Op::Open { path, size, siblings } => { println!("[arquivos] abrir {}", path); shell.files_remote_open(&path, size, siblings); reply(0, &[], shell); }
                Op::OpenSettings => { shell.files_remote_settings(); reply(0, &[], shell); }
                Op::Eject(name) => {
                    if self.copying() { shell.eject_done(Err("há uma cópia de arquivos em andamento; espere terminar".into())); }
                    else if !eject_pending.contains(&name) { eject_pending.push(name); }
                    reply(0, &[], shell);
                }
                _ if !usb_ok => reply(-fp::EIO, &[], shell),
                Op::Read { h, .. } | Op::Write { h, .. } | Op::Close(h) if !self.handles.contains(&h) => reply(-fp::EBADF, &[], shell),
                Op::OpenRead(_) | Op::OpenWrite(_) if self.handles.len() >= MAX_OPEN => reply(-EMFILE, &[], shell),
                Op::Close(h) => { self.handles.retain(|x| *x != h); self.ready = Some((seq, op, cap)); }
                op => self.ready = Some((seq, op, cap)),
            }
        }
    }
    /// A tarefa de USB do pedido `seq` terminou.
    pub fn finish(&mut self, apps: &fer_rt::app::AppManager, shell: &mut fer_core::shell::Shell, pid: Option<u32>, gen: u32, seq: u32, open: bool, r: i64, d: &[u8]) {
        if gen != self.gen || pid.is_none() {
            // o processo que pediu já não existe: o arquivo que esta tarefa abriu fica para fechar
            if open && r >= 0 { self.orphans.push(r as u64); }
            return;
        }
        if open && r >= 0 { self.handles.push(r as u64); }
        if let Some(mb) = mailbox(apps, pid.unwrap()) { fp::write_reply(mb, seq, r, d); }
        self.who.done(shell, seq);
    }
}

/// Executa um pedido de pendrive (dentro da tarefa de USB).
pub fn run_usb(usb: &mut crate::usb::Usb, op: Op, cap: usize) -> (i64, Vec<u8>) {
    let mut v = crate::GuiVfs { usb };
    let neg = |e: i64| -(e.abs());
    match op {
        Op::List(p) => match crate::list_any(v.usb, &p) { Ok(es) => (0, fp::encode_list(&es, cap)), Err(e) => (neg(e), Vec::new()) },
        Op::Stat(p) => match v.stat(&p) { Ok((d, s)) => (0, fp::encode_stat(d, s)), Err(e) => (neg(e), Vec::new()) },
        Op::OpenRead(p) => match v.open_read(&p) { Ok(h) => (h as i64, Vec::new()), Err(e) => (neg(e), Vec::new()) },
        Op::OpenWrite(p) => match v.open_write(&p) { Ok(h) => (h as i64, Vec::new()), Err(e) => (neg(e), Vec::new()) },
        Op::Read { h, len } => {
            let mut b = alloc::vec![0u8; (len as usize).min(cap)];
            match v.read(h, &mut b) { Ok(n) => { b.truncate(n); (n as i64, b) } Err(e) => (neg(e), Vec::new()) }
        }
        Op::Write { h, data } => match v.write(h, &data) { Ok(n) => (n as i64, Vec::new()), Err(e) => (neg(e), Vec::new()) },
        Op::Close(h) => { v.close(h); (0, Vec::new()) }
        Op::Mkdir(p) => match v.mkdir(&p) { Ok(()) => (0, Vec::new()), Err(e) => (neg(e), Vec::new()) },
        Op::Unlink(p) => match v.unlink(&p) { Ok(()) => (0, Vec::new()), Err(e) => (neg(e), Vec::new()) },
        Op::Rmdir(p) => match v.rmdir(&p) { Ok(()) => (0, Vec::new()), Err(e) => (neg(e), Vec::new()) },
        // C3.187: leitura com deslocamento (o Vídeos lê o pendrive aos pedaços)
        Op::ReadAt { path, off, len } => {
            let mut b = alloc::vec![0u8; (len as usize).min(cap)];
            let mut got = 0;
            while got < b.len() {
                match v.usb.u_read_at(&path, off + got as u64, &mut b[got..]) { Ok(0) => break, Ok(n) => got += n, Err(e) => { if got == 0 { return (neg(e), Vec::new()); } break; } }
            }
            b.truncate(got);
            (got as i64, b)
        }
        _ => (-fp::EINVAL, Vec::new()),
    }
}
