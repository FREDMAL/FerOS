//! Driver de disco em Ring 3: chamada síncrona do kernel ao processo-driver (ATA PIO), espera por IRQ,
//! vigia, estatísticas e o dispositivo de blocos remoto (`RemoteDisk`) usado pelo NextFS.

use super::*;

// ------------------------------------------------------- driver de disco (Ring 3)
/// O driver ATA e um processo Ring 3 PERSISTENTE (vive entre os grupos de `run_group`), com so `CAP_IO`: as unicas
/// portas que ele alcanca sao as do ATA primario (`syscall::io_port_allowed`). O kernel o chama como um servico:
/// escreve o pedido no buffer do driver, o executa ate o proximo `drv_wait` e le o resultado.
pub(super) static DRIVER: Global<Option<Process>> = Global::new(None);
/// C3.147: fila bounded de pedidos ATA; acessada sob BKL.
pub(super) static ATA_REQUESTS: Global<crate::io::ata_requests::AtaRequestQueue<16>> = Global::new(crate::io::ata_requests::AtaRequestQueue::new());
/// C3.149: fila VFS de pedidos de bloco, com ticket e buffer kernel-owned por cliente.
pub(super) static VFS_IO_REQUESTS: Global<crate::fs::vfs::async_io::VfsIoQueue<16>> = Global::new(crate::fs::vfs::async_io::VfsIoQueue::new());
/// C3.150: fila de syscalls VFS pendentes; cada cliente fica bloqueado no seu slot.
pub(super) static VFS_WORK: Global<crate::fs::vfs::async_io::VfsWorkQueue<MAX_PROCS>> = Global::new(crate::fs::vfs::async_io::VfsWorkQueue::new());
/// Apenas um worker pode tocar no NextFS/RemoteDisk por vez. Outros CPUs continuam
/// escalonando tarefas nao-VFS enquanto o worker libera o BKL durante a IRQ do disco.
pub(super) static VFS_WORKER_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Slot líder do processo cujos descritores/estado estão emprestados ao worker (slot+1; zero = livre).
pub(super) static VFS_ACTIVE_OWNER_SLOT: AtomicU32 = AtomicU32::new(0);
/// Morte solicitada por outro processo durante I/O: aplicada após o worker soltar `&mut Process`.
pub(super) static VFS_DEFERRED_KILL_PENDING: [AtomicBool; MAX_PROCS] = [const { AtomicBool::new(false) }; MAX_PROCS];
pub(super) static VFS_DEFERRED_KILL_RAW: [AtomicU32; MAX_PROCS] = [const { AtomicU32::new(0) }; MAX_PROCS];
/// (status, buffer) entregues pelo ultimo `drv_wait`.
pub(super) static DRV_REPORT: Global<(i64, u64)> = Global::new((0, 0));
pub(super) static DRV_STATS: Global<DiskStats> = Global::new(DiskStats { reads: 0, writes: 0, sectors: 0, alive: false });
/// Tempo maximo do driver por pedido (6 s: o driver espera ate 3 s por estado do disco, duas vezes no pior caso).
pub(super) const DRV_WATCHDOG_TICKS: u64 = TIMER_HZ as u64 * 6;
/// Fila reservada para consumidores que aguardam conclusao de uma transacao do driver ATA.
/// A interface de requisicao atual ainda e sincrona; a fila prepara a transicao para IRQ/DMA.
pub(super) const DRIVER_IO_WAIT_QUEUE: u32 = 0x7fff_fffe;
/// Limite de espera IRQ14; expiracao devolve -ETIMEDOUT ao contexto Ring 3.
pub(super) const DRV_IRQ_TIMEOUT_TICKS: u64 = TIMER_HZ as u64 * 3;

#[derive(Clone, Copy)]
pub struct DiskStats { pub reads: u32, pub writes: u32, pub sectors: u32, pub alive: bool }
pub fn disk_stats() -> DiskStats { unsafe { *DRV_STATS.get() } }
/// C22: idas ao driver e setores levados (para o log: setores por ida).
pub(super) static DRV_BATCH: Global<(u64, u64)> = Global::new((0, 0));
pub fn disk_batch_totals() -> (u64, u64) { unsafe { *DRV_BATCH.get() } }
/// C22: teto do lote (`fer.disk.batch=1` volta ao um-setor-por-ida, para comparar no teste).
static DRV_BATCH_MAX: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(MAX_BATCH);
pub fn set_disk_batch(n: usize) { DRV_BATCH_MAX.store(n.clamp(1, MAX_BATCH), Ordering::Relaxed); }
fn batch_max() -> usize { DRV_BATCH_MAX.load(Ordering::Relaxed) }

