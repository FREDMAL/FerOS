//! Autotestes executados no boot, em hardware (ou QEMU): paginas do kernel, VFS/NextFS
//! sobre o disco ATA real, e programas em Ring 3 (syscalls, ponteiros hostis, faltas).
use crate::ipc::messages::{send_bit, SVC_ROOT_MANAGER, SVC_SHELL};
use crate::runtime::{ipc, run_group, run_user_program, vfs, RootKind, Spawn};
use crate::mem::kernel_space::{self as mm, KernelFrames};
use crate::mem::paging::{translate, PAGE_SIZE};
use crate::proc::task::RunResult;
use crate::sched::engine::{DEADLOCK_VECTOR, LIVELOCK_VECTOR, ORPHAN_VECTOR};
use crate::syscall::{CAP_FS, CAP_IO, CAP_IPC, CAP_PCI, CAP_SPAWN};
use crate::fs::vfs::{DirEntry, FdTable, OpenFlags, VfsError};


unsafe extern "C" {
    fn uprog_io_probe();
    fn uprog_pci_probe();
    fn uprog_files_a();
    fn uprog_files_b();
    fn uprog_dirs();
    fn uprog_badptr();
    fn uprog_fault_read_kernel();
    fn uprog_fault_write_code();
    fn uprog_fault_exec_data();
    fn uprog_fault_exec_kernel();
    fn uprog_fault_hlt();
    fn uprog_fault_io();
    fn uprog_fault_div0();
    fn uprog_hang();
    fn uprog_rm();
    fn uprog_rm_gui();
    fn uprog_shell();
    fn uprog_nocaps();
    fn uprog_waiter();
    fn uprog_spinner();
    fn uprog_latency();
    fn uprog_threads();
    fn uprog_thread_fault();
    fn uprog_thread_orphan();
    fn uprog_thread_many();
    fn uprog_ping();
    fn uprog_pong();
    fn uprog_tree_root();
    fn uprog_tree_bomb();
    fn uprog_tree_flat();
}

pub struct Tally { pub total: u32, pub ok: u32, pub critical: u32 }

/// C27.4: um autoteste reprovado que torna inseguro seguir: a protecao de memoria do proprio kernel (W^X, guardas, NULL).
/// Os demais medem tempo ou conferem servicos; num aparelho real um deles pode falhar sem impedir o uso (no relogio sob
/// demanda com 4 processadores, "pior sono de 5 ms <= 12 ms" falha de vez em quando), e isso nao pode prender a tela em 0%.
fn is_critical(name: &str) -> bool { name.starts_with("paging:") }

/// Quantos autotestes criticos falharam neste boot.
static CRITICAL: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
pub fn critical_failures() -> u32 { CRITICAL.load(core::sync::atomic::Ordering::Relaxed) }

impl Tally {
    fn check(&mut self, name: &str, cond: bool) {
        self.total += 1;
        if cond { self.ok += 1; } else if is_critical(name) { self.critical += 1; }
        crate::platform::tela::stage_detail(6, "AUTOTESTES", self.total + 1);
        kprintln!("[TEST] {}: {}", name, if cond { "OK" } else { "FALHOU" });
        // 56% -> 96% conforme os autotestes terminam (~70 no total)
        crate::platform::bootfx::progress(56 + (self.total * 40 / 70).min(40));
    }
}

fn read_file(path: &str, buf: &mut [u8]) -> Result<usize, VfsError> {
    let mut fds = FdTable::new();
    let v = vfs();
    let fd = v.open(&mut fds, path, OpenFlags::READ_ONLY)?;
    let r = v.read(&mut fds, fd, buf);
    v.close(&mut fds, fd)?;
    r
}

/// C20: páginas livres + as que o disco em memória da raiz guardou (os arquivos que os testes gravam ficam lá; apagar
/// não devolve a página). Assim a conta de "nenhum frame vazou" continua valendo com a raiz em memória.
fn free_frames() -> usize { KernelFrames::free_count() + crate::runtime::ram_root_pages() }

