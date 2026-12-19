//! Tarefas de USB em segundo plano (corrotinas, ver `corocore`).
//!
//! Antes, cada leitura de pendrive rodava dentro do laço da tela e, quando o pendrive demorava a responder, a tela inteira parava
//! (os logs mostravam travadas de 8 s). Agora o trabalho que mexe no USB roda numa corrotina: quando o driver chega num ponto de
//! espera (`pause`), o controle volta ao laço da tela, que desenha/lê o toque/toca o som e retoma a tarefa no quadro seguinte.
//! Só **uma** tarefa por vez, e enquanto ela existe o laço principal **não pode tocar** em `Usb` (nem no `Scanner`): quem inicia a tarefa
//! passa ponteiros brutos e só volta a usar os objetos depois que `poll` devolveu o resultado.
use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};
use core::cell::RefCell;
use core::sync::atomic::{AtomicU64, Ordering};
use corocore::Coro;
use fer_core::shell::{FsEntry, MusicTrack, PhotoData, PhotoReq};
use fer_rt::sys;

/// Fatia de CPU que o USB pode usar seguida antes de devolver a tela (uma espera de 0 ms só cede depois disso).
const SLICE_MS: u64 = 6;
static RESUMED_AT: AtomicU64 = AtomicU64::new(0);

/// Ponto de espera do driver USB: dentro de uma tarefa cede a vez à tela; fora dela dorme de verdade.
/// C27: esperando a resposta de um serviço. Dentro de uma tarefa, cede a vez (a tela anda); fora, dorme na volta da
/// interface: a resposta a acorda na hora (antes, olhava a fila a cada 1 ms).
pub fn pause_reply() {
    if corocore::inside() { pause(1); } else { crate::ipc::wait(2_000, false); }
}

pub fn pause(ms: u32) {
    if !corocore::inside() { sys::sleep_ms(ms as u64); return; }
    let now = sys::time_ms();
    if ms == 0 {
        if now.saturating_sub(RESUMED_AT.load(Ordering::Relaxed)) < SLICE_MS { sys::sleep_ms(0); return; }
        corocore::suspend();
        return;
    }
    let end = now + ms as u64;
    loop {
        corocore::suspend();
        if sys::time_ms() >= end { break; }
    }
}

#[derive(Clone, Copy)]
pub struct Ptr<T>(pub *mut T);

pub enum Tag { Start, Update, List { tab: u32, path: String }, Tags { path: String }, Photo { rq: PhotoReq }, Thumb { path: String, size: u64 }, Scan, Load { path: String }, Eject { name: String },
    /// C3.185: pedido de pendrive do Arquivos em processo proprio (`seq` da caixa; `open` = abre um arquivo).
    FilesFs { seq: u32, open: bool, host: u8, gen: u32 } }
pub enum Out { Unit, Text(String), Bool(bool), List(Result<Vec<FsEntry>, i64>), Tags(Option<MusicTrack>), Photo(Result<PhotoData, String>), Thumb(Option<(u32, u32, Vec<u32>)>), Chunk(crate::media::Chunk), Eject(Result<String, String>),
    /// C3.185: resultado (>= 0 ou -errno) e os dados da resposta.
    FilesFs(i64, Vec<u8>) }

struct Running { co: Box<Coro>, out: Rc<RefCell<Option<Out>>>, tag: Option<Tag>, t0: u64, slices: u32 }
pub struct Jobs { run: Option<Running> }

impl Jobs {
    pub fn new() -> Jobs { Jobs { run: None } }
    pub fn busy(&self) -> bool { self.run.is_some() }
    /// A tarefa em andamento é decodificação de imagem (CPU), cujas fatias longas não são culpa do driver USB.
    pub fn cpu_bound(&self) -> bool { matches!(self.run.as_ref().and_then(|r| r.tag.as_ref()), Some(Tag::Photo { .. }) | Some(Tag::Thumb { .. })) }
    pub fn start(&mut self, tag: Tag, f: impl FnOnce() -> Out + 'static) {
        debug_assert!(self.run.is_none());
        let out = Rc::new(RefCell::new(None));
        let o = out.clone();
        let co = Coro::new(move || { let r = f(); *o.borrow_mut() = Some(r); });
        self.run = Some(Running { co, out, tag: Some(tag), t0: sys::time_ms(), slices: 0 });
    }
    /// Roda uma fatia da tarefa. Devolve o resultado quando ela termina (com quantos ms e quantas fatias levou).
    pub fn poll(&mut self) -> Option<(Tag, Out, u64, u32)> {
        let r = self.run.as_mut()?;
        RESUMED_AT.store(sys::time_ms(), Ordering::Relaxed);
        r.slices += 1;
        if !r.co.resume() { return None; }
        let mut r = self.run.take()?;
        if r.co.overflowed() { fer_rt::println!("[jobs] ERRO: a pilha da tarefa de USB estourou"); }
        let out = r.out.borrow_mut().take().unwrap_or(Out::Unit);
        Some((r.tag.take()?, out, sys::time_ms().saturating_sub(r.t0), r.slices))
    }
}