/// C19: prazo da partida do driver: ligar um SSD NVMe pode levar segundos (CAP.TO, ate 30 s pelo driver) e o
/// eMMC/SD ainda passa pela identificacao a 400 kHz. Depois da partida, cada pedido volta a ter `DRV_WATCHDOG_TICKS`.
pub(super) const DRV_START_TICKS: u64 = TIMER_HZ as u64 * 45;

/// Executa/retoma o driver Ring 3 ate `drv_wait`, espera IRQ (RAW_DRV_IRQ_WAIT) ou encerramento.
pub(super) fn drv_enter() -> i64 { drv_enter_for(DRV_WATCHDOG_TICKS) }

pub(super) fn drv_enter_for(budget: u64) -> i64 {
    let (ctx, root, fx) = unsafe {
        let p = DRIVER.get().as_mut().expect("driver existe");
        p.set_state(ProcState::Running);
        (&p.ctx as *const UserCtx, p.root, &mut p.fx as *mut crate::proc::task::FxArea)
    };
    let (saved_cur, saved_deadline) = unsafe { (*CUR.get(), *DEADLINE.get()) };
    unsafe { *CUR.get() = DRV_SLOT; *DEADLINE.get() = ticks() + budget; }
    // O driver e uma tarefa auxiliar fora da tabela de processos; nao consumir o quantum
    // do processo chamador enquanto o driver executa em Ring 3.
    IRQ_STATE.clear_running();
    unsafe { arch::select_task_kernel_stack(DRV_SLOT); }
    // C3.150: o driver roda em Ring 3 sem manter a BKL. Cada syscall do driver
    // readquire a trava; ao voltar de uma fronteira, a profundidade original e restaurada.
    let me = arch::cpu();
    // C3.150: o driver Ring 3 e uma operacao de I/O. Solta a BKL durante a
    // espera da IRQ; syscalls do proprio driver readquirem a trava normalmente.
    // VFS_WORKER_ACTIVE garante exclusividade sobre NextFS enquanto isso.
    let lock_depth = BKL.release_all(me);
    arm_timer(); // C3.133: o watchdog do driver
    let raw = unsafe {
        arch::fx_restore(fx);
        let r = arch::enter_ctx(ctx, root);
        BKL.restore(me, lock_depth);
        arch::fx_save(fx);
        r
    };
    unsafe { *CUR.get() = saved_cur; *DEADLINE.get() = saved_deadline; }
    if saved_cur < MAX_PROCS { IRQ_STATE.publish_running(saved_cur); }
    raw
}

/// Espera a IRQ sem consultar registradores ATA. `sti; hlt` deixa o processador
/// dormir entre interrupcoes; o contexto Ring 3 permanece salvo em DRIVER.ctx.
pub(super) fn drv_wait_for_irq(request_id: u32) -> bool {
    let started = ticks();
    loop {
        if crate::io::ata_pio::ATA_PIO.irq_pending(request_id) {
            let _ = crate::io::irq_completion::IRQ_COMPLETIONS.take(crate::io::ata_pio::IRQ_PRIMARY);
            return crate::io::ata_pio::ATA_PIO.acknowledge_irq(request_id);
        }
        if ticks().wrapping_sub(started) >= DRV_IRQ_TIMEOUT_TICKS {
            let _ = crate::io::ata_pio::ATA_PIO.abort(request_id);
            return false;
        }
        // C22.8: a IRQ do disco chega no processador 0; num auxiliar ocioso o HLT podia dormir sem relógio armado e
        // prender o trabalhador de E/S (a interface parava esperando o disco: visto no QEMU com a varredura de discos
        // do Instalador e com a gravação do journal). Fora do 0, espera girando (a espera é de milissegundos).
        if arch::cpu() == 0 { unsafe { arch::idle_once(); } } else { core::hint::spin_loop(); }
    }
}

pub(super) fn drv_kill(why: &str) {
    kprintln!("[DISK] driver Ring 3 encerrado: {} (o proximo pedido o recria, se o teto de recriacoes deixar)", why);
    unsafe {
        if let Some(mut p) = DRIVER.get().take() {
            // C22.8: bus-master desligado e IOMMU bloqueando o NVMe/eMMC ANTES de os frames de DMA voltarem (antes os
            // frames voltavam com o controlador ainda podendo gravar neles)
            for b in p.take_busmasters() { let _ = crate::platform::pci::set_busmaster(&mut super::platform::KernelDevices, b, false); }
            super::iommu::process_died(p.pid, "disk-svc");
            destroy_user_space(&mut KernelFrames, p.root);
        }
        DRV_STATS.get().alive = false;
    }
}