/// C20: grava `size` bytes em pedaços de 16 KiB (como o Arquivos copia), confere tudo e apaga.
fn big_file_roundtrip(path: &str, size: usize) -> Result<(), VfsError> {
    let v = vfs();
    let mut fds = FdTable::new();
    let mut chunk = [0u8; 16384];
    let fill = |k: usize, c: &mut [u8; 16384]| for (i, b) in c.iter_mut().enumerate() { *b = ((k * 16384 + i) % 251) as u8 ^ (k as u8); };
    let fd = v.open(&mut fds, path, OpenFlags::CREATE_WRITE)?;
    let mut res = Ok(());
    for k in 0..size / chunk.len() {
        fill(k, &mut chunk);
        match v.write(&mut fds, fd, &chunk) { Ok(n) if n == chunk.len() => {} Ok(_) => { res = Err(VfsError::NoSpace); break; } Err(e) => { res = Err(e); break; } }
    }
    v.close(&mut fds, fd)?;
    if res.is_ok() {
        res = (|| {
            if v.stat(path)?.size != size as u64 { return Err(VfsError::Io); }
            let fd = v.open(&mut fds, path, OpenFlags::READ_ONLY)?;
            let mut want = [0u8; 16384];
            let mut r = Ok(());
            for k in 0..size / chunk.len() {
                fill(k, &mut want);
                let n = v.read(&mut fds, fd, &mut chunk)?;
                if n != chunk.len() || chunk != want { r = Err(VfsError::Io); break; }
            }
            v.close(&mut fds, fd)?;
            r
        })();
    }
    let _ = v.unlink(path);
    res
}

fn write_file(path: &str, data: &[u8]) -> Result<(), VfsError> {
    let mut fds = FdTable::new();
    let v = vfs();
    let fd = v.open(&mut fds, path, OpenFlags::CREATE_WRITE)?;
    let r = v.write(&mut fds, fd, data);
    v.close(&mut fds, fd)?;
    if r? == data.len() { Ok(()) } else { Err(VfsError::Io) }
}

fn parse_u32(b: &[u8]) -> u32 { b.iter().take_while(|c| c.is_ascii_digit()).fold(0u32, |a, c| a.wrapping_mul(10).wrapping_add((c - b'0') as u32)) }

fn fmt_u32(mut n: u32, out: &mut [u8; 10]) -> &[u8] {
    let mut i = out.len();
    if n == 0 { i -= 1; out[i] = b'0'; }
    while n > 0 { i -= 1; out[i] = b'0' + (n % 10) as u8; n /= 10; }
    &out[i..]
}

// ------------------------------------------------------------------- paging
fn paging_tests(t: &mut Tally, kroot: u64) {
    let m = KernelFrames;
    let perm = |a: u64| translate(&m, kroot, a).map(|x| x.perm);
    let (ts, _) = mm::text_range();
    let (rs, _) = mm::rodata_range();
    t.check("paging: .text e R-X", perm(ts).is_some_and(|p| p.exec && !p.write && !p.user));
    t.check("paging: .rodata e R-- NX", perm(rs).is_some_and(|p| !p.exec && !p.write && !p.user));
    t.check("paging: .data/.bss e RW- NX", perm(mm::data_start()).is_some_and(|p| p.write && !p.exec && !p.user));
    t.check("paging: pagina 0 (NULL) desmapeada", translate(&m, kroot, 0).is_none() && translate(&m, kroot, 0xFF8).is_none());
    t.check("paging: VGA 0xB8000 mapeado RW- NX", perm(0xB8000).is_some_and(|p| p.write && !p.exec));
    let (mut wx, mut user, mut pages) = (0u32, 0u32, 0u32);
    let mut a = PAGE_SIZE;
    while a < mm::kernel_end() {
        if let Some(p) = perm(a) { pages += 1; if p.write && p.exec { wx += 1; } if p.user { user += 1; } }
        a += PAGE_SIZE;
    }
    kprintln!("[PAGING] Imagem do kernel: {} paginas verificadas", pages);
    t.check("paging: nenhuma pagina do kernel e W+X", wx == 0);
    t.check("paging: nenhuma pagina do kernel e acessivel ao Ring 3", user == 0);
    let guards = mm::guard_pages();
    t.check("paging: paginas de guarda das pilhas (boot, syscall, IST1) desmapeadas",
        guards.iter().all(|&g| translate(&m, kroot, g).is_none() && translate(&m, kroot, g + PAGE_SIZE - 1).is_none()));
    t.check("paging: pagina logo apos cada guarda (a pilha) continua mapeada RW- NX",
        guards.iter().all(|&g| perm(g + PAGE_SIZE).is_some_and(|p| p.write && !p.exec && !p.user)));
    t.check("paging: janela de usuario vazia no PML4 do kernel", translate(&m, kroot, crate::mem::uaccess::USER_BASE + 0x40_0000).is_none());
}

