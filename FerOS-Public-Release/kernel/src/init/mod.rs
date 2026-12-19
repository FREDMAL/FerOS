//! Sequência de inicialização do kernel completo FerOS (x86_64).
//!
//! Migrada do `main.rs` legado (C3.201): console, framebuffer, memória,
//! GDT/IDT/SYSCALL, timer, SMP, drivers em Ring 3, sistemas de arquivos,
//! autotestes e, por fim, o grupo gráfico (Root Manager + shell Fer).

use crate::arch::x86_64::cpu;
use crate::arch::x86_64::smp_hw;
use crate::boot::{bootmap, mbinfo};
use crate::diag::{benchmark, selftest};
use crate::ipc::messages as ipc;
use crate::mem::{kernel_space, paging};
use crate::platform::{bootfx, devices, serial, tela};
use crate::proc::image;
use crate::ring0;
use crate::runtime;
use crate::sched::{engine, smp};
use crate::syscall;

/// Entrada do kernel completo, chamada pela imagem de boot da arquitetura
/// (`boot/x86_64`) depois do preflight C13. Nunca retorna.
pub fn kernel_main(multiboot_info: u32) -> ! {
    // C3.129: o BSP pega a trava global do kernel e so a solta para entrar em Ring 3 ou dormir no `hlt`.
    smp::BKL.acquire(0);
    serial::init();
    kprintln!("\n========================================");
    kprintln!("       FerOS Kernel v0.25.0 (C14)");
    kprintln!("       x86_64 Long Mode ativo");
    kprintln!("       Boot Multiboot2: OK");
    kprintln!("========================================");
    let mb = runtime::multiboot_info_slice(multiboot_info);
    bootmap::init(mb);
    let fb = mb.and_then(mbinfo::framebuffer);
    match fb {
        Some(fb) => kprintln!("[FB] {}x{}x{} pitch={} addr={:#x} (R@{} G@{} B@{})", fb.width, fb.height, fb.bpp, fb.pitch, fb.addr, fb.red_pos, fb.green_pos, fb.blue_pos),
        None => kprintln!("[FB] sem framebuffer RGB 32 bpp (so serial/VGA texto)"),
    }
    runtime::set_framebuffer(fb);
    match fb {
        Some(f) => kprintln!("[PANEL] modo ativo do firmware: {}x{} @ framebuffer; EDID do painel ainda nao lido (resolucao nativa desconhecida)", f.width, f.height),
        None => kprintln!("[PANEL] sem modo de video entregue pelo firmware; painel nao identificado"),
    }
    runtime::intel_display_probe();
    let fbw = runtime::init_fb_window();
    if fbw != 0 { kprintln!("[FB] abertura grafica da GPU: janela de {} MiB para o Ring 3 (CAP_FB)", fbw >> 20); }
    let (nxe, smep) = unsafe { cpu::enable_cpu_protections() };
    let pat = unsafe { cpu::enable_pat_wc() };
    paging::FB_WC.store(pat, core::sync::atomic::Ordering::Relaxed);
    kprintln!("[CPU] framebuffer do Ring 3: {}", if pat { "write-combining (PAT)" } else { "sem cache (CPU sem PAT)" });
    let sse = unsafe { cpu::enable_sse() };
    kprintln!("[CPU] x87/SSE para Ring 3: {} (kernel sem SSE; XMM salvo por processo com fxsave)", if sse { "ligado" } else { "INDISPONIVEL" });
    let (pool_frames, pool_auto) = unsafe { kernel_space::init_pool(mb, multiboot_info as u64) };
    kprintln!("[MM] RAM: pool de frames {} MiB ({})",
        pool_frames * 4 / 1024, if pool_auto { "C3.128: toda a RAM livre do mapa GRUB menos reservas EFI Runtime, kernel, modulos e MBI" } else { "fallback .bss: mapa EFI ausente/ambiguo ou RAM insuficiente" });
    {
        // C16: o pool real descrito pelo modelo de zonas (C13) e conferido pelo modelo de DMA (C9) nos blocos contiguos
        let (z, free) = kernel_space::KernelFrames::zones();
        kprintln!("[MM] zonas (modelo C13): DMA16 {} MiB, DMA32 {} MiB, normal {} MiB; livres {} / {} / {} MiB; blocos DMA so abaixo de 4 GiB",
            z.dma16_bytes >> 20, z.dma32_bytes >> 20, z.normal_bytes >> 20, free[0] >> 8, free[1] >> 8, free[2] >> 8);
    }
    // C3.71: auditoria defensiva das entradas de memória entregues pelo GRUB/Multiboot2.
    // Não presume que este mapa seja o mapa UEFI bruto e não altera nenhuma região.
    if let Some(info) = mb {
        // C3.84: classificar descritor EFI e seus atributos sem alterar a regiao.
        // O alvo vem do relatorio real do Surface Go; diagnostico, nunca permissao.
        let efi = mbinfo::efi_mmap_audit(info, 0x8bcde000, 0x200000);
        kprintln!("[EFI-C384] tags={} efi_bs={} descriptor_size={} version={} descriptors={} trailing={} malformed={} intersecting={}",
            efi.tags, efi.boot_services_tags, efi.descriptor_size, efi.descriptor_version,
            efi.descriptors, efi.trailing_bytes, efi.malformed_tags, efi.intersecting);
        if efi.intersecting > 0 {
            kprintln!("[EFI-C384] primeiro descritor: type={} start={:#x} end={:#x} attributes={:#x}; type 5/6 ou EFI_MEMORY_RUNTIME exige preservar", efi.first_intersection_type, efi.first_intersection_start, efi.first_intersection_end, efi.first_intersection_attributes);
        } else {
            kprintln!("[EFI-C384] sem descritor EFI sobreposto (tag ausente ou sem correspondencia); manter faixa 0x8bcde000..0x8bede000 BLOQUEADA");
        }
        if efi.malformed_tags != 0 || efi.trailing_bytes != 0 || efi.tags > 1 {
            kprintln!("[EFI-C384] ATENCAO: dados EFI incompletos, malformados ou multiplas tags; nenhum uso permitido");
        }
        let mut entries = [(0u64, 0u64, 0u32); 64];
        let n = mbinfo::mmap_entries(info, &mut entries);
        if let Some(a) = mbinfo::mmap_audit(info) {
            kprintln!("[MMAP-C375] tags={} entry_size={} version={} entradas={} bytes_residuais={} tipos_desconhecidos={} bytes_desconhecidos={:#x}",
                a.tags, a.entry_size, a.version, a.entries, a.trailing_bytes, a.unknown_entries, a.unknown_bytes);
            if a.tags > 1 { kprintln!("[MMAP-C375] ATENCAO: multiplas tags mmap; origem precisa ser reconciliada antes de qualquer uso" ); }
            if a.trailing_bytes != 0 { kprintln!("[MMAP-C375] ATENCAO: payload mmap possui bytes residuais fora de entradas completas"); }
        } else { kprintln!("[MMAP-C375] INDISPONIVEL: nenhuma tag mmap estruturalmente valida foi encontrada"); }
        let mut counts = [0usize; 6];
        let mut malformed = 0usize;
        let mut overlaps = 0usize;
        for i in 0..n {
            let (base, len, ty) = entries[i];
            if len == 0 || base.checked_add(len).is_none() { malformed += 1; continue; }
            let end = base + len;
            let slot = (ty as usize).min(5); counts[slot] += 1;
            kprintln!("[MMAP-C371] #{} base={:#018x} end={:#018x} len={:#x} type={}", i, base, end, len, ty);
            for j in 0..i {
                let (ob, ol, _) = entries[j];
                if let Some(oe) = ob.checked_add(ol) { if base < oe && ob < end { overlaps += 1; } }
            }
        }
        kprintln!("[MMAP-C371] resumo entradas={} tipo1_RAM={} tipo2_reservada={} tipo3_ACPI_reclaim={} tipo4_ACPI_NVS={} outros={} malformadas={} sobreposicoes={}", n, counts[1], counts[2], counts[3], counts[4], counts[0]+counts[5], malformed, overlaps);
        if n == 0 { kprintln!("[MMAP-C371] INDISPONIVEL: GRUB não forneceu tag Multiboot2 mmap válida"); }
    } else { kprintln!("[MMAP-C371] INDISPONIVEL: ponteiro Multiboot2 ausente"); }
    let kroot = unsafe { kernel_space::init_kernel_paging(fb.map(|f| (f.addr, f.size_bytes()))) };
    // Animacao de boot do kernel: a partir daqui o framebuffer esta mapeado no kernel.
    if let Some(f) = fb { if f.addr >= 1 << 30 && !bootfx::fb_mappable(f.addr, f.size_bytes()) { kprintln!("[BOOTFX] framebuffer fora do alcance mapeavel"); } else { unsafe { bootfx::start(f); } } }
    bootfx::progress(8);
    if let Some(info) = mb {
        let n = unsafe { kernel_space::map_modules(info) };
        if n > 0 { kprintln!("[MM] modulos acima de 1 GiB: {} MiB mapeados (so leitura)", n >> 20); }
    }
    tela::stage(1, "ACPI");
    unsafe { runtime::init_acpi(mb); }
    kprintln!("[PAGING] CR3={:#x}: kernel remapeado em 4 KiB com W^X; NXE={} SMEP={}", kroot, nxe, smep);
    tela::stage(2, "PROCESSADOR");
    unsafe { cpu::init_gdt_tss(); }
    kprintln!("[GDT] GDT + TSS carregados (RSP0 e IST1 configurados).");
    bootfx::progress(14);
    unsafe { cpu::init_idt(); }
    kprintln!("[IDT] IDT carregada: excecoes 0..31 tratadas (IST1 para #DF/NMI/#MC).");
    bootfx::progress(20);
    // C27.4 (teste): uma espuria do PIC (0x27), um vetor sem dono do firmware (0x91) e uma NMI nao podem derrubar o boot
    if mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.test.stray=1")) {
        unsafe { core::arch::asm!("int 0x27", "int 0x91", "int 2"); }
        kprintln!("[IRQ] teste: 0x27, 0x91 e NMI sem dono atendidas; o boot segue");
    }
    unsafe { cpu::init_syscall(); }
    kprintln!("[SYSCALL] STAR/LSTAR/FMASK configurados.");
    bootfx::progress(26);
    unsafe { cpu::init_pic_pit(runtime::TIMER_HZ); }
    kprintln!("[TIMER] PIC remapeado (0x20), PIT a {} Hz; watchdog de {} tick(s) por processo.", runtime::TIMER_HZ, runtime::WATCHDOG_TICKS);
    // C3.123: preempcao por timer (quantum de engine::DEFAULT_QUANTUM_TICKS ticks); `fer.preempt=0` volta ao cooperativo
    if mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.preempt=0")) { engine::PREEMPT_ENABLED.store(false, core::sync::atomic::Ordering::Relaxed); }
    kprintln!("[SCHED] preempcao por timer: {} (quantum {} ms)", if engine::PREEMPT_ENABLED.load(core::sync::atomic::Ordering::Relaxed) { "LIGADA" } else { "desligada (fer.preempt=0)" },
        engine::DEFAULT_QUANTUM_TICKS as u32 * 1000 / runtime::TIMER_HZ);
    // C22.9: pede desempenho ao processador (antes: a frequencia que o firmware deixou); os auxiliares repetem ao ligar
    runtime::cpufreq::init_bsp(mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.cpufreq=0")), mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.cpufreq=max")));
    // C22.9: repouso fundo (MWAIT C6) em vez de `hlt` (o tablet esquentava parado); `fer.cstate=1` volta ao `hlt`
    let cstate = [(1u32, "fer.cstate=1"), (2, "fer.cstate=2"), (3, "fer.cstate=3"), (6, "fer.cstate=6"), (7, "fer.cstate=7"), (8, "fer.cstate=8"), (10, "fer.cstate=10")]
        .into_iter().find(|(_, w)| mb.is_some_and(|m| mbinfo::cmdline_has(m, w))).map_or(6, |(d, _)| d);
    runtime::cidle::init(cstate);
    tela::stage(3, "NUCLEOS E RELOGIO");
    // C3.129: os outros processadores (o PIT ja conta: calibra o timer da APIC e mede os atrasos do INIT/SIPI)
    let cpus = unsafe { runtime::init_smp(mb, multiboot_info as u64) };
    kprintln!("[SMP] kernel em {} processador(es); trava global do kernel, processos em paralelo", cpus);
    // C3.133: relogio sob demanda (TSC-deadline) depois da calibracao (que usa o PIT)
    unsafe { runtime::init_tickless(mb); }
    bootfx::progress(32);
    devices::vga_clear();
    devices::vga_write_at(0, 0, "FerOS v0.25.0 - Ring 3 / VFS / NextFS v2 / IPC / GUI", 0x0f);
    runtime::record_boot(mb);
    // C27.4 (teste): a tela de parada, sem serial
    if mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.test.panic=1")) { panic!("teste da tela de parada (fer.test.panic=1)"); }
    tela::stage(4, "DISCO");
    start_disk_driver(mb);
    bootfx::progress(44);
    tela::stage(5, "ARQUIVOS");
    let kind = runtime::init_filesystems();
    ring0::init();
    bootfx::progress(56);
    let skip_tests = mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.selftest=0"));
    // Diagnostico: permite abrir a interface mesmo quando algum autoteste
    // nao especifico falha em hardware real. O caminho normal continua bloqueando.
    let force_gui = mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.gui.force=1"));
    let (ok, total) = if skip_tests { kprintln!("[FER] Autotestes pulados (fer.selftest=0)."); (0, 0) } else { selftest::run(kind, kroot) };
    if !skip_tests { kprintln!("[FER] SELFTEST COMPLETE: {}/{}", ok, total); }
    // H1: baseline somente leitura, depois dos autotestes e antes de iniciar a GUI.
    if !skip_tests { benchmark::run_boot_baseline(); } else { kprintln!("[H1] SKIPPED fer.selftest=0"); }
    let critical = selftest::critical_failures();
    let strict = mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.selftest.strict=1"));
    if skip_tests {
        devices::vga_write_at(2, 0, "SELFTEST: PULADO", 0x0f);
    } else if ok == total {
        kprintln!("[FER] TODOS OS TESTES PASSARAM");
        devices::vga_write_at(2, 0, "SELFTEST: TODOS OS TESTES PASSARAM", 0x0a);
    } else {
        kprintln!("[FER] HA FALHAS NOS TESTES");
        devices::vga_write_at(2, 0, "SELFTEST: HA FALHAS (ver serial)", 0x0c);
    }
    bootfx::finish();
    // C27.4: so uma falha critica (protecao de memoria do kernel) segura a interface. Antes qualquer uma segurava, ate um
    // teste de tempo, e o aviso so saia no serial: no Surface Go a tela ficava em 0% para sempre.
    if ok == total || force_gui || (critical == 0 && !strict) {
        if force_gui && ok != total {
            kprintln!("[FER] AVISO: iniciando a interface por fer.gui.force=1 apesar de {}/{} autotestes aprovados.", ok, total);
        } else if ok != total {
            kprintln!("[FER] AVISO: {} de {} autotestes falharam, nenhum critico: a interface inicia assim mesmo (fer.selftest.strict=1 volta a bloquear).", total - ok, total);
        }
        tela::stage(7, "INTERFACE");
        start_gui(mb);
        let has_gui = mb.is_some_and(|m| mbinfo::module(m, "gui", u32::MAX).is_some());
        tela::fatal(if has_gui { "A INTERFACE NAO ESTA RODANDO" } else { "FIM DOS AUTOTESTES (SEM INTERFACE)" });
    } else {
        kprintln!("[FER] Interface bloqueada porque houve falha nos autotestes. Para diagnostico, use fer.gui.force=1 no cmdline.");
        tela::fatal("AUTOTESTE CRITICO FALHOU");
    }
    cpu::halt_forever()
}