/// Carrega o modulo `disk` (NXIMG1) como processo Ring 3, deixa-o achar os discos e devolve os setores do disco 0
/// (ATA mestre; 0 se nao houver). Chamado UMA vez no boot, antes de `init_filesystems`.
/// C19: alem de `CAP_IO` (portas do ATA), `CAP_PCI | CAP_DMA | CAP_DISKHW` para o NVMe e o eMMC/SD: so os
/// controladores de disco (pela classe PCI) e os da lista; o driver roda fora da arvore de processos e nao cria filhos.
pub fn start_disk_driver(bytes: &'static [u8]) -> Result<u32, StorageError> {
    unsafe { *DRV_IMAGE.get() = Some(bytes); }
    let (pid, ms, map) = spawn_driver(bytes)?;
    kprintln!("[DISK] driver Ring 3 pid {} (caps {:#x}) subiu em {} ms; discos: {}{}{}{}", pid, DRV_CAPS, ms,
        if map & 1 != 0 { "ATA-mestre " } else { "" }, if map & 2 != 0 { "ATA-escravo " } else { "" },
        if map & 4 != 0 { "NVMe " } else { "" }, if map & 8 != 0 { "eMMC/SD" } else { "" });
    unsafe { DRV_HEAL.get().map = map; }
    probe_block_devices();
    let s0 = blk_dev(0).map_or(0, |d| d.sectors);
    unsafe { DRV_STATS.get().sectors = s0; }
    Ok(s0)
}

/// C21: capacidades do driver de disco.
const DRV_CAPS: u32 = CAP_IO | crate::syscall::CAP_PCI | CAP_DMA | crate::syscall::CAP_DISKHW;
/// C21: a imagem do driver (o módulo do GRUB), para recriá-lo se cair.
static DRV_IMAGE: Global<Option<&'static [u8]>> = Global::new(None);

/// C21: auto-recuperação do driver de disco. Se o processo do driver cair (exceção, vigia de tempo, IRQ que não veio),
/// o kernel o recria da mesma imagem, ele acha os mesmos discos, e o pedido que falhou é repetido UMA vez: quem lia ou
/// gravava nem fica sabendo. Teto: `HEAL_MAX_BURST` recriações em `HEAL_WINDOW_MS` (um driver que cai sempre não vira
/// um laço infinito) e `HEAL_MAX_TOTAL` desde o boot.
pub struct DrvHeal { pub budget: crate::io::user_drivers::HealBudget, pub map: u32, pub last_ms: u64, pub crash_after: u32 }
pub const HEAL_MAX_BURST: u32 = 3;
pub const HEAL_WINDOW_MS: u64 = 60_000;
pub const HEAL_MAX_TOTAL: u32 = 20;
pub(super) static DRV_HEAL: Global<DrvHeal> = Global::new(DrvHeal { budget: crate::io::user_drivers::HealBudget::new(HEAL_MAX_BURST, HEAL_WINDOW_MS, HEAL_MAX_TOTAL), map: 0, last_ms: 0, crash_after: 0 });

/// C21: teste de auto-recuperação (`fer.test.disk_crash=N` no cmdline): o N-ésimo pedido ao driver vai com a operação
/// `OP_CRASH`, que faz o driver cair de propósito (uma escrita em endereço nulo).
pub fn set_disk_crash_test(after: u32) { unsafe { DRV_HEAL.get().crash_after = after; } }

/// Cria o processo do driver e espera a primeira resposta (o mapa dos discos). `(pid, ms, mapa)`.
fn spawn_driver(bytes: &'static [u8]) -> Result<(u32, u64, u32), StorageError> {
    let kroot = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(arch::KERNEL_CR3)) };
    let img = image::parse(bytes).map_err(|_| StorageError::Io)?;
    let root = build_image_space(&mut KernelFrames, kroot, &img, None).map_err(|_| StorageError::Io)?;
    let pid = unsafe { let n = NEXT_PID.get(); let p = *n; *n += 1; p };
    let mut proc = Process::new(pid, "disk", root);
    proc.caps = DRV_CAPS;
    proc.ctx = UserCtx::fresh(img.entry, image::STACK_TOP);
    unsafe { *DRIVER.get() = Some(proc); DRV_STATS.get().alive = true; }
    let t0 = ticks();
    let raw = drv_enter_for(DRV_START_TICKS);
    if raw != RAW_DRV { drv_kill(&alloc_free_reason(raw)); return Err(StorageError::DeviceNotReady); }
    let (status, buf) = unsafe { *DRV_REPORT.get() };
    if status <= 0 || buf == 0 { drv_kill("nenhum disco (ATA, NVMe ou eMMC/SD) respondeu"); return Err(StorageError::DeviceNotReady); }
    let ms = ticks().wrapping_sub(t0) * 1000 / TIMER_HZ as u64;
    // C19: `1 << 8` = mapa dos discos (driver novo); sem ele, o numero e os setores do ATA mestre (driver antigo)
    let map = if status & (1 << 8) != 0 { (status & 0xF) as u32 } else { 1 };
    Ok((pid, ms, map))
}