// --------------------------------------------------------------- filesystem
fn fs_tests(t: &mut Tally, kind: RootKind) {
    // Contador de boots: prova de persistencia entre reinicializacoes (so com disco real).
    let mut buf = [0u8; 16];
    let prev = read_file("/data/boot_count", &mut buf).map(|n| parse_u32(&buf[..n])).unwrap_or(0);
    let n = prev + 1;
    let mut tmp = [0u8; 10];
    t.check("nextfs: grava contador de boots", write_file("/data/boot_count", fmt_u32(n, &mut tmp)).is_ok());
    let again = read_file("/data/boot_count", &mut buf).map(|k| parse_u32(&buf[..k])).ok();
    t.check("nextfs: relê contador gravado", again == Some(n));
    kprintln!("[NEXTFS] Boot numero {}", n);
    if kind == RootKind::NextFsDisk {
        let mut b = [0u8; 32];
        const MARK: &[u8] = b"persistente-entre-boots";
        if n > 1 {
            let got = read_file("/data/persist.txt", &mut b);
            t.check("nextfs: arquivo do boot anterior persistiu no disco", got.map(|k| &b[..k] == MARK).unwrap_or(false));
        } else {
            kprintln!("[NEXTFS] Primeiro boot deste disco: gravando /data/persist.txt");
        }
        t.check("nextfs: grava /data/persist.txt", write_file("/data/persist.txt", MARK).is_ok());
    }

    // Diretorios reais + operacoes completas pelo VFS.
    let v = vfs();
    let _ = v.unlink("/data/d1/d2/f.txt"); let _ = v.rmdir("/data/d1/d2"); let _ = v.rmdir("/data/d1");
    t.check("vfs: mkdir aninhado", v.mkdir("/data/d1").is_ok() && v.mkdir("/data/d1/d2").is_ok());
    t.check("vfs: mkdir duplicado => EEXIST", v.mkdir("/data/d1") == Err(VfsError::Exists));
    t.check("vfs: arquivo em subdiretorio", write_file("/data/d1/d2/f.txt", b"dentro de d2").is_ok());
    let mut b = [0u8; 32];
    t.check("vfs: le arquivo em subdiretorio", read_file("/data/d1/d2/f.txt", &mut b).map(|k| &b[..k] == b"dentro de d2").unwrap_or(false));
    t.check("vfs: '..' resolve lexicalmente", v.stat("/data/d1/d2/../d2/./f.txt").map(|s| s.size) == Ok(12));
    let mut ents = [DirEntry::EMPTY; 8];
    t.check("vfs: readdir lista o filho", v.readdir("/data/d1", 0, &mut ents) == Ok(1) && ents[0].name() == "d2");
    t.check("vfs: rmdir de diretorio nao vazio => ENOTEMPTY", v.rmdir("/data/d1/d2") == Err(VfsError::NotEmpty));
    t.check("vfs: unlink + rmdir limpam a arvore", v.unlink("/data/d1/d2/f.txt").is_ok() && v.rmdir("/data/d1/d2").is_ok() && v.rmdir("/data/d1").is_ok());

    // Escrita parcial / append (impossivel no NextFS v1).
    let mut fds = FdTable::new();
    let fd = v.open(&mut fds, "/data/partial.bin", OpenFlags::CREATE_WRITE).unwrap();
    let _ = v.write(&mut fds, fd, b"0123456789");
    let _ = v.lseek(&mut fds, fd, 4, 0);
    let _ = v.write(&mut fds, fd, b"XY");
    let _ = v.close(&mut fds, fd);
    t.check("nextfs: escrita parcial no meio do arquivo", read_file("/data/partial.bin", &mut b).map(|k| &b[..k] == b"0123XY6789").unwrap_or(false));
    let _ = v.unlink("/data/partial.bin");

    // C20: arquivo grande (acima dos tetos antigos: 4 MiB por arquivo no NextFS v2, 32 MiB na raiz em memória)
    let big = crate::runtime::big_file_test_bytes();
    if big > 0 {
        let t0 = crate::runtime::now_ms();
        let r = big_file_roundtrip("/data/grande.bin", big);
        let ms = crate::runtime::now_ms().wrapping_sub(t0);
        kprintln!("[NEXTFS] arquivo de {} MiB gravado, conferido e apagado em {} ms: {:?}", big >> 20, ms, r);
        t.check("nextfs: arquivo grande (acima do teto antigo) grava, le de volta e apaga", r == Ok(()));
    }

    // Segunda montagem (RamFs em /tmp) e cruzamento de montagens.
    t.check("vfs: /tmp (ramfs) leitura/escrita", write_file("/tmp/r.txt", b"em RAM").is_ok()
        && read_file("/tmp/r.txt", &mut b).map(|k| &b[..k] == b"em RAM").unwrap_or(false));
    t.check("vfs: '/tmp/..' volta para a raiz do nextfs", v.stat("/tmp/../data").map(|s| s.kind) == Ok(2));
    t.check("vfs: unlink de ponto de montagem => EBUSY", v.unlink("/tmp") == Err(VfsError::Busy));
    let mut fds2 = FdTable::new();
    let fd = v.open(&mut fds2, "/tmp/r.txt", OpenFlags::READ_ONLY).unwrap();
    t.check("vfs: umount com arquivo aberto => EBUSY", v.umount("/tmp") == Err(VfsError::Busy));
    let _ = v.close(&mut fds2, fd);
    let _ = v.unlink("/tmp/r.txt");
}