/// C21: as palavras aceitas no cmdline para o teste de auto-recuperação do disco.
fn alloc_free_word(n: u32) -> &'static str { match n { 40 => "fer.test.disk_crash=40", 400 => "fer.test.disk_crash=400", _ => "fer.test.disk_crash=4000" } }

/// O driver ATA roda em Ring 3: o GRUB o entrega como modulo `disk` (NXIMG1). Sem ele (ou sem disco) a raiz vira RamFs.
#[inline(never)]
fn start_disk_driver(mb: Option<&'static [u8]>) {
    // C22.8: IOMMU antes dos drivers com DMA (o disk-svc é o primeiro a ligar bus-master)
    if mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.iommu=1")) { runtime::iommu_init(); }
    const MAX_MODULE: u32 = 256 << 10;
    let Some(m) = mb.and_then(|m| mbinfo::module(m, "disk", MAX_MODULE)) else {
        kprintln!("[DISK] modulo 'disk' ausente: sem driver de disco (o kernel nao tem ATA proprio); raiz sera RamFs.");
        return;
    };
    if !kernel_space::reachable(m.start as u64, m.end as u64) { kprintln!("[DISK] modulo em {:#x}, fora do alcance do kernel; ignorado.", m.start); return; }
    let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(m.start as *const u8, (m.end - m.start) as usize) };
    kprintln!("[DISK] modulo 'disk' {} bytes; iniciando o driver em Ring 3...", bytes.len());
    if let Err(e) = runtime::start_disk_driver(bytes) { kprintln!("[DISK] driver nao iniciou: {:?}", e); }
    // C21: teste de auto-recuperação: o N-ésimo pedido derruba o driver de propósito
    for n in [40u32, 400, 4000] {
        let w = alloc_free_word(n);
        if mb.is_some_and(|m| mbinfo::cmdline_has(m, w)) { runtime::set_disk_crash_test(n); kprintln!("[DISK] teste de auto-recuperacao ligado: o pedido {} derruba o driver", n); }
    }
    // C22: comparação do lote de setores (um setor por ida, como até a C21)
    if mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.afinidade=0")) { runtime::set_affinity_enabled(false); kprintln!("[SMP] escolha de processadores desligada (fer.afinidade=0)"); }
    if mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.disk.journal=0")) { runtime::set_journal_enabled(false); kprintln!("[DISK] journal desligado: NextFS com escrita direta (como na C22.7)"); }
    if mb.is_some_and(|m| mbinfo::cmdline_has(m, "fer.disk.batch=1")) { runtime::set_disk_batch(1); kprintln!("[DISK] lote desligado: um setor por ida ao driver (comparacao)"); }
}