/// C21: recria o driver que caiu. `true` se voltou com os mesmos discos.
fn heal_driver(why: &str) -> bool {
    let Some(bytes) = (unsafe { *DRV_IMAGE.get() }) else { return false };
    let now = ticks() * 1000 / TIMER_HZ as u64;
    if !unsafe { DRV_HEAL.get() }.budget.allow(now) {
        kprintln!("[DISK] driver caiu ({}) e o teto de recriacoes foi atingido ({} em {} s, {} no total): disco indisponivel", why, HEAL_MAX_BURST, HEAL_WINDOW_MS / 1000, HEAL_MAX_TOTAL);
        return false;
    }
    let n = unsafe { DRV_HEAL.get().budget.restarts };
    match spawn_driver(bytes) {
        Ok((pid, ms, map)) => {
            let before = unsafe { DRV_HEAL.get().map };
            unsafe { DRV_HEAL.get().last_ms = ms; }
            kprintln!("[DISK] auto-recuperacao: o driver caiu ({}) e foi recriado como pid {} em {} ms ({}a vez){}", why, pid, ms, n,
                if map != before { "; AVISO: os discos mudaram" } else { "" });
            map & before == before
        }
        Err(e) => { kprintln!("[DISK] auto-recuperacao falhou: {:?}", e); false }
    }
}

pub(super) fn alloc_free_reason(raw: i64) -> &'static str {
    match RunResult::from_raw(raw) { RunResult::Exited(_) => "saiu sozinho", RunResult::Faulted(_) => "falhou (excecao ou watchdog)" }
}

/// C22: os dados de um pedido: um buffer que o driver pode preencher (leitura, INFO) ou só dados para gravar (sem
/// copia para a pilha do kernel, que tem 32 KiB).
pub(super) enum DrvIo<'a> { Buf(&'a mut [u8]), Out(&'a [u8]) }
impl DrvIo<'_> {
    fn again(&mut self) -> DrvIo<'_> { match self { DrvIo::Buf(b) => DrvIo::Buf(b), DrvIo::Out(d) => DrvIo::Out(d) } }
    fn len(&self) -> usize { match self { DrvIo::Buf(b) => b.len(), DrvIo::Out(d) => d.len() } }
    fn data(&self) -> &[u8] { match self { DrvIo::Buf(b) => b, DrvIo::Out(d) => d } }
}

/// Um pedido ao driver: devolve o resultado e, em leitura, o setor.
pub(super) fn drv_call(op: u32, lba: u32, io: &mut [u8]) -> Result<(), StorageError> {
    drv_call_status(op, lba, io).map(|_| ())
}
/// C22: grava `data` (1 a `MAX_BATCH` setores) sem copiá-lo.
pub(super) fn drv_write(op: u32, lba: u32, data: &[u8]) -> Result<(), StorageError> {
    drv_call_io(op, lba, DrvIo::Out(data)).map(|_| ())
}

/// C17: como `drv_call`, mas devolve o status cru (>= 0). `OP_INFO` devolve os setores e o modelo em `io`.
/// C21: se o driver cair no meio (ou já estiver caído), ele é recriado e o pedido é repetido uma vez.
pub(super) fn drv_call_status(op: u32, lba: u32, io: &mut [u8]) -> Result<i64, StorageError> {
    drv_call_io(op, lba, DrvIo::Buf(io))
}

fn drv_call_io(op: u32, lba: u32, mut io: DrvIo<'_>) -> Result<i64, StorageError> {
    let had_driver = unsafe { DRIVER.get().is_some() };
    let mut op_now = op;
    if had_driver {
        let h = unsafe { DRV_HEAL.get() };
        if h.crash_after > 0 { h.crash_after -= 1; if h.crash_after == 0 { op_now = wire::OP_CRASH | (op & !0xFF); kprintln!("[DISK] teste: este pedido derruba o driver de proposito"); } }
    }
    let first = if had_driver { drv_call_once(op_now, lba, io.again()) } else { Err(StorageError::DeviceNotReady) };
    match first {
        Err(_) if unsafe { DRIVER.get().is_none() } && unsafe { DRV_IMAGE.get().is_some() } => {
            if !heal_driver(if had_driver { "durante um pedido" } else { "ja estava caido" }) { return first; }
            drv_call_once(op, lba, io)
        }
        r => r,
    }
}