// ------------------------------------------------------------------- ring 3
struct Case { name: &'static str, desc: &'static str, entry: usize, want: RunResult }

fn expect_run(t: &mut Tally, c: &Case) {
    let free0 = free_frames();
    let r = run_user_program(c.name, c.entry);
    let frames_ok = free_frames() == free0;
    if let Ok((pid, got)) = r { kprintln!("[PROC] pid {} '{}' terminou: {:?}", pid, c.name, got); }
    t.check(c.desc, matches!(r, Ok((_, got)) if got == c.want) && frames_ok);
}

/// Endereco do Root Manager em assembly (para o grupo grafico).
pub fn rm_entry() -> usize { uprog_rm as *const () as usize }
/// Root Manager do modo grafico: lanca o Fer e depois atende como o `uprog_rm` normal.
pub fn rm_gui_entry() -> usize { uprog_rm_gui as *const () as usize }

macro_rules! entry { ($f:ident) => { $f as *const () as usize }; }

fn ring3_tests(t: &mut Tally) {
    use RunResult::{Exited, Faulted};
    let _ = (vfs().unlink("/data/shared.txt"), vfs().unlink("/tmp/a.tmp"));
    let _ = (vfs().unlink("/data/sub/f"), vfs().rmdir("/data/sub"));

    // O kernel precisa sobreviver a TODAS estas faltas e continuar executando.
    let faults = [
        Case { name: "fault_read_kernel", desc: "ring3: ler memoria do kernel => #PF, processo morto, sem vazar frames", entry: entry!(uprog_fault_read_kernel), want: Faulted(14) },
        Case { name: "fault_write_code", desc: "ring3: escrever no proprio codigo (W^X) => #PF, sem vazar frames", entry: entry!(uprog_fault_write_code), want: Faulted(14) },
        Case { name: "fault_exec_data", desc: "ring3: executar codigo valido em pagina de dados (NX) => #PF, sem vazar frames", entry: entry!(uprog_fault_exec_data), want: Faulted(14) },
        Case { name: "fault_exec_kernel", desc: "ring3: executar codigo do kernel => #PF, sem vazar frames", entry: entry!(uprog_fault_exec_kernel), want: Faulted(14) },
        Case { name: "fault_hlt", desc: "ring3: instrucao privilegiada (hlt) => #GP, sem vazar frames", entry: entry!(uprog_fault_hlt), want: Faulted(13) },
        Case { name: "fault_io", desc: "ring3: acesso a porta de E/S (in) => #GP, sem vazar frames", entry: entry!(uprog_fault_io), want: Faulted(13) },
        Case { name: "fault_div0", desc: "ring3: divisao por zero => #DE, sem vazar frames", entry: entry!(uprog_fault_div0), want: Faulted(0) },
        Case { name: "hang", desc: "ring3: loop infinito => watchdog do timer mata o processo, sem vazar frames", entry: entry!(uprog_hang), want: Faulted(crate::runtime::WATCHDOG_VECTOR) },
    ];
    for c in &faults { expect_run(t, c); }

    expect_run(t, &Case { name: "files_a", desc: "ring3: files_a (open/write/read, 2 fds abertos ao sair) sem vazar frames", entry: entry!(uprog_files_a), want: Exited(0) });
    t.check("ring3: descritores abertos por A foram fechados pelo kernel na saida",
        vfs().mount_refs("/") == Some(0) && vfs().mount_refs("/tmp") == Some(0));
    t.check("ring3: A criou /tmp/a.tmp (ramfs) e /data/shared.txt (16 bytes)",
        vfs().stat("/tmp/a.tmp").is_ok() && vfs().stat("/data/shared.txt").map(|s| s.size) == Ok(16));
    expect_run(t, &Case { name: "files_b", desc: "ring3: files_b (fd e offset proprios, nao ve fd de A, getpid) sem vazar frames", entry: entry!(uprog_files_b), want: Exited(0) });
    expect_run(t, &Case { name: "dirs", desc: "ring3: dirs (mkdir/stat/fstat/lseek/read/readdir/rmdir/unlink) sem vazar frames", entry: entry!(uprog_dirs), want: Exited(0) });
    expect_run(t, &Case { name: "badptr", desc: "ring3: badptr (9 chamadas hostis => EFAULT/EINVAL/ENOSYS) sem vazar frames", entry: entry!(uprog_badptr), want: Exited(0) });
    let _ = vfs().unlink("/tmp/a.tmp");
}


