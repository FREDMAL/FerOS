//! Processos: blob de usuário, `Spawn`/`Finished`, árvore de processos, catálogo de imagens Ring 3,
//! criação de filhos e threads, recolhimento, morte e reinício da GUI.

use super::*;

// ----------------------------------------------------------------- processos
pub(super) fn user_blob() -> &'static [u8] {
    let (s, e) = mm::user_blob_range();
    unsafe { core::slice::from_raw_parts(s as *const u8, (e - s) as usize) }
}

/// Como criar um processo do grupo. `entry` e o endereco (no kernel) de um simbolo do blob `user.S`.
#[derive(Clone, Copy)]
pub struct Spawn {
    pub name: &'static str,
    pub entry: usize,
    /// Endpoint IPC proprio (0 = nenhum; senao `1..32`, unico no grupo).
    pub ipc_id: u32,
    pub caps: u32,
    /// Destinos permitidos (bit n = endpoint n).
    pub send_mask: u32,
    /// `Some(bytes)`: programa em formato NXIMG1 (userland Rust); `None`: simbolo do blob `user.S`.
    pub image: Option<&'static [u8]>,
}

impl Spawn {
    /// Processo comum: so arquivos, sem IPC (privilegio minimo).
    pub const fn plain(name: &'static str, entry: usize) -> Self {
        Self { name, entry, ipc_id: 0, caps: CAP_FS, send_mask: 0, image: None }
    }
}