/// Se o GRUB entregou o modulo `gui` e um framebuffer, roda o Root Manager e o shell
/// grafico (Fer) ate eles terminarem. Sem modulo ou sem framebuffer, nao faz nada.
#[inline(never)]
fn start_gui(mb: Option<&'static [u8]>) {
    use ipc::{send_bit, SVC_ROOT_MANAGER, SVC_SHELL};
    use syscall::{CAP_BOOTMAP, CAP_DMA, CAP_FB, CAP_FS, CAP_INPUT, CAP_IPC, CAP_PCI, CAP_POWER, CAP_SPAWN, CAP_APP_SURFACE, CAP_BLOCK, CAP_SANDBOX};
    // C3.107: a imagem da GUI passou de 24 MiB (motor de JavaScript, app Videos): teto de 96 MiB
    const MAX_MODULE: u32 = 96 << 20;
    let Some(fb) = runtime::framebuffer() else { return };
    let Some(m) = mb.and_then(|m| mbinfo::module(m, "gui", MAX_MODULE)) else {
        match mb.and_then(|m| mbinfo::module(m, "gui", u32::MAX)) {
            Some(big) => kprintln!("[GUI] modulo 'gui' com {} bytes passa do teto de {} bytes; sem interface grafica.", big.end - big.start, MAX_MODULE),
            None => kprintln!("[GUI] modulo 'gui' ausente; sem interface grafica."),
        }
        return;
    };
    if !kernel_space::reachable(m.start as u64, m.end as u64) { kprintln!("[GUI] modulo em {:#x}, fora do alcance do kernel; ignorado.", m.start); return; }
    let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(m.start as *const u8, (m.end - m.start) as usize) };
    // C3.107.2: o Root Manager so sabe que o spawn falhou (sai com 1); aqui o log diz o porque.
    match image::parse(bytes) {
        Ok(img) => kprintln!("[GUI] imagem valida: {} paginas carregadas (teto {}), heap pedido {} paginas; frames livres {}",
            img.total_pages(), image::MAX_IMAGE_PAGES, img.heap_pages, kernel_space::KernelFrames::stats().free),
        Err(e) => { kprintln!("[GUI] imagem 'gui' recusada pelo kernel: {:?}; sem interface grafica.", e); return; }
    }
    let mouse = runtime::init_input();
    kprintln!("[GUI] modulo 'gui' {} bytes; tela {}x{}; mouse PS/2: {}", bytes.len(), fb.width, fb.height, if mouse { "ok" } else { "nao respondeu (so teclado)" });
    // O kernel entrega TODAS as capabilities ao Root Manager (a raiz de confianca) e mais nada: o Fer
    // e lancado por ele com `spawn` e recebe so FB|INPUT|POWER|IPC por delegacao.
    runtime::set_gui_image(Some(bytes));
    // Modulo opcional `net`: sem ele o navegador mostra "sem rede" (nada quebra).
    match mb.and_then(|m| mbinfo::module(m, "net", MAX_MODULE)).filter(|m| kernel_space::reachable(m.start as u64, m.end as u64)) {
        Some(n) => {
            kprintln!("[NET] modulo 'net' {} bytes", n.end - n.start);
            runtime::set_net_image(Some(unsafe { core::slice::from_raw_parts(n.start as *const u8, (n.end - n.start) as usize) }));
        }
        None => kprintln!("[NET] modulo 'net' ausente; navegador sem rede."),
    }
    // C3.126: modulo opcional `media` (FerMedia Engine). Sem ele a GUI decodifica o video sozinha, como antes.
    match mb.and_then(|m| mbinfo::module(m, "media", MAX_MODULE)).filter(|m| kernel_space::reachable(m.start as u64, m.end as u64)) {
        Some(n) => {
            kprintln!("[MEDIA] modulo 'media' {} bytes (FerMedia Engine)", n.end - n.start);
            runtime::set_media_image(Some(unsafe { core::slice::from_raw_parts(n.start as *const u8, (n.end - n.start) as usize) }));
        }
        None => kprintln!("[MEDIA] modulo 'media' ausente; a GUI decodifica o video no proprio processo."),
    }
    // C3.184: modulo opcional `web` (navegador em processo proprio). Sem ele o navegador roda dentro da interface, como antes.
    match mb.and_then(|m| mbinfo::module(m, "web", MAX_MODULE)).filter(|m| kernel_space::reachable(m.start as u64, m.end as u64)) {
        Some(n) => {
            kprintln!("[WEB] modulo 'web' {} bytes (navegador em processo proprio)", n.end - n.start);
            runtime::set_web_image(Some(unsafe { core::slice::from_raw_parts(n.start as *const u8, (n.end - n.start) as usize) }));
        }
        None => kprintln!("[WEB] modulo 'web' ausente; o navegador roda dentro da interface."),
    }
    // C3.185: modulo opcional `files` (app Arquivos em processo proprio). Sem ele o Arquivos roda dentro da interface.
    match mb.and_then(|m| mbinfo::module(m, "files", MAX_MODULE)).filter(|m| kernel_space::reachable(m.start as u64, m.end as u64)) {
        Some(n) => {
            kprintln!("[FILES] modulo 'files' {} bytes (Arquivos em processo proprio)", n.end - n.start);
            runtime::set_files_image(Some(unsafe { core::slice::from_raw_parts(n.start as *const u8, (n.end - n.start) as usize) }));
        }
        None => kprintln!("[FILES] modulo 'files' ausente; o Arquivos roda dentro da interface."),
    }
    // C3.186: modulo opcional `wifidiag` (diagnosticos do chip Wi-Fi fora da interface). Sem ele os cartoes de diagnostico avisam.
    match mb.and_then(|m| mbinfo::module(m, "wifidiag", MAX_MODULE)).filter(|m| kernel_space::reachable(m.start as u64, m.end as u64)) {
        Some(n) => {
            kprintln!("[WIFIDIAG] modulo 'wifidiag' {} bytes (diagnosticos do Wi-Fi em processo proprio)", n.end - n.start);
            runtime::set_wifidiag_image(Some(unsafe { core::slice::from_raw_parts(n.start as *const u8, (n.end - n.start) as usize) }));
        }
        None => kprintln!("[WIFIDIAG] modulo 'wifidiag' ausente; diagnosticos do Wi-Fi indisponiveis."),
    }
    // C3.187: modulos opcionais `photos` (Imagens) e `vids` (biblioteca do Videos) em processos proprios
    for (name, set) in [("photos", runtime::set_photos_image as fn(Option<&'static [u8]>)), ("vids", runtime::set_vids_image as fn(Option<&'static [u8]>)), ("acpi", runtime::set_acpi_image as fn(Option<&'static [u8]>)),
        ("usb", runtime::set_usb_image as fn(Option<&'static [u8]>)), ("audio", runtime::set_audio_image as fn(Option<&'static [u8]>)), ("input", runtime::set_input_image as fn(Option<&'static [u8]>)),
        ("display", runtime::set_display_image as fn(Option<&'static [u8]>)), ("grid8", runtime::set_grid8_image as fn(Option<&'static [u8]>))] {
        match mb.and_then(|m| mbinfo::module(m, name, MAX_MODULE)).filter(|m| kernel_space::reachable(m.start as u64, m.end as u64)) {
            Some(n) => {
                kprintln!("[APPS] modulo '{}' {} bytes (app em processo proprio)", name, n.end - n.start);
                set(Some(unsafe { core::slice::from_raw_parts(n.start as *const u8, (n.end - n.start) as usize) }));
            }
            None => kprintln!("[APPS] modulo '{}' ausente; o app roda dentro da interface.", name),
        }
    }
    let rm = runtime::Spawn { name: "root_manager", entry: selftest::rm_gui_entry(), ipc_id: SVC_ROOT_MANAGER,
        caps: CAP_FS | CAP_IPC | CAP_SPAWN | CAP_FB | CAP_INPUT | CAP_POWER | CAP_PCI | CAP_DMA | CAP_BOOTMAP | CAP_APP_SURFACE | CAP_BLOCK | CAP_SANDBOX, send_mask: send_bit(SVC_SHELL), image: None };
    kprintln!("[BOOT-GUI] iniciando grupo do Root Manager; proximo passo: entrada Ring 3");
    match runtime::run_group(&[rm]) {
        Ok(res) => {
            kprintln!("[BOOT-GUI] grupo grafico retornou ao kernel");
            for f in res.iter().flatten() { kprintln!("[GUI] '{}' terminou: {:?}", f.name, f.result); }
        },
        Err(e) => kprintln!("[BOOT-GUI] falha ao criar grupo grafico: {:?}", e),
    }
}

/// Tratamento de pânico do kernel completo; a imagem de boot o chama a partir do seu `#[panic_handler]`.
pub fn panic(info: &core::panic::PanicInfo) -> ! {
    smp_hw::halt_others();
    kprintln!("\n[FER PANIC] (CPU {}) {}", cpu::cpu(), info);
    // C17: num boot de TESTE de atualizacao (`fer.trial=1`) o panico reinicia sozinho: o GRUB ve que o teste nao foi
    // confirmado e volta para a versao anterior. Fora do teste, o painel fica parado na tela para diagnostico.
    if runtime::BOOT_TRIAL.load(core::sync::atomic::Ordering::Relaxed) {
        kprintln!("[FER PANIC] boot de teste de atualizacao: reiniciando em ~3 s para voltar a versao anterior.");
        let tsc = || { let (lo, hi): (u32, u32); unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack, nomem)); } (hi as u64) << 32 | lo as u64 };
        let t0 = tsc();
        while tsc().wrapping_sub(t0) < 9_000_000_000 { core::hint::spin_loop(); }
        cpu::reboot()
    }
    tela::fatal("PANICO NO KERNEL");
    cpu::halt_forever()
}