// ----------------------------------------------------------- IPC + Root Manager
const PUBLIC_CONTENT: &[u8] = b"conteudo publico";
const SECRET_CONTENT: &[u8] = b"SEGREDO-NAO-VAZAR";

fn clean_policy_tree() {
    let v = vfs();
    for f in ["/public/readme.txt", "/public/sub/inner.txt", "/system/shadow_passwords"] { let _ = v.unlink(f); }
    for d in ["/public/sub", "/public", "/system"] { let _ = v.rmdir(d); }
}

fn seed_policy_tree() -> bool {
    let v = vfs();
    for d in ["/public", "/public/sub", "/system"] {
        if !matches!(v.mkdir(d), Ok(()) | Err(VfsError::Exists)) { return false; }
    }
    write_file("/public/readme.txt", PUBLIC_CONTENT).is_ok()
        && write_file("/public/sub/inner.txt", PUBLIC_CONTENT).is_ok()
        && write_file("/system/shadow_passwords", SECRET_CONTENT).is_ok()
}

fn ipc_tests(t: &mut Tally) {
    use RunResult::{Exited, Faulted};
    clean_policy_tree();
    t.check("ipc: prepara /public (leitura liberada) e /system (segredo)", seed_policy_tree());
    let lite0 = crate::runtime::lite_syscalls();

    let rm = Spawn { name: "root_manager", entry: entry!(uprog_rm), ipc_id: SVC_ROOT_MANAGER,
        caps: CAP_FS | CAP_IPC, send_mask: send_bit(SVC_SHELL), image: None };
    let shell = Spawn { name: "shell", entry: entry!(uprog_shell), ipc_id: SVC_SHELL,
        caps: CAP_IPC, send_mask: send_bit(SVC_ROOT_MANAGER), image: None };

    let free0 = free_frames();
    let r = run_group(&[rm, shell]);
    let res: [Option<RunResult>; 2] = match &r {
        Ok(g) => [g[0].map(|f| f.result), g[1].map(|f| f.result)],
        Err(_) => [None, None],
    };
    if let Ok(g) = &r { for f in g.iter().flatten() { kprintln!("[PROC] pid {} '{}' terminou: {:?}", f.pid, f.name, f.result); } }
    t.check("ipc: Root Manager e Shell (Ring 3) trocam mensagens e terminam com sucesso", res == [Some(Exited(0)), Some(Exited(0))]);
    t.check("ipc: nenhum frame vazou apos o grupo", free_frames() == free0);
    t.check("ipc: endpoints removidos ao encerrar os processos", ipc().pending(1).is_err() && ipc().pending(2).is_err());
    t.check("ipc: descritores do Root Manager fechados na saida", vfs().mount_refs("/") == Some(0));
    let mut b = [0u8; 32];
    t.check("ipc: segredo em /system continua intacto", read_file("/system/shadow_passwords", &mut b).map(|k| &b[..k] == SECRET_CONTENT).unwrap_or(false));
    clean_policy_tree();

    expect_spawn(t, "ipc: processo sem capabilities => EACCES em arquivos e IPC, console e getpid ok",
        Spawn { name: "nocaps", entry: entry!(uprog_nocaps), ipc_id: 0, caps: 0, send_mask: 0, image: None }, Exited(0));
    expect_spawn(t, "ipc: recv sem remetente => deadlock detectado e processo encerrado (sem travar)",
        Spawn { name: "waiter", entry: entry!(uprog_waiter), ipc_id: 1, caps: CAP_IPC, send_mask: 0, image: None }, Faulted(DEADLOCK_VECTOR));

    // C3.131: a interface (CAP_FB) dorme 5 ms vinte vezes enquanto um processo de fundo gira. Com a prioridade, o tick
    // que a acorda toma o processador do processo de fundo: o pior sono fica perto de 5 ms (antes: ate o quantum, 20 ms).
    let spin = Spawn { name: "spinner", entry: entry!(uprog_spinner), ipc_id: 0, caps: 0, send_mask: 0, image: None };
    let gui = Spawn { name: "latency", entry: entry!(uprog_latency), ipc_id: 0, caps: crate::syscall::CAP_FB, send_mask: 0, image: None };
    let r = run_group(&[spin, gui]);
    let worst = match &r { Ok(g) => match g[1].map(|f| f.result) { Some(Exited(ms)) => ms as u32, _ => 999 }, Err(_) => 999 };
    kprintln!("[SCHED] C3.131: pior sono de 5 ms da interface com um processo de fundo girando: {} ms", worst);
    t.check("sched: a interface acorda na hora mesmo com processo de fundo girando (pior sono de 5 ms <= 12 ms)",
        worst <= 12 && matches!(&r, Ok(g) if g[0].map(|f| f.result) == Some(Exited(0))));

    // C3.134: threads no kernel (mesmo espaco de enderecos, entradas proprias no escalonador)
    let free0 = free_frames();
    expect_spawn(t, "thread: cria, roda junto, divide a memoria, sai com codigo e thread_join recolhe (7*7 = 49)",
        Spawn { name: "threads", entry: entry!(uprog_threads), ipc_id: 0, caps: 0, send_mask: 0, image: None }, Exited(0));
    expect_spawn(t, "thread: falta numa thread derruba o processo inteiro (#PF)",
        Spawn { name: "thr_fault", entry: entry!(uprog_thread_fault), ipc_id: 0, caps: 0, send_mask: 0, image: None }, Faulted(14));
    expect_spawn(t, "thread: a principal sai com uma thread girando => o processo termina com o codigo da principal",
        Spawn { name: "thr_orphan", entry: entry!(uprog_thread_orphan), ipc_id: 0, caps: 0, send_mask: 0, image: None }, Exited(5));
    expect_spawn(t, "thread: tabela cheia => EAGAIN (31 threads alem da principal) e todas param na saida",
        Spawn { name: "thr_many", entry: entry!(uprog_thread_many), ipc_id: 0, caps: 0, send_mask: 0, image: None }, Exited((crate::sched::engine::MAX_PROCS - 1) as u8));
    t.check("thread: nenhum frame vazou e a tabela do escalonador voltou vazia", free_frames() == free0);
    // C3.135: send/recv/console dos testes acima sairam sem a trava global (o resultado conferido e o mesmo de antes)
    t.check("travas finas: console e IPC dos processos atendidos sem a trava global", crate::runtime::lite_syscalls() > lite0);

    let free0 = free_frames();
    let ping = Spawn { name: "ping", entry: entry!(uprog_ping), ipc_id: 2, caps: CAP_IPC, send_mask: send_bit(1), image: None };
    let pong = Spawn { name: "pong", entry: entry!(uprog_pong), ipc_id: 1, caps: CAP_IPC, send_mask: send_bit(2), image: None };
    let r = run_group(&[pong, ping]);
    let both = matches!(&r, Ok(g) if g[0].map(|f| f.result) == Some(Faulted(LIVELOCK_VECTOR)) && g[1].map(|f| f.result) == Some(Faulted(LIVELOCK_VECTOR)));
    t.check("ipc: ping-pong infinito => teto de trocas de contexto encerra o grupo", both && free_frames() == free0);

    let free0 = free_frames();
    let dup = [Spawn { name: "a", entry: entry!(uprog_waiter), ipc_id: 1, caps: CAP_IPC, send_mask: 0, image: None },
               Spawn { name: "b", entry: entry!(uprog_waiter), ipc_id: 1, caps: CAP_IPC, send_mask: 0, image: None }];
    let bad_id = [Spawn { name: "c", entry: entry!(uprog_waiter), ipc_id: 40, caps: CAP_IPC, send_mask: 0, image: None }];
    let bad_entry = [Spawn::plain("d", 0x1234)];
    t.check("ipc: run_group rejeita endpoint duplicado, id >= 32, entrada fora do blob e grupo vazio",
        matches!(run_group(&dup), Err(VfsError::InvalidArgument))
        && matches!(run_group(&bad_id), Err(VfsError::InvalidArgument))
        && matches!(run_group(&bad_entry), Err(VfsError::InvalidArgument))
        && matches!(run_group(&[]), Err(VfsError::InvalidArgument))
        && free_frames() == free0);
}