/// C22: `io` leva de 1 a `MAX_BATCH` setores (`io.len() / 512`); o pedido vai ao driver numa ida só.
fn drv_call_once(op: u32, lba: u32, mut io: DrvIo<'_>) -> Result<i64, StorageError> {
    let code = wire::code_of(op);
    let n = io.len() / SECTOR_SIZE;
    if n == 0 || n > MAX_BATCH || io.len() % SECTOR_SIZE != 0 { return Err(StorageError::Io); }
    // leitura e INFO precisam de onde pôr a resposta
    if matches!(io, DrvIo::Out(_)) && !matches!(code, wire::OP_WRITE | wire::OP_WRITE_NOFLUSH | wire::OP_CRASH) { return Err(StorageError::Io); }
    let op = wire::with_count(op, n as u32);
    let (root, buf) = match unsafe { DRIVER.get().as_ref() } {
        Some(p) => (p.root, unsafe { DRV_REPORT.get().1 }),
        None => return Err(StorageError::DeviceNotReady),
    };
    // C3.149: cada setor ganha ticket VFS proprio e buffer kernel-owned. A fila
    // aceita varios clientes pendentes sem sobrescrever dados; o dispatcher ATA
    // continua serial nesta etapa (canal IDE unico e VFS ainda protegido pelo BKL).
    let client = unsafe {
        let slot = *CUR.get();
        if slot < MAX_PROCS { PROCS.get()[owner_of(slot)].as_ref().map_or(0, |p| p.pid) } else { 0 }
    };
    let io_op = match code {
        wire::OP_READ | wire::OP_INFO | wire::OP_CRASH => crate::fs::vfs::async_io::VfsIoOp::Read,
        wire::OP_WRITE | wire::OP_WRITE_NOFLUSH | wire::OP_FLUSH => crate::fs::vfs::async_io::VfsIoOp::Write,
        _ => return Err(StorageError::Io),
    };
    let carries_data = code == wire::OP_WRITE || code == wire::OP_WRITE_NOFLUSH;
    // C22: o ticket VFS continua marcando o pedido (cliente, operacao, LBA); os dados vão direto entre `io` e o
    // buffer do driver (até 8 KiB), sem passar pelo slot de um setor da fila
    let vfs_ticket = unsafe { VFS_IO_REQUESTS.get() }
        .submit(client, io_op, lba, None)
        .map_err(|_| StorageError::Io)?;
    let Some(vfs_request) = (unsafe { VFS_IO_REQUESTS.get() }).try_take_ticket(vfs_ticket) else {
        let _ = unsafe { VFS_IO_REQUESTS.get() }.cancel(vfs_ticket);
        return Err(StorageError::Io);
    };
    if vfs_request.ticket != vfs_ticket || vfs_request.client != client {
        let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, 5, None);
        let _ = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None);
        return Err(StorageError::Io);
    }
    {
        let mut frames = KernelFrames;
        let mut user = UserSpace::new(&mut frames, root);
        let hdr = wire::header(op, lba);
        let ok = crate::mem::uaccess::UserMem::write(&mut user, buf, &hdr).is_ok()
            && (!carries_data || crate::mem::uaccess::UserMem::write(&mut user, buf + wire::DATA_OFFSET, io.data()).is_ok());
        if !ok {
            let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, 5, None);
            let _ = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None);
            drv_kill("buffer de pedido invalido");
            return Err(StorageError::Io);
        }
    }
    let ata_request = match unsafe { ATA_REQUESTS.get() }.submit(op, lba) {
        Ok(id) => id,
        Err(_) => {
            let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, 5, None);
            let _ = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None);
            return Err(StorageError::Io);
        }
    };
    let Some(issued) = (unsafe { ATA_REQUESTS.get() }).try_take() else {
        let _ = unsafe { ATA_REQUESTS.get() }.cancel(ata_request);
        let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, 5, None);
        let _ = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None);
        return Err(StorageError::Io);
    };
    if issued.id != ata_request || !crate::io::ata_pio::ATA_PIO.begin(ata_request) {
        let _ = unsafe { ATA_REQUESTS.get() }.complete(ata_request, 5i64);
        let _ = unsafe { ATA_REQUESTS.get() }.poll(ata_request);
        let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, 5, None);
        let _ = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None);
        return Err(StorageError::Io);
    }
    let mut raw = drv_enter();
    // C3.148: cada drv_irq_wait salva o contexto Ring 3 e retorna ao kernel.
    // O kernel dorme em HLT ate a IRQ14, reconhece o evento e retoma exatamente
    // depois da syscall, sem polling dos registradores de status ATA.
    let mut irq_timeout = false;
    while raw == RAW_DRV_IRQ_WAIT {
        // C3.150: o worker dorme sem a BKL enquanto aguarda a IRQ/timeout;
        // o mailbox ATA e atomico e a fila VFS continua protegida ao retomar.
        let cpu = arch::cpu();
        let wait_depth = BKL.release_all(cpu);
        let irq_ok = drv_wait_for_irq(ata_request);
        BKL.restore(cpu, wait_depth);
        irq_timeout |= !irq_ok;
        if let Some(driver) = unsafe { DRIVER.get().as_mut() } {
            driver.ctx.rax = if irq_ok { 1 } else { (-110i64) as u64 };
        }
        raw = drv_enter();
    }
    if irq_timeout {
        let _ = unsafe { ATA_REQUESTS.get() }.complete(ata_request, 5i64);
        let _ = unsafe { ATA_REQUESTS.get() }.poll(ata_request);
        let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, 5, None);
        let _ = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None);
        unsafe { GROUP.get() }.sched.wake_queue(crate::io::ata_requests::WAIT_QUEUE_ID);
        unsafe { GROUP.get() }.sched.wake_queue(DRIVER_IO_WAIT_QUEUE);
        unsafe { GROUP.get() }.sched.wake_queue(crate::fs::vfs::async_io::WAIT_QUEUE_ID);
        let _ = crate::io::ata_pio::ATA_PIO.abort(ata_request);
        drv_kill("timeout aguardando IRQ14 ATA; driver encerrado para evitar IRQ atrasada contaminar o proximo ticket");
        return Err(StorageError::Io);
    }
    if raw == RAW_DRV {
        if !crate::io::ata_pio::ATA_PIO.finish(true) { let _ = crate::io::ata_pio::ATA_PIO.abort(ata_request); }
    } else {
        // C21: o driver caiu no meio do pedido: a máquina de estados do canal volta a ficar livre (senão o driver
        // recriado receberia "ocupado" para sempre)
        let _ = crate::io::ata_pio::ATA_PIO.abort(ata_request);
    }
    // Registra o resultado pelo ticket e acorda consumidores da fila.
    let request_result = if raw == RAW_DRV { unsafe { *DRV_REPORT.get() }.0 } else { 5i64 };
    let _ = unsafe { ATA_REQUESTS.get() }.complete(ata_request, request_result);
    let _ = unsafe { ATA_REQUESTS.get() }.poll(ata_request);
    unsafe { GROUP.get() }.sched.wake_queue(crate::io::ata_requests::WAIT_QUEUE_ID);
    unsafe { GROUP.get() }.sched.wake_queue(DRIVER_IO_WAIT_QUEUE);
    unsafe { GROUP.get() }.sched.wake_queue(crate::fs::vfs::async_io::WAIT_QUEUE_ID);
    if raw != RAW_DRV {
        let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, 5, None);
        let _ = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None);
        drv_kill(&alloc_free_reason(raw));
        return Err(StorageError::Io);
    }
    let status = unsafe { DRV_REPORT.get().0 };
    unsafe { let s = DRV_STATS.get(); if code == wire::OP_READ { s.reads += n as u32 } else if carries_data { s.writes += n as u32 } }
    unsafe { let b = DRV_BATCH.get(); b.0 += 1; b.1 += n as u64; }
    let returns_data = (code == wire::OP_READ && status == 0) || (code == wire::OP_INFO && status > 0);
    if returns_data {
        let mut frames = KernelFrames;
        let user = UserSpace::new(&mut frames, root);
        let DrvIo::Buf(out) = &mut io else { return Err(StorageError::Io) };
        if crate::mem::uaccess::UserMem::read(&user, buf + wire::DATA_OFFSET, out).is_err() {
            let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, 5, None);
            let _ = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None);
            drv_kill("buffer de resposta invalido");
            return Err(StorageError::Io);
        }
    }
    let _ = unsafe { VFS_IO_REQUESTS.get() }.complete(vfs_ticket, status, None);
    let completion = unsafe { VFS_IO_REQUESTS.get() }.poll(vfs_ticket, None).ok_or(StorageError::Io)?;
    if code == wire::OP_INFO && completion.status > 0 { return Ok(completion.status); }
    wire::status_to_result(completion.status)?;
    Ok(0)
}