#[derive(Clone, Copy)]
pub struct Finished { pub pid: u32, pub name: &'static str, pub result: RunResult }
pub type GroupResult = [Option<Finished>; MAX_PROCS];

/// Libera tudo de um processo: descritores, endpoint IPC e espaco de enderecos.
pub(super) fn reap(slot: usize, result: RunResult) -> Finished {
    console_flush(slot);
    let mut p = unsafe { PROCS.get()[slot].take().expect("processo vivo") };
    // C3.130: o dono da interrupcao morreu: MSI desligada antes de o slot ser reaproveitado
    if let Some((bdf, pid)) = unsafe { *IRQ_BIND.get() } {
        if pid == p.pid {
            crate::arch::x86_64::msi::disable(&mut KernelDevices, bdf);
            unsafe { *IRQ_BIND.get() = None; }
            IRQ_WAITER.store(usize::MAX, Ordering::Release);
            kprintln!("[MSI] '{}' (pid {}) terminou: interrupcao de {:02x}:{:02x}.{} desligada ({} recebidas)", p.name, p.pid, bdf >> 8, (bdf >> 3) & 31, bdf & 7, IRQ_COUNT.load(Ordering::Relaxed));
        }
    }
    vfs().close_all(&mut p.fds); // descritores esquecidos abertos pelo processo
    if p.ipc_id != 0 { let _ = IPC.unregister(p.ipc_id); }
    // Bus-master ANTES de devolver os frames: um dispositivo ainda com DMA ligado escreveria em memoria alheia.
    for b in p.take_busmasters() { let _ = crate::platform::pci::set_busmaster(&mut KernelDevices, b, false); }
    // C22.8: e o IOMMU bloqueia os dispositivos dele (nenhum DMA atrasado alcança os frames devolvidos abaixo)
    super::iommu::process_died(p.pid, p.name);
    p.clear_irq_context();
    p.set_state(ProcState::Done(result));
    // C3.174: semaforos, portas, areas e fontes de tempo do team somem; quem esperava neles acorda com o erro
    kkit_slot_died(unsafe { GROUP.get() }, slot);
    kkit_team_died(p.pid, p.name);
    // C3.126: memoria compartilhada so volta quando o ULTIMO dono morre (as folhas DEVICE nao sao liberadas abaixo)
    let shm_freed = unsafe { SHM.get() }.release_pid(&mut KernelFrames, p.pid);
    if shm_freed > 0 { kprintln!("[SHM] '{}' (pid {}) era o ultimo dono: {} paginas devolvidas", p.name, p.pid, shm_freed); }
    destroy_user_space(&mut KernelFrames, p.root);
    Finished { pid: p.pid, name: p.name, result }
}

// ----------------------------------------------------------- arvore de processos
unsafe extern "C" {
    fn uprog_tree_mid();
    fn uprog_tree_leaf();
    fn uprog_tree_bomb();
}

/// Catalogo de programas que um pai pode lancar (por numero). So o que esta aqui existe para `spawn`.
pub(super) struct Prog { name: &'static str, entry: usize, image: Option<&'static [u8]> }
/// Numero do Fer (imagem NXIMG1 registrada por `set_gui_image`) no catalogo de `spawn`.
pub const PROG_FER: u32 = 16;
/// Imagem da GUI entregue pelo GRUB; so o Root Manager (que recebe CAP_FB/CAP_INPUT/CAP_POWER) a lanca.
pub(super) static GUI_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_gui_image(bytes: Option<&'static [u8]>) { unsafe { *GUI_IMAGE.get() = bytes; } }

/// C3.126: paginas compartilhadas entre processos e o pai (superficies do FerMedia).
pub(super) static SHM: Global<crate::ipc::shm::ShmTable> = Global::new(crate::ipc::shm::ShmTable::new());

/// C3.126: FerMedia Engine (imagem NXIMG1 do modulo `media`): decodificacao de video fora da GUI.
pub const PROG_MEDIA: u32 = 18;
pub(super) static MEDIA_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_media_image(bytes: Option<&'static [u8]>) { unsafe { *MEDIA_IMAGE.get() = bytes; } }

/// C3.184: navegador em processo proprio (imagem NXIMG1 do modulo `web`): paginas e JavaScript fora da interface.
pub const PROG_WEB: u32 = 19;
pub(super) static WEB_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_web_image(bytes: Option<&'static [u8]>) { unsafe { *WEB_IMAGE.get() = bytes; } }

/// C3.185: app Arquivos em processo proprio (imagem NXIMG1 do modulo `files`): pastas e copias fora da interface.
pub const PROG_FILES: u32 = 20;
pub(super) static FILES_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_files_image(bytes: Option<&'static [u8]>) { unsafe { *FILES_IMAGE.get() = bytes; } }

/// C3.186: diagnosticos do chip Wi-Fi em processo proprio (imagem NXIMG1 do modulo `wifidiag`), fora da interface.
pub const PROG_WIFIDIAG: u32 = 21;
pub(super) static WIFIDIAG_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_wifidiag_image(bytes: Option<&'static [u8]>) { unsafe { *WIFIDIAG_IMAGE.get() = bytes; } }

/// C3.187: app Imagens (modulo `photos`) e biblioteca do Videos (modulo `vids`) em processos proprios.
pub const PROG_PHOTOS: u32 = 22;
pub const PROG_VIDS: u32 = 23;
pub(super) static PHOTOS_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub(super) static VIDS_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_photos_image(bytes: Option<&'static [u8]>) { unsafe { *PHOTOS_IMAGE.get() = bytes; } }
pub fn set_vids_image(bytes: Option<&'static [u8]>) { unsafe { *VIDS_IMAGE.get() = bytes; } }

/// C21: bateria e botões físicos (motor AML) em processo próprio (módulo `acpi`), fora da interface.
pub const PROG_ACPI: u32 = 24;
pub(super) static ACPI_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_acpi_image(bytes: Option<&'static [u8]>) { unsafe { *ACPI_IMAGE.get() = bytes; } }

/// C22: drivers em processo próprio: USB (módulo `usb`), som (`audio`) e toque/sensores (`input`).
pub const PROG_USB: u32 = 25;
pub const PROG_AUDIO: u32 = 26;
pub const PROG_INPUT: u32 = 27;
pub(super) static USB_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub(super) static AUDIO_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub(super) static INPUT_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_usb_image(bytes: Option<&'static [u8]>) { unsafe { *USB_IMAGE.get() = bytes; } }
pub fn set_audio_image(bytes: Option<&'static [u8]>) { unsafe { *AUDIO_IMAGE.get() = bytes; } }
pub fn set_input_image(bytes: Option<&'static [u8]>) { unsafe { *INPUT_IMAGE.get() = bytes; } }
/// C22.8: compositor (display-svc, módulo `display`): dono da tela; a interface escreve direto quando não há janelas.
pub const PROG_DISPLAY: u32 = 28;
pub(super) static DISPLAY_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_display_image(bytes: Option<&'static [u8]>) { unsafe { *DISPLAY_IMAGE.get() = bytes; } }
/// C30: GRID8 (jogo de sinuca, módulo `grid8`): app `.fer` nativo que vem com o sistema.
pub const PROG_GRID8: u32 = 29;
pub(super) static GRID8_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_grid8_image(bytes: Option<&'static [u8]>) { unsafe { *GRID8_IMAGE.get() = bytes; } }

/// Numero do servico de rede (imagem NXIMG1 do modulo `net`). Quem o lanca precisa de SPAWN e delegar CAP_PCI|CAP_DMA.
pub const PROG_NET: u32 = 17;
pub(super) static NET_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);
pub fn set_net_image(bytes: Option<&'static [u8]>) { unsafe { *NET_IMAGE.get() = bytes; } }

pub(super) fn catalog(id: u32) -> Option<Prog> {
    match id {
        1 => Some(Prog { name: "tree_mid", entry: uprog_tree_mid as *const () as usize, image: None }),
        2 => Some(Prog { name: "tree_leaf", entry: uprog_tree_leaf as *const () as usize, image: None }),
        3 => Some(Prog { name: "tree_bomb", entry: uprog_tree_bomb as *const () as usize, image: None }),
        PROG_FER => unsafe { *GUI_IMAGE.get() }.map(|b| Prog { name: "fer", entry: 0, image: Some(b) }),
        PROG_NET => unsafe { *NET_IMAGE.get() }.map(|b| Prog { name: "net-svc", entry: 0, image: Some(b) }),
        PROG_MEDIA => unsafe { *MEDIA_IMAGE.get() }.map(|b| Prog { name: "media-svc", entry: 0, image: Some(b) }),
        PROG_WEB => unsafe { *WEB_IMAGE.get() }.map(|b| Prog { name: "web-app", entry: 0, image: Some(b) }),
        PROG_FILES => unsafe { *FILES_IMAGE.get() }.map(|b| Prog { name: "files-app", entry: 0, image: Some(b) }),
        PROG_WIFIDIAG => unsafe { *WIFIDIAG_IMAGE.get() }.map(|b| Prog { name: "wifi-diag", entry: 0, image: Some(b) }),
        PROG_PHOTOS => unsafe { *PHOTOS_IMAGE.get() }.map(|b| Prog { name: "photos-app", entry: 0, image: Some(b) }),
        PROG_VIDS => unsafe { *VIDS_IMAGE.get() }.map(|b| Prog { name: "vids-app", entry: 0, image: Some(b) }),
        PROG_ACPI => unsafe { *ACPI_IMAGE.get() }.map(|b| Prog { name: "acpi-svc", entry: 0, image: Some(b) }),
        PROG_USB => unsafe { *USB_IMAGE.get() }.map(|b| Prog { name: "usb-svc", entry: 0, image: Some(b) }),
        PROG_AUDIO => unsafe { *AUDIO_IMAGE.get() }.map(|b| Prog { name: "audio-svc", entry: 0, image: Some(b) }),
        PROG_INPUT => unsafe { *INPUT_IMAGE.get() }.map(|b| Prog { name: "input-svc", entry: 0, image: Some(b) }),
        PROG_DISPLAY => unsafe { *DISPLAY_IMAGE.get() }.map(|b| Prog { name: "display-svc", entry: 0, image: Some(b) }),
        PROG_GRID8 => unsafe { *GRID8_IMAGE.get() }.map(|b| Prog { name: "grid8", entry: 0, image: Some(b) }),
        _ => None,
    }
}

pub(super) fn snapshot() -> [Option<Node>; MAX_PROCS] {
    let procs = unsafe { PROCS.get() };
    let mut v = [None; MAX_PROCS];
    for (d, p) in v.iter_mut().zip(procs.iter()) {
        *d = p.as_ref().filter(|p| p.owner.is_none()).map(|p| Node { pid: p.pid, parent: p.parent, depth: p.depth, caps: p.caps, send_mask: p.send_mask, ipc_id: p.ipc_id });
    }
    v
}

/// Executa `spawn`/`cap_revoke` pedidos pelo processo do slot `slot`. As REGRAS estao em `tree.rs`.
pub(super) fn handle_tree(g: &mut Group, slot: usize, req: TreeReq) -> i64 {
    if let TreeReq::Thread { rip, rsp, arg } = req { return spawn_thread(&mut g.sched, slot, rip, rsp, arg); }
    let slot = owner_of(slot);
    match req {
        TreeReq::Thread { .. } => unreachable!(),
        TreeReq::Revoke { pid, caps } => {
            let caller = unsafe { PROCS.get()[slot].as_ref().expect("chamador vivo").pid };
            let mut nodes = snapshot();
            match tree::revoke(&mut nodes, caller, pid, caps) {
                Ok(n) => {
                    for (nd, p) in nodes.iter().zip(unsafe { PROCS.get() }.iter_mut()) {
                        if let (Some(nd), Some(p)) = (nd, p.as_mut()) { p.caps = nd.caps; }
                    }
                    kprintln!("[TREE] pid {} revogou caps {:#x} de pid {} e descendentes ({} afetados)", caller, caps, pid, n);
                    0
                }
                Err(e) => e,
            }
        }
        TreeReq::Spawn { prog, caps, mask } => spawn_child(&mut g.sched, slot, prog, caps, mask),
        TreeReq::SpawnImage { ptr, len, caps, mask } => spawn_child_user_image(&mut g.sched, slot, ptr, len, caps, mask),
        TreeReq::Status { pid } => {
            let caller = unsafe { PROCS.get()[slot].as_ref().expect("chamador vivo").pid };
            let nodes = snapshot();
            let alive = unsafe { PROCS.get() }.iter().any(|p| p.as_ref().is_some_and(|p| p.owner.is_none() && p.pid == pid && p.dying.is_none()));
            if alive && tree::is_ancestor(&nodes, caller, pid) { 0 } else { tree::ESRCH }
        }
        TreeReq::Terminate { pid, code } => {
            let caller = unsafe { PROCS.get()[slot].as_ref().expect("chamador vivo").pid };
            let nodes = snapshot();
            if !tree::is_ancestor(&nodes, caller, pid) { return tree::ESRCH; }
            let Some(target) = unsafe { PROCS.get() }.iter().position(|p| p.as_ref().is_some_and(|p| p.owner.is_none() && p.pid == pid && p.dying.is_none())) else { return tree::ESRCH };
            process_die(g, target, RunResult::Exited(code));
            kprintln!("[TREE] pid {} solicitou encerramento controlado do pid {} (codigo {})", caller, pid, code);
            0
        }
    }
}

pub(super) fn spawn_child(sched: &mut Sched, slot: usize, prog: u32, caps: u32, mask: u32) -> i64 {
    let Some(def) = catalog(prog) else { return tree::ENOENT };
    let parsed = match def.image {
        Some(b) => match image::parse(b) {
            Ok(i) => Some(ChildImage::Embedded(i)),
            Err(e) => { kprintln!("[TREE] imagem de '{}' ({} bytes) recusada: {:?}", def.name, b.len(), e); return tree::EINVAL }
        },
        None => None,
    };
    spawn_child_loaded(sched, slot, def.name, def.entry, parsed, caps, mask)
}

/// Fonte da imagem: catalogo embutido ou buffer no espaco de usuario do processo-pai.
pub(super) enum ChildImage<'a> {
    Embedded(image::Image<'a>),
    ParentBuffer { meta: image::ImageMeta, root: u64, ptr: u64 },
}

/// Valida o cabecalho no buffer do pai e cria um processo lendo cada pagina diretamente desse buffer.
pub(super) fn spawn_child_user_image(sched: &mut Sched, slot: usize, ptr: u64, len: u64, caps: u32, mask: u32) -> i64 {
    const MAX_FER_BYTES: u64 = 96 * 1024 * 1024 + 4096;
    if len < image::HEADER_SIZE as u64 || len > MAX_FER_BYTES { return tree::EINVAL; }
    let parent_root = match unsafe { PROCS.get()[slot].as_ref() } { Some(p) => p.root, None => return tree::ESRCH };
    let mut header = [0u8; image::HEADER_SIZE + image::MAX_SEGS * image::SEG_SIZE];
    let header_len;
    {
        // Mantenha o backend fisico nomeado durante todo o emprestimo de UserSpace.
        // Passar `&mut KernelFrames` cria um temporario que morre no fim da instrucao
        // (E0716), embora `user` ainda precise dele nas validacoes e leituras abaixo.
        let mut frames = KernelFrames;
        let user = UserSpace::new(&mut frames, parent_root);
        if user.check(ptr, len, false).is_err() { return tree::EINVAL; }
        if user.read(ptr, &mut header[..image::HEADER_SIZE]).is_err() { return tree::EINVAL; }
        if header[..8] != image::FER_MAGIC { return tree::EINVAL; }
        let nsegs = u32::from_le_bytes(header[24..28].try_into().unwrap()) as usize;
        header_len = if nsegs == 0 || nsegs > image::MAX_SEGS { image::HEADER_SIZE } else { image::HEADER_SIZE + nsegs * image::SEG_SIZE };
        if header_len > len as usize || user.read(ptr, &mut header[..header_len]).is_err() { return tree::EINVAL; }
    }
    let meta = match image::parse_metadata(&header[..header_len], len) {
        Ok(m) => m,
        Err(e) => { kprintln!("[FER] imagem do processo pai recusada: {:?}", e); return tree::EINVAL }
    };
    spawn_child_loaded(sched, slot, "fer-app", 0, Some(ChildImage::ParentBuffer { meta, root: parent_root, ptr }), caps, mask)
}

/// Cria um processo isolado a partir de uma imagem ja validada (catalogo ou arquivo .fer).
pub(super) fn spawn_child_loaded(sched: &mut Sched, slot: usize, name: &'static str, entry: usize, parsed: Option<ChildImage<'_>>, caps: u32, mask: u32) -> i64 {
    let parent = snapshot()[slot].expect("pai vivo");
    let child_mask = match tree::check_spawn(&parent, caps, mask) { Ok(m) => m, Err(e) => return e };
    if caps & CAP_FB != 0 && parsed.is_none() { return tree::EINVAL; }
    let (blob_start, blob_end) = mm::user_blob_range();
    let off = (entry as u64).wrapping_sub(blob_start);
    if parsed.is_none() && off >= blob_end - blob_start { return tree::EINVAL; }
    if !sched.has_free() { return tree::EAGAIN; }
    if unsafe { PROCS.get() }.iter().filter(|p| p.as_ref().is_some_and(|p| p.owner.is_none())).count() >= MAX_PROCESSES { return tree::EAGAIN; }
    let mut ep = 0u32;
    if caps & CAP_IPC != 0 {
        // C3.191: em rodizio a partir do ultimo dado (antes: sempre o menor livre). O endereco de quem acabou de morrer
        // nao vai logo para o proximo processo, entao uma resposta atrasada para o morto (do net-svc, do FerMedia) nao cai
        // na fila do app novo.
        let start = NEXT_EP.load(Ordering::Relaxed);
        match next_free_endpoint(start, |id| IPC.claim(id).is_ok()) {
            Some(id) => { ep = id; NEXT_EP.store(id + 1, Ordering::Relaxed); }
            None => return tree::EAGAIN,
        }
    }
    let kroot = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(arch::KERNEL_CR3)) };
    let built = match &parsed {
        None => build_address_space(&mut KernelFrames, kroot, user_blob()).map(|r| (r, USER_CODE + off, USER_STACK_TOP, WATCHDOG_TICKS)),
        Some(ChildImage::Embedded(img)) => {
            let fb = if caps & CAP_FB != 0 { framebuffer() } else { None };
            build_image_space(&mut KernelFrames, kroot, img, fb.as_ref()).map(|r| (r, img.entry, image::STACK_TOP, GUI_WATCHDOG_TICKS))
        }
        Some(ChildImage::ParentBuffer { meta, root, ptr }) => {
            let fb = if caps & CAP_FB != 0 { framebuffer() } else { None };
            build_image_space_from_user(&mut KernelFrames, kroot, meta, *root, *ptr, fb.as_ref()).map(|r| (r, meta.entry, image::STACK_TOP, GUI_WATCHDOG_TICKS))
        }
    };
    let (root, rip, rsp, wd) = match built {
        Ok(b) => b,
        Err(e) => {
            kprintln!("[TREE] sem memoria para '{}': {:?} (frames livres: {})", name, e, KernelFrames::stats().free);
            if ep != 0 { let _ = IPC.unregister(ep); }
            return tree::ENOMEM;
        }
    };
    let pid = unsafe { let n = NEXT_PID.get(); let p = *n; *n += 1; p };
    let mut proc = Process::new(pid, name, root);
    proc.caps = caps; proc.ipc_id = ep; proc.send_mask = child_mask;
    proc.parent = parent.pid; proc.depth = parent.depth + 1;
    proc.watchdog_ticks = wd;
    proc.ctx = UserCtx::fresh(rip, rsp);
    let new_slot = sched.add(ep).expect("has_free garantiu uma entrada");
    sched.set_interactive(new_slot, caps & CAP_FB != 0);
    unsafe {
        let procs = PROCS.get();
        procs[new_slot] = Some(proc);
        if ep != 0 { procs[slot].as_mut().expect("pai vivo").send_mask |= 1u32 << ep; }
    }
    kprintln!("[TREE] pid {} criou pid {} '{}' (caps {:#x}, endpoint {}, profundidade {})", parent.pid, pid, name, caps, ep, parent.depth + 1);
    ((ep as i64) << 32) | pid as i64
}

/// C3.191: proximo endereco a tentar para um filho (rodizio em `3..32`; 1 e 2 sao do Root Manager e da interface).
pub(super) static NEXT_EP: AtomicU32 = AtomicU32::new(3);
use crate::sched::engine::next_free_endpoint;

pub(super) fn reap_orphans(g: &mut Group, dead_pid: u32) {
    for j in 0..MAX_PROCS {
        let hit = unsafe { PROCS.get()[j].as_ref() }.filter(|p| p.owner.is_none() && p.dying.is_none() && p.parent == dead_pid).is_some();
        if hit { process_die(g, j, RunResult::Faulted(ORPHAN_VECTOR)); }
    }
}

/// C3.134: thread principal do processo de `slot` (a propria entrada, se ela e a principal).
/// Namespace de filas de join (bit alto reservado; TIDs normais sao monotônicos e baixos).
pub(super) fn thread_join_queue_id(tid: u32) -> u32 { 0x8000_0000 | (tid & 0x7fff_ffff) }

pub(super) fn owner_of(slot: usize) -> usize {
    if slot >= MAX_PROCS { return slot; } // o driver (DRV_SLOT) nao tem threads
    unsafe { (*core::ptr::addr_of!((*PROCS.get())[slot])).as_ref() }
        .map(|p| crate::proc::group::leader_slot_for(slot, p.owner))
        .unwrap_or(slot)
}

/// C3.134: libera so a entrada de uma thread (nao a principal): nada do processo (memoria, descritores) e devolvido.
pub(super) fn reap_thread(j: usize, g: &mut Group) {
    console_flush(j);
    kkit_slot_died(g, j);
    unsafe { arch::clear_saved_user_trap_frame(j); }
    if let Some(t) = unsafe { PROCS.get()[j].take() } { if t.owner.is_none() { unsafe { PROCS.get()[j] = Some(t); } return; } }
    KILL_REQ[j].store(0, Ordering::Release);
    if IRQ_WAITER.load(Ordering::Acquire) == j { IRQ_WAITER.store(usize::MAX, Ordering::Release); }
    g.entries[j] = 0;
    if !g.sched.release(j) { g.sched.set(j, TaskState::Free); }
}

/// C3.134: o processo cuja thread principal esta em `m` morre com `result`: as threads que rodam em outros processadores
/// sao avisadas (KILL_REQ) e as paradas, liberadas; o espaco de enderecos so volta quando a ultima parou.
pub(super) fn process_die(g: &mut Group, m: usize, result: RunResult) {
    if VFS_ACTIVE_OWNER_SLOT.load(Ordering::Acquire) == (m as u32).saturating_add(1) {
        VFS_DEFERRED_KILL_RAW[m].store(result.to_raw() as u32, Ordering::Relaxed);
        VFS_DEFERRED_KILL_PENDING[m].store(true, Ordering::Release);
        return;
    }
    let Some(p) = (unsafe { PROCS.get()[m].as_mut() }) else { return };
    if p.dying.is_none() { p.dying = Some(result); }
    if g.sched.is_running(m) { KILL_REQ[m].store(THREAD_KILL_VECTOR, Ordering::Release); } else { g.sched.set(m, TaskState::Done); }
    for j in 0..MAX_PROCS {
        if j == m || unsafe { PROCS.get()[j].as_ref() }.map_or(true, |t| t.owner != Some(m)) { continue; }
        if g.sched.is_running(j) { KILL_REQ[j].store(THREAD_KILL_VECTOR, Ordering::Release); } else { reap_thread(j, g); }
    }
    try_finish_process(g, m);
}

/// C3.134: termina de vez um processo que esta morrendo, se nenhuma thread dele roda mais.
pub(super) fn try_finish_process(g: &mut Group, m: usize) {
    let Some(res) = unsafe { PROCS.get()[m].as_ref() }.and_then(|p| p.dying) else { return };
    let has_live_workers = (0..MAX_PROCS).any(|j| {
        j != m && unsafe { PROCS.get()[j].as_ref() }
            .is_some_and(|t| crate::proc::group::belongs_to_group(m, t.owner))
    });
    if !crate::proc::group::may_finalize(g.sched.is_running(m), has_live_workers) { return; }
    let (caps, parent) = unsafe { PROCS.get()[m].as_ref() }.map_or((0, u32::MAX), |p| (p.caps, p.parent));
    let f = reap(m, res);
    if res == RunResult::Faulted(ORPHAN_VECTOR) { kprintln!("[TREE] '{}' (pid {}) encerrado: o pai terminou", f.name, f.pid); }
    let (pid, name) = (f.pid, f.name);
    // C3.191: com a entrada reaproveitada, o resultado de um morto anterior nesta mesma entrada vai para uma vaga livre
    // (o relatorio do grupo continua com todos os que terminaram).
    if let Some(prev) = g.out[m].take() {
        if let Some((_, e)) = g.out.iter_mut().enumerate().find(|(k, e)| *k != m && e.is_none()) { *e = Some(prev); }
    }
    g.out[m] = Some(f);
    // C3.191: a entrada volta para a tabela (antes ficava `Done` para sempre: cada processo que terminava gastava uma
    // das 32 entradas e, quando acabavam, nenhum processo ou thread nascia mais).
    unsafe { arch::clear_saved_user_trap_frame(m); }
    KILL_REQ[m].store(0, Ordering::Release);
    g.entries[m] = 0;
    if !g.sched.release(m) { g.sched.set(m, TaskState::Done); }
    reap_orphans(g, pid);
    // C3.183: a interface caiu (panico, watchdog, falta): a tela ficava congelada no ultimo quadro para sempre
    if name == "fer" && res != RunResult::Exited(0) && res != RunResult::Faulted(ORPHAN_VECTOR) { respawn_gui(g, caps, parent, res); }
}

/// C3.183: quantas vezes a interface ja foi recriada (o kernel desiste depois de `GUI_RESPAWNS`).
pub(super) static GUI_RESTARTS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub const GUI_RESPAWNS: u32 = 3;
use crate::proc::task::gui_restart_arg;

/// Recria a interface com as mesmas capacidades, como filha do mesmo pai (o Root Manager). Os servicos que ela tinha
/// lancado (rede, video, App Server) ja morreram como orfaos; a nova sobe tudo de novo, como na partida.
pub(super) fn respawn_gui(g: &mut Group, caps: u32, parent: u32, res: RunResult) {
    let n = GUI_RESTARTS.fetch_add(1, Ordering::Relaxed) + 1;
    if n > GUI_RESPAWNS { kprintln!("[GUI] a interface caiu de novo ({:?}); depois de {} reinicios o kernel desiste", res, GUI_RESPAWNS); return; }
    let Some(ps) = (0..MAX_PROCS).find(|&j| unsafe { PROCS.get()[j].as_ref() }.is_some_and(|p| p.pid == parent && p.owner.is_none() && p.dying.is_none())) else {
        kprintln!("[GUI] a interface caiu ({:?}) e o pai dela nao existe mais: sem reinicio", res);
        return;
    };
    let r = spawn_child(&mut g.sched, ps, PROG_FER, caps, 1);
    if r <= 0 { kprintln!("[GUI] a interface caiu ({:?}) e nao foi possivel recria-la (erro {})", res, r); return; }
    let new_pid = (r & 0xFFFF_FFFF) as u32;
    if let Some(p) = unsafe { PROCS.get() }.iter_mut().flatten().find(|p| p.pid == new_pid && p.owner.is_none()) { p.ctx.rdi = gui_restart_arg(n, res); }
    kprintln!("[GUI] a interface caiu ({:?}); recriada como pid {} ({}/{})", res, new_pid, n, GUI_RESPAWNS);
}

/// C3.134: uma entrada parou de vez (saiu, falhou, foi morta). Thread que fez `thread_exit`: so ela sai. Qualquer outro
/// fim de uma thread (falta, `exit`, morte pedida) leva o processo inteiro, como no Unix.
pub(super) fn task_died(g: &mut Group, i: usize, result: RunResult) {
    match unsafe { PROCS.get()[i].as_ref() }.and_then(|p| p.owner) {
        Some(m) => { reap_thread(i, g); process_die(g, m, result); }
        None => process_die(g, i, result),
    }
}

/// C3.134: vetor sintetico de quem foi parado porque o processo dele esta morrendo (outra thread falhou ou saiu).
pub(super) const THREAD_KILL_VECTOR: u8 = 0xFB;

/// C3.134: cria uma thread no processo de quem chamou (`slot` pode ser uma thread dele).
pub(super) fn spawn_thread(sched: &mut Sched, slot: usize, rip: u64, rsp: u64, arg: u64) -> i64 {
    let m = owner_of(slot);
    let Some(main) = (unsafe { PROCS.get()[m].as_ref() }) else { return tree::EINVAL };
    if main.dying.is_some() { return tree::EINVAL; }
    let team = match crate::proc::group::GroupIdentity::from_leader(
        m, main.pid, main.root, main.ipc_id, main.owner, main.tid
    ) {
        Ok(team) => team,
        Err(_) => return tree::EINVAL,
    };
    if !sched.has_free() { return tree::EAGAIN; }
    let tid = unsafe { let n = NEXT_PID.get(); let p = *n; *n += 1; p };
    let mut t = Process::new(main.pid, main.name, main.root);
    t.owner = Some(m); t.tid = tid;
    t.caps = main.caps; t.ipc_id = main.ipc_id; t.send_mask = main.send_mask;
    t.parent = u32::MAX; t.depth = main.depth; t.watchdog_ticks = main.watchdog_ticks;
    t.ctx = UserCtx::fresh(rip, rsp);
    t.ctx.rdi = arg;
    let (pid, ipc) = (main.pid, main.ipc_id);
    let ns = sched.add(ipc).expect("has_free garantiu uma entrada");
    if team.validate_member(ns, t.pid, t.root, t.owner, t.tid).is_err() {
        sched.set(ns, TaskState::Free);
        return tree::EINVAL;
    }
    sched.set_interactive(ns, sched.is_interactive(m));
    unsafe { PROCS.get()[ns] = Some(t); }
    KILL_REQ[ns].store(0, Ordering::Release);
    kprintln!("[THREAD] pid {} criou a thread {} (entrada {})", pid, tid, ns);
    tid as i64
}