fn tree_tests(t: &mut Tally) {
    use RunResult::{Exited, Faulted};
    clean_policy_tree();
    t.check("arvore: prepara /public/readme.txt", seed_policy_tree());

    // Raiz -> meio -> folha: delegacao por subconjunto, revogacao em cascata, orfaos mortos com o pai.
    let free0 = free_frames();
    let root = Spawn { name: "tree_root", entry: entry!(uprog_tree_root), ipc_id: 1,
        caps: CAP_FS | CAP_IPC | CAP_SPAWN, send_mask: 0, image: None };
    let r = run_group(&[root]);
    if let Ok(g) = &r { for f in g.iter().flatten() { kprintln!("[PROC] pid {} '{}' terminou: {:?}", f.pid, f.name, f.result); } }
    let res = r.as_ref().ok().map(|g| [g[0].map(|f| f.result), g[1].map(|f| f.result), g[2].map(|f| f.result), g[3].map(|f| f.result)]);
    t.check("arvore: raiz delega a um filho e a um neto, recusa escalada/destino/profundidade e revoga em cascata",
        res.is_some_and(|x| x[0] == Some(Exited(0))));
    t.check("arvore: ao sair, a raiz leva consigo o filho e o neto (orfaos)",
        res == Some([Some(Exited(0)), Some(Faulted(ORPHAN_VECTOR)), Some(Faulted(ORPHAN_VECTOR)), None]));
    t.check("arvore: nenhum frame vazou", free_frames() == free0);
    t.check("arvore: endpoints dos filhos removidos", (1..32).all(|id| ipc().pending(id).is_err()));
    t.check("arvore: descritores fechados", vfs().mount_refs("/") == Some(0));

    // Profundidade: 5 processos (0..=4), o mais fundo recebe EAGAIN e sai; os demais ficam em deadlock.
    let free0 = free_frames();
    let bomb = Spawn { name: "tree_bomb", entry: entry!(uprog_tree_bomb), ipc_id: 1, caps: CAP_IPC | CAP_SPAWN, send_mask: 0, image: None };
    let r = run_group(&[bomb]);
    let (mut n, mut ok, mut dead) = (0, 0, 0);
    if let Ok(g) = &r { for f in g.iter().flatten() { n += 1; if f.result == Exited(0) { ok += 1 } if f.result == Faulted(DEADLOCK_VECTOR) { dead += 1 } } }
    t.check("arvore: profundidade limitada a 5 niveis (1 sai pelo limite, 4 em deadlock)", (n, ok, dead) == (5, 1, 4));
    t.check("arvore: nenhum frame vazou apos a cadeia", free_frames() == free0);

    // Largura: o grupo tem MAX_PROCESSES processos (C3.134: as outras entradas sao para threads); o pai cria MAX_PROCESSES - 1 filhos e o seguinte recebe EAGAIN.
    let free0 = free_frames();
    let flat = Spawn { name: "tree_flat", entry: entry!(uprog_tree_flat), ipc_id: 1, caps: CAP_IPC | CAP_SPAWN, send_mask: 0, image: None };
    let r = run_group(&[flat]);
    let orphans = r.as_ref().ok().map_or(0, |g| g.iter().flatten().filter(|f| f.result == Faulted(ORPHAN_VECTOR)).count());
    t.check("arvore: limite de processos do grupo => EAGAIN e filhos orfaos encerrados",
        r.as_ref().ok().is_some_and(|g| g[0].map(|f| f.result) == Some(Exited(0))) && orphans == crate::sched::engine::MAX_PROCESSES - 1);
    t.check("arvore: nenhum frame vazou apos a largura", free_frames() == free0);
    clean_policy_tree();
}