// ------------------------------------------------------- C17: discos para o Instalador
/// Um disco que o driver identificou: 0 ATA mestre, 1 ATA escravo, 2 NVMe (C19), 3 eMMC ou cartao SD (C19).
#[derive(Clone, Copy)]
pub struct BlkDev { pub sectors: u32, pub model: [u8; 40] }
pub const BLK_MAX: usize = 4;
pub const DEV_NVME: u32 = 2;
pub const DEV_MMC: u32 = 3;
pub(super) static BLK_DEVS: Global<[Option<BlkDev>; BLK_MAX]> = Global::new([None; BLK_MAX]);
/// Faixa do disco que a raiz montada usa `(dev, inicio, setores)`: o Instalador nunca grava nela.
pub(super) static ROOT_RANGE: Global<Option<(u32, u64, u64)>> = Global::new(None);

/// Pergunta ao driver os discos presentes (chamado uma vez, depois que o driver subiu).
/// Menor disco aceito pelo INFO (1 MiB); abaixo disso a resposta é um código de erro do driver, não um tamanho.
const MIN_BLK_SECTORS: i64 = 2048;

pub(super) fn probe_block_devices() {
    for dev in 0..BLK_MAX as u32 {
        let mut io = [0u8; SECTOR_SIZE];
        if let Ok(n) = drv_call_status(wire::op_for(wire::OP_INFO, dev), 0, &mut io) {
            // os codigos de erro do driver (1..5) tambem sao positivos: um disco de verdade tem pelo menos 1 MiB
            if n >= MIN_BLK_SECTORS {
                let mut model = [0u8; 40];
                model.copy_from_slice(&io[..40]);
                unsafe { BLK_DEVS.get()[dev as usize] = Some(BlkDev { sectors: n as u32, model }); }
                let name = core::str::from_utf8(&model).unwrap_or("?").trim();
                let what = match dev { 0 => "ATA mestre", 1 => "ATA escravo", DEV_NVME => "NVMe", _ => "eMMC/SD" };
                kprintln!("[DISK] disco {} ({}): {} setores ({} MiB), modelo '{}'", dev, what, n, n / 2048, name);
            }
        }
    }
}