/// Driver de disco em Ring 3: o NextFS ja o usou para montar/gravar; as portas sao so as do ATA (C19: o NVMe/eMMC vem por
/// CAP_PCI/CAP_DMA/CAP_DISKHW, so dele).
fn disk_tests(t: &mut Tally, kind: RootKind) {
    use RunResult::Exited;
    let s = crate::runtime::disk_stats();
    kprintln!("[DISK] driver vivo: {} | leituras {} | escritas {} | setores {}", s.alive, s.reads, s.writes, s.sectors);
    let (trips, carried) = crate::runtime::disk_batch_totals();
    kprintln!("[DISK] C22: {} idas ao driver levaram {} setores ({}.{} por ida; antes 1)", trips, carried,
        if trips > 0 { carried / trips } else { 0 }, if trips > 0 { carried * 10 / trips % 10 } else { 0 });
    if let Some(j) = crate::runtime::journal_stats() {
        let (h, m) = (j.hits, j.misses);
        kprintln!("[DISK] cache de setores: {} acertos, {} erros ({}% das leituras sem ir ao driver)", h, m, if h + m > 0 { h * 100 / (h + m) } else { 0 });
        kprintln!("[DISK] C22.8 journal: {} transacoes, {} setores, {} FLUSH CACHE, {} barreiras do NextFS sem ida ao disco", j.commits, j.committed_sectors, j.flushes, j.barriers);
    }
    t.check("disco: com NextFS na raiz o driver ATA (Ring 3) esta vivo; o kernel nao tem ATA proprio", kind != RootKind::NextFsDisk || s.alive);
    if kind == RootKind::NextFsDisk {
        t.check("disco: o NextFS leu e gravou setores atraves do driver Ring 3", s.reads > 0 && s.writes > 0 && s.sectors > 0);
    }
    let probe = |caps| Spawn { name: "io_probe", entry: entry!(uprog_io_probe), ipc_id: 0, caps, send_mask: 0, image: None };
    expect_spawn(t, "disco: sem CAP_IO nenhuma porta (nem a do ATA) nem drv_wait", probe(CAP_FS), Exited(0));
    expect_spawn(t, "disco: com CAP_IO so as portas do ATA (teclado, 8042, PIC e largura 4 negados) e drv_wait so do driver", probe(CAP_FS | CAP_IO), Exited(0));
    let s2 = crate::runtime::disk_stats();
    t.check("disco: o driver continua vivo depois das sondas", s2.alive == s.alive);
}