pub fn blk_dev(dev: u32) -> Option<BlkDev> { unsafe { BLK_DEVS.get() }.get(dev as usize).copied().flatten() }

/// Le ou grava `buf.len() / 512` setores a partir de `lba` no disco `dev`. Gravar na faixa da raiz montada: `Busy`.
pub fn blk_rw(dev: u32, write: bool, lba: u64, buf: &mut [u8]) -> Result<(), StorageError> {
    let d = blk_dev(dev).ok_or(StorageError::DeviceNotReady)?;
    let count = (buf.len() / SECTOR_SIZE) as u64;
    if buf.len() % SECTOR_SIZE != 0 || lba.checked_add(count).is_none_or(|e| e > d.sectors as u64) { return Err(StorageError::OutOfRange); }
    if write {
        if let Some((rdev, start, len)) = unsafe { *ROOT_RANGE.get() } {
            if rdev == dev && lba < start + len && lba + count > start { return Err(StorageError::Busy); }
        }
    }
    // C22: até MAX_BATCH setores por ida ao driver
    let b = batch_max();
    for (i, chunk) in buf.chunks_mut(SECTOR_SIZE * b).enumerate() {
        let op = wire::op_for(if write { wire::OP_WRITE_NOFLUSH } else { wire::OP_READ }, dev);
        drv_call(op, (lba + (i * b) as u64) as u32, chunk)?;
    }
    Ok(())
}

pub fn blk_flush(dev: u32) -> Result<(), StorageError> {
    blk_dev(dev).ok_or(StorageError::DeviceNotReady)?;
    // C22.8: o que o journal ainda guarda na memória vai antes (a interface pede isto antes de desligar/reiniciar)
    super::root_durable(dev)?;
    let mut io = [0u8; SECTOR_SIZE];
    drv_call(wire::op_for(wire::OP_FLUSH, dev), 0, &mut io)
}

/// Disco de blocos do NextFS: cada setor e um pedido ao driver Ring 3. C17: pode ser uma PARTICAO
/// (`base`..`base+sectors`), a particao de dados de um FerOS instalado; C19: de qualquer disco (`dev`), inclusive o
/// NVMe e o eMMC do Surface.
pub struct RemoteDisk { dev: u32, base: u32, sectors: u32 }
impl RemoteDisk {
    /// O disco ATA mestre inteiro (o disco de teste do QEMU, no modo antigo). Nunca um NVMe/eMMC: esses so por particao.
    pub fn attach() -> Result<Self, StorageError> {
        let s = disk_stats();
        if s.alive && s.sectors > 0 { Ok(Self { dev: 0, base: 0, sectors: s.sectors.min(0x1000_0000) }) } else { Err(StorageError::DeviceNotReady) }
    }
    /// O disco `dev` inteiro (para ler a tabela de particoes).
    pub fn attach_dev(dev: u32) -> Result<Self, StorageError> {
        if !disk_stats().alive { return Err(StorageError::DeviceNotReady); }
        let d = blk_dev(dev).ok_or(StorageError::DeviceNotReady)?;
        Ok(Self { dev, base: 0, sectors: d.sectors })
    }
    /// C17: so a faixa `[base, base+len)` do disco `dev`.
    pub fn attach_part(dev: u32, base: u32, len: u32) -> Result<Self, StorageError> {
        let whole = Self::attach_dev(dev)?;
        if base.checked_add(len).is_none_or(|e| e > whole.sectors) || len == 0 { return Err(StorageError::OutOfRange); }
        Ok(Self { dev, base, sectors: len })
    }
    pub fn sector_count_pub(&self) -> u32 { self.sectors }
    pub fn base(&self) -> u32 { self.base }
    pub fn dev(&self) -> u32 { self.dev }
}
impl BlockDevice for RemoteDisk {
    fn sector_count(&self) -> u32 { self.sectors }
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        if lba >= self.sectors { return Err(StorageError::OutOfRange); }
        drv_call(wire::op_for(wire::OP_READ, self.dev), self.base + lba, out)
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        if lba >= self.sectors { return Err(StorageError::OutOfRange); }
        drv_write(wire::op_for(wire::OP_WRITE, self.dev), self.base + lba, data)
    }
    fn write_sector_nf(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        if lba >= self.sectors { return Err(StorageError::OutOfRange); }
        drv_write(wire::op_for(wire::OP_WRITE_NOFLUSH, self.dev), self.base + lba, data)
    }
    fn flush(&mut self) -> Result<(), StorageError> {
        let mut b = [0u8; SECTOR_SIZE];
        drv_call(wire::op_for(wire::OP_FLUSH, self.dev), 0, &mut b)
    }
    /// C22: em lotes de `MAX_BATCH` setores (uma ida ao driver por lote).
    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> Result<(), StorageError> {
        let n = (out.len() / SECTOR_SIZE) as u32;
        if out.len() % SECTOR_SIZE != 0 || lba.checked_add(n).is_none_or(|e| e > self.sectors) { return Err(StorageError::OutOfRange); }
        let b = batch_max();
        for (k, c) in out.chunks_mut(SECTOR_SIZE * b).enumerate() {
            drv_call(wire::op_for(wire::OP_READ, self.dev), self.base + lba + (k * b) as u32, c)?;
        }
        Ok(())
    }
    fn write_sectors_nf(&mut self, lba: u32, data: &[u8]) -> Result<(), StorageError> {
        let n = (data.len() / SECTOR_SIZE) as u32;
        if data.len() % SECTOR_SIZE != 0 || lba.checked_add(n).is_none_or(|e| e > self.sectors) { return Err(StorageError::OutOfRange); }
        let b = batch_max();
        for (k, c) in data.chunks(SECTOR_SIZE * b).enumerate() {
            drv_write(wire::op_for(wire::OP_WRITE_NOFLUSH, self.dev), self.base + lba + (k * b) as u32, c)?;
        }
        Ok(())
    }
}

/// C17: GUID do tipo "dados do FerOS" como fica gravado no disco (`fer_install::gpt::FEROS_DATA_TYPE`).
pub const FEROS_DATA_TYPE: [u8; 16] = [0x6F, 0x72, 0x65, 0x46, 0x00, 0x53, 0x58, 0x4E, 0x8E, 0x46, 0x53, 0x4E, 0x45, 0x58, 0x54, 0x46];

/// C19: a ordem em que os discos sao procurados para a raiz instalada: o ATA mestre (QEMU), o NVMe e o eMMC (Surface
/// Go), por ultimo o ATA escravo (o pendrive/segundo disco de teste).
pub const ROOT_SEARCH: [u32; BLK_MAX] = [0, DEV_NVME, DEV_MMC, 1];

/// C19: a particao de dados do FerOS no primeiro disco (na ordem `ROOT_SEARCH`) que tiver uma. `(dev, inicio, setores)`.
pub(super) fn find_feros_partition() -> Option<(u32, u32, u32)> {
    ROOT_SEARCH.iter().find_map(|&dev| find_feros_partition_on(dev).map(|(a, b)| (dev, a, b)))
}

/// C17: procura no GPT do disco `dev` a particao de dados do FerOS. Devolve `(inicio, setores)`.
pub(super) fn find_feros_partition_on(dev: u32) -> Option<(u32, u32)> {
    blk_dev(dev)?;
    let mut d = RemoteDisk::attach_dev(dev).ok()?;
    let mut h = [0u8; SECTOR_SIZE];
    d.read_sector(1, &mut h).ok()?;
    if &h[0..8] != b"EFI PART" { return None; }
    let mut hc = [0u8; 92];
    hc.copy_from_slice(&h[..92]);
    let stored = u32::from_le_bytes(hc[16..20].try_into().ok()?);
    hc[16..20].fill(0);
    if crate::fs::nextfs::crc32(&hc) != stored { kprintln!("[GPT] cabecalho com CRC errado: ignorado"); return None; }
    let entries = u64::from_le_bytes(h[72..80].try_into().ok()?);
    let (n, size) = (u32::from_le_bytes(h[80..84].try_into().ok()?), u32::from_le_bytes(h[84..88].try_into().ok()?));
    if size != 128 || n == 0 || n > 256 || entries > u32::MAX as u64 { return None; }
    for i in 0..n {
        let lba = entries as u32 + i / 4;
        let mut s = [0u8; SECTOR_SIZE];
        d.read_sector(lba, &mut s).ok()?;
        let e = &s[(i % 4) as usize * 128..(i % 4) as usize * 128 + 128];
        if e[0..16] == FEROS_DATA_TYPE {
            let first = u64::from_le_bytes(e[32..40].try_into().ok()?);
            let last = u64::from_le_bytes(e[40..48].try_into().ok()?);
            if last < first || last > u32::MAX as u64 { return None; }
            return Some((first as u32, (last - first + 1) as u32));
        }
    }
    None
}