/// PCI/MMIO para drivers em Ring 3. O dispositivo real do teste e o VGA padrao do QEMU (1234:1111, BAR2 = registradores).
fn pci_tests(t: &mut Tally) {
    use RunResult::Exited;
    let probe = |caps| Spawn { name: "pci_probe", entry: entry!(uprog_pci_probe), ipc_id: 0, caps, send_mask: 0, image: None };
    expect_spawn(t, "pci: sem CAP_PCI tudo negado (lista, configuracao e mmio_map)", probe(CAP_FS), Exited(0));
    match crate::runtime::pci_find(0x1234, 0x1111) {
        Some(b) => {
            kprintln!("[PCI] VGA do QEMU em {:02x}:{:02x}.{}", b >> 8, (b >> 3) & 31, b & 7);
            expect_spawn(t, "pci: com CAP_PCI so a lista (BAR0=framebuffer negada), BAR2 mapeada sem cache e lida do Ring 3", probe(CAP_FS | CAP_PCI), Exited(0));
        }
        None => kprintln!("[PCI] sem VGA padrao do QEMU: autoteste com dispositivo real pulado (so o de negacao rodou)"),
    }
}

fn expect_spawn(t: &mut Tally, desc: &str, sp: Spawn, want: RunResult) {
    let free0 = free_frames();
    let r = run_group(&[sp]);
    if let Ok(g) = &r { if let Some(f) = g[0] { kprintln!("[PROC] pid {} '{}' terminou: {:?}", f.pid, f.name, f.result); } }
    t.check(desc, matches!(&r, Ok(g) if g[0].map(|f| f.result) == Some(want)) && free_frames() == free0);
}

// C14: fora de linha — com LTO o quadro desta fase (dezenas de KiB) seria
// absorvido por `init::kernel_main`, que nunca retorna, e ficaria preso na pilha de boot.
#[inline(never)]
pub fn run(kind: RootKind, kroot: u64) -> (u32, u32) {
    let mut t = Tally { total: 0, ok: 0, critical: 0 };
    let frames0 = free_frames();
    kprintln!("[MM] Pool de frames: {} livres de {}", frames0, KernelFrames::capacity());
    // C27.4: nenhum grupo de teste prende o boot; o mais longo (loop infinito contra o vigia) leva ~1 s
    crate::runtime::GROUP_LIMIT_MS.store(5_000, core::sync::atomic::Ordering::Relaxed);
    paging_tests(&mut t, kroot);
    fs_tests(&mut t, kind);
    ring3_tests(&mut t);
    ipc_tests(&mut t);
    tree_tests(&mut t);
    disk_tests(&mut t, kind);
    pci_tests(&mut t);
    let ((bp, bs), (kp, ks)) = (crate::arch::x86_64::cpu::boot_stack_peak(), crate::arch::x86_64::cpu::kernel_stack_peak());
    kprintln!("[STACK] pico de uso: pilha de boot {} de {} bytes; pilha de syscall {} de {} bytes", bp, bs, kp, ks);
    t.check("stack: pico da pilha de boot abaixo de 75% (longe da guarda)", bp < bs / 4 * 3);
    t.check("stack: pico da pilha de syscall abaixo de 75% (longe da guarda)", kp < ks / 4 * 3);
    t.check("mm: nenhum frame vazou em todos os processos", free_frames() == frames0);
    crate::runtime::GROUP_LIMIT_MS.store(0, core::sync::atomic::Ordering::Relaxed);
    CRITICAL.store(t.critical, core::sync::atomic::Ordering::Relaxed);
    (t.ok, t.total)
}
