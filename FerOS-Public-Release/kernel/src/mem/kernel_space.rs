//! Memoria fisica do kernel: pool estatico de frames e tabelas de paginas definitivas.
//!
//! O kernel usa identity map (virt == fisico) nos primeiros 1 GiB, SOMENTE supervisor, e (C3.128) em TODA a RAM do pool
//! acima disso, em paginas de 2 MiB (RW, NX, supervisor). O pool sao todas as faixas de RAM livre (`frames.rs`).
//! A imagem do kernel e remapeada em paginas de 4 KiB com W^X:
//!   pagina 0 ........ nao mapeada (guarda de NULL)
//!   .multiboot ...... R--     .text/.usertext ... R-X
//!   .rodata ......... R--     .data/.bss/pilhas/pool ... RW- (NX)
//! Todo o resto da identidade e RW- NX. Nenhuma pagina do kernel tem U/S=1.
use crate::mem::paging::{self, Perm, PhysMem, HUGE_2M, PAGE_SIZE};
use core::ptr::{addr_of, addr_of_mut};

/// Pool de reserva (estatico, no .bss) usado quando o GRUB nao entrega o mapa de memoria.
pub const FALLBACK_FRAMES: usize = 12288; // 48 MiB
/// Maximo de quadros geridos (C3.133: 32 GiB; C3.128: 16 GiB; antes 1 GiB, uma faixa so).
pub const MAX_POOL_FRAMES: usize = crate::mem::frames::MAX_FRAMES;
/// O pool automatico tem pelo menos isto (senao cai no de reserva).
const MIN_DYNAMIC_FRAMES: usize = 16 * 256; // 16 MiB

#[repr(C, align(4096))]
struct Pool([[u8; 4096]; FALLBACK_FRAMES]);
static mut POOL: Pool = Pool([[0; 4096]; FALLBACK_FRAMES]);
/// 1 bit por pagina do pool (1 MiB para 32 GiB).
static mut BITS: [u64; MAX_POOL_FRAMES / 64] = [0; MAX_POOL_FRAMES / 64];
/// O pool (faixas + contagem). `None` antes de `init_pool`.
static mut FRAMES: Option<crate::mem::frames::Frames<'static>> = None;

/// C3.135: trava propria do pool de frames (antes protegido so pela trava global). Folha: nada chamado com ela na mao
/// pega outra trava.
static FRAMES_LOCK: crate::sched::smp::Spin = crate::sched::smp::Spin::new();
pub fn frames_contended() -> u32 { FRAMES_LOCK.contended() }

fn frames() -> &'static mut crate::mem::frames::Frames<'static> {
    // SAFETY: kernel single-core, chamado com IRQs mascaradas nas alocacoes; o pool existe desde `init_pool` (ou o de
    // reserva, criado na primeira chamada se ninguem chamou `init_pool`).
    unsafe {
        let f = &mut *addr_of_mut!(FRAMES);
        if f.is_none() {
            let base = addr_of!(POOL) as u64;
            *f = Some(crate::mem::frames::Frames::new(&[(base, base + FALLBACK_FRAMES as u64 * PAGE_SIZE)], &mut *addr_of_mut!(BITS)));
        }
        f.as_mut().unwrap()
    }
}

unsafe extern "C" {
    static __kernel_start: u8;
    static boot_stack_guard: u8;
    static __text_start: u8;
    static __text_end: u8;
    static __user_start: u8;
    static __user_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __kernel_end: u8;
}

pub fn sym(p: *const u8) -> u64 { p as u64 }
pub fn kernel_start() -> u64 { sym(addr_of!(__kernel_start)) }
pub fn kernel_end() -> u64 { sym(addr_of!(__kernel_end)) }
pub fn text_range() -> (u64, u64) { (sym(addr_of!(__text_start)), sym(addr_of!(__text_end))) }
pub fn user_blob_range() -> (u64, u64) { (sym(addr_of!(__user_start)), sym(addr_of!(__user_end))) }
pub fn rodata_range() -> (u64, u64) { (sym(addr_of!(__rodata_start)), sym(addr_of!(__rodata_end))) }
pub fn data_start() -> u64 { sym(addr_of!(__data_start)) }

/// Gerenciador de frames (handle sem estado; o estado e global e single-core).
pub struct KernelFrames;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FramePoolStats {
    pub capacity: usize,
    pub free: usize,
    pub allocated: usize,
    pub largest_free_run: usize,
    /// 0 = sem fragmentacao entre frames livres; 1000 = nenhum bloco livre contiguo.
    pub fragmentation_permille: usize,
}

impl KernelFrames {
    /// Paginas do pool (todas as faixas).
    pub fn capacity() -> usize { let _g = FRAMES_LOCK.lock(); frames().total }
    pub fn free_count() -> usize { let _g = FRAMES_LOCK.lock(); frames().free }
    /// Faixas do pool (para o relatorio do boot).
    pub fn regions() -> &'static [crate::mem::frames::Region] { frames().regions() }
    /// Snapshot somente leitura do pool fisico (a maior sequencia livre percorre o mapa: so para relatorio).
    pub fn stats() -> FramePoolStats {
        let _g = FRAMES_LOCK.lock();
        let f = frames();
        let (cap, free) = (f.total, f.free);
        let largest = f.largest_free_run();
        let fragmentation = if free == 0 { 0 } else { 1000usize.saturating_sub(largest.saturating_mul(1000) / free) };
        FramePoolStats { capacity: cap, free, allocated: cap - free, largest_free_run: largest, fragmentation_permille: fragmentation }
    }
}

impl KernelFrames {
    /// C16: capacidade e paginas livres por zona do modelo C13 (`mem::zones`). Percorre o mapa: so para relatorio.
    pub fn zones() -> (crate::mem::zones::ZoneSummary, [usize; 3]) {
        let _g = FRAMES_LOCK.lock();
        let f = frames();
        (f.zone_summary(), f.free_by_zone())
    }
}

impl PhysMem for KernelFrames {
    fn free_frames(&self) -> Option<usize> { let _g = FRAMES_LOCK.lock(); Some(frames().free) }
    fn table_read(&self, frame: u64, idx: usize) -> u64 { unsafe { core::ptr::read_volatile((frame as *const u64).add(idx)) } }
    fn table_write(&mut self, frame: u64, idx: usize, val: u64) { unsafe { core::ptr::write_volatile((frame as *mut u64).add(idx), val) } }
    fn alloc_frame(&mut self) -> Option<u64> {
        let f = { let _g = FRAMES_LOCK.lock(); frames().alloc()? };
        unsafe { core::ptr::write_bytes(f as *mut u8, 0, PAGE_SIZE as usize) };
        Some(f)
    }
    fn alloc_contiguous(&mut self, n: usize) -> Option<u64> {
        let f = { let _g = FRAMES_LOCK.lock(); frames().alloc_contiguous(n)? };
        unsafe { core::ptr::write_bytes(f as *mut u8, 0, n * PAGE_SIZE as usize) };
        Some(f)
    }
    fn free_frame(&mut self, frame: u64) {
        let ok = { let _g = FRAMES_LOCK.lock(); frames().free_frame(frame) };
        assert!(ok, "frame fora do pool ou liberado duas vezes");
    }
    fn read_bytes(&self, phys: u64, out: &mut [u8]) { unsafe { core::ptr::copy_nonoverlapping(phys as *const u8, out.as_mut_ptr(), out.len()) } }
    fn write_bytes(&mut self, phys: u64, data: &[u8]) { unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), phys as *mut u8, data.len()) } }
}

/// Dimensiona o pool de frames pelo mapa de memoria do bootloader. C3.128: usa TODAS as faixas de RAM livre (ate 32 GiB desde a C3.133, 32
/// faixas), menos a imagem do kernel, os modulos, a estrutura Multiboot e as faixas EFI Runtime. Acima de 1 GiB as faixas sao
/// arredondadas a blocos de 2 MiB e mapeadas em identidade por `init_kernel_paging`. Sem mapa (ou com RAM de menos), cai no pool
/// de reserva do .bss. Chamar ANTES de qualquer alocacao de frame. Devolve `(frames, automatico)`.
pub unsafe fn init_pool(info: Option<&[u8]>, info_addr: u64) -> (usize, bool) { unsafe {
    let Some(info) = info else { return (FALLBACK_FRAMES, false) };
    let (mut ram, mut res) = ([(0u64, 0u64); 160], [(0u64, 0u64); 128]);
    let nr = crate::boot::mbinfo::ram_regions(info, &mut ram);
    res[0] = (0, kernel_end().div_ceil(PAGE_SIZE) * PAGE_SIZE);
    res[1] = (info_addr, info_addr + info.len() as u64);
    let nm = crate::boot::mbinfo::module_ranges(info, &mut res[2..40]);
    // C3.95: EFI Runtime Services nunca podem entrar no pool, mesmo que outra
    // camada classifique a mesma faixa como RAM disponivel. Mapa EFI ambiguo
    // bloqueia o pool automatico; o fallback permanece no .bss do kernel.
    let mut runtime = [(0u64, 0u64); 64];
    let Some(nr_runtime) = crate::boot::mbinfo::efi_runtime_regions(info, &mut runtime) else {
        crate::kprintln!("[MM-C395] EFI mmap ausente/ambiguo/malformado ou excede capacidade; pool automatico BLOQUEADO, usando fallback .bss");
        return (FALLBACK_FRAMES, false);
    };
    if 2 + nm + nr_runtime > res.len() {
        crate::kprintln!("[MM-C395] reservas excedem capacidade; pool automatico BLOQUEADO");
        return (FALLBACK_FRAMES, false);
    }
    for (i, range) in runtime[..nr_runtime].iter().copied().enumerate() {
        res[2 + nm + i] = range;
        crate::kprintln!("[MM-C395] EFI_RUNTIME_RESERVED #{} {:#x}..{:#x} ({} KiB)", i, range.0, range.1, (range.1 - range.0) / 1024);
    }
    // C3.84: a faixa do Surface Go que o relatorio EFI mandou preservar fica de fora mesmo que o mapa a chame de RAM
    let mut n_res = 2 + nm + nr_runtime;
    if n_res >= res.len() {
        crate::kprintln!("[MM-C395] reservas excedem capacidade; pool automatico BLOQUEADO");
        return (FALLBACK_FRAMES, false);
    }
    res[n_res] = (0x8bcd_e000, 0x8bed_e000);
    n_res += 1;
    // C3.128: TODAS as faixas de RAM livre (antes so a maior, abaixo de 1 GiB). As reservas EFI Runtime (res[2 + nm + i])
    // continuam entrando no planejador; reserva invertida ou excesso de reservas = pool automatico bloqueado.
    let Some((plan, np)) = crate::mem::frames::plan(&ram[..nr], &res[..n_res], 64, MAX_POOL_FRAMES) else {
        crate::kprintln!("[MM-C3128] reserva invalida ou excesso de reservas; pool automatico BLOQUEADO, usando fallback .bss");
        return (FALLBACK_FRAMES, false);
    };
    let total: usize = plan[..np].iter().map(|&(a, b)| ((b - a) / PAGE_SIZE) as usize).sum();
    if total < MIN_DYNAMIC_FRAMES {
        crate::kprintln!("[MM-C395] RAM elegivel insuficiente apos reservas EFI; usando fallback .bss");
        return (FALLBACK_FRAMES, false);
    }
    for (i, &(a, b)) in plan[..np].iter().enumerate() {
        crate::kprintln!("[MM-C3128] faixa #{} {:#x}..{:#x} ({} MiB){}", i, a, b, (b - a) >> 20, if a >= 1 << 30 { " — acima de 1 GiB, identidade em paginas de 2 MiB" } else { "" });
    }
    *addr_of_mut!(FRAMES) = Some(crate::mem::frames::Frames::new(&plan[..np], &mut *addr_of_mut!(BITS)));
    let f = frames();
    crate::kprintln!("[MM-C3128] pool: {} faixas, {} MiB ({} MiB acima de 1 GiB); EFI Runtime excluido; kernel, modulos e MBI tambem", f.n, f.total * 4 / 1024, f.bytes_above(1 << 30) >> 20);
    (f.total, true)
}}

/// Paginas de guarda das pilhas de boot, fallback, IST1 e de cada tarefa Ring0.
/// Inclui boot, kernel, IST1 e pilhas de entrada, continuação e execução por tarefa; ficam desmapeadas para detectar estouros.
pub fn guard_pages() -> [u64; 3 * crate::sched::engine::MAX_PROCS + 6 + 2 * (crate::sched::smp::MAX_CPUS - 1)] {
    let g = crate::arch::x86_64::cpu::guard_pages();
    let mut out = [0u64; 3 * crate::sched::engine::MAX_PROCS + 6 + 2 * (crate::sched::smp::MAX_CPUS - 1)];
    out[0] = sym(addr_of!(boot_stack_guard));
    let mut i = 0;
    while i < g.len() { out[i + 1] = g[i]; i += 1; }
    out
}
fn is_guard_page(a: u64) -> bool { guard_pages().iter().any(|&g| g != 0 && a >= g && a < g + PAGE_SIZE) }

/// Permissao desejada para o endereco `a` da imagem do kernel (None = nao mapear).
pub fn kernel_perm_for(a: u64) -> Option<Perm> {
    if is_guard_page(a) { return None; }
    let (ts, te) = text_range();
    let (_us, ue) = user_blob_range();
    let (_rs, re) = rodata_range();
    if a < PAGE_SIZE { None }
    else if a < kernel_start() { Some(Perm::KERNEL_RW) }
    else if a < ts { Some(Perm::KERNEL_RO) }          // cabecalho multiboot
    else if a < te || a < ue { Some(Perm::KERNEL_RX) } // .text e blob de usuario (supervisor)
    else if a < re { Some(Perm::KERNEL_RO) }
    else { Some(Perm::KERNEL_RW) }
}

/// Mapeia 2 MiB FISICOS (acima de 1 GiB e abaixo de 4 GiB) na identidade do kernel: SOMENTE LEITURA, sem cache, NX, so supervisor.
/// Usado para ler as tabelas ACPI (o firmware costuma deixa-las perto do topo da RAM baixa). `false` se o endereco nao serve ou se
/// aquele 1 GiB ja tem outro mapeamento (framebuffer) ou o pool de frames acabou. Chamar depois de `init_kernel_paging`.
pub unsafe fn map_kernel_ro_2m(phys: u64) -> bool { unsafe { map_kernel_2m(phys, false) }}

/// Como `map_kernel_ro_2m`, mas LEITURA E ESCRITA (so para a janela MMIO dos GPIO; o acesso e filtrado por `acpi::mmio_allowed`).
pub unsafe fn map_kernel_rw_2m(phys: u64) -> bool { unsafe { map_kernel_2m(phys, true) }}

/// C22.9: mapeia 2 MiB de MMIO (sem cache, RW) para a APIC local. Se a página já estiver mapeada COM cache (por exemplo,
/// a identidade da RAM alta pegando uma região que o mapa de memória deu como RAM), refaz a entrada sem cache: naquela
/// janela (0xFEE00000) só há registradores. Devolve 0 = mapeou, 1 = fora do alcance, 2 = sem tabela, 3 = página de 1 GiB,
/// 4 = refeita sem cache (estava com cache; o valor antigo da entrada vai em `old`).
pub unsafe fn map_kernel_mmio_2m_force(phys: u64, old: &mut u64) -> u8 { unsafe {
    if phys < (1 << 30) || phys >= (4u64 << 30) || phys % HUGE_2M != 0 { return 1; }
    let mut m = KernelFrames;
    let root = core::ptr::read_volatile(addr_of!(crate::arch::x86_64::cpu::KERNEL_CR3));
    let pml4e = m.table_read(root, 0);
    if pml4e & paging::PRESENT == 0 { return 2; }
    let pdpt = pml4e & 0x000F_FFFF_FFFF_F000;
    let g = (phys >> 30) as usize;
    let mut pdpe = m.table_read(pdpt, g);
    if pdpe & paging::PRESENT == 0 {
        let Some(pd) = m.alloc_frame() else { return 2 };
        m.table_write(pdpt, g, pd | paging::PRESENT | paging::WRITE);
        pdpe = pd | paging::PRESENT;
    }
    if pdpe & paging::HUGE != 0 { *old = pdpe; return 3; }
    let pd = pdpe & 0x000F_FFFF_FFFF_F000;
    let idx = ((phys & ((1 << 30) - 1)) / HUGE_2M) as usize;
    let cur = m.table_read(pd, idx);
    let want = phys | paging::PRESENT | paging::HUGE | paging::NX | paging::WRITE | (1 << 3) | (1 << 4);
    let r = if cur & paging::PRESENT != 0 && (cur & (1 << 4) == 0 || cur & paging::WRITE == 0 || cur & (1 << 12) != 0) { *old = cur; 4 } else { 0 };
    if cur & paging::PRESENT == 0 || r == 4 {
        m.table_write(pd, idx, want);
        crate::arch::x86_64::cpu::write_cr3(root); // descarta a TLB
    }
    r
}}

/// C22.8: uma página de MMIO (4 KiB) em leitura e escrita, sem cache, no espaço do kernel (registradores do IOMMU).
/// Funciona se a região já estava mapeada só para leitura (tabelas ACPI na mesma janela de 2 MiB): sobe para escrita
/// se for sem cache; mapeada com cache (RAM, framebuffer WC) é recusada.
pub unsafe fn map_kernel_mmio_rw(phys: u64) -> bool { unsafe {
    if phys < (1 << 30) || phys >= (4u64 << 30) { return false; }
    let page = phys & !0xFFF;
    let mut m = KernelFrames;
    let root = core::ptr::read_volatile(addr_of!(crate::arch::x86_64::cpu::KERNEL_CR3));
    let pml4e = m.table_read(root, 0);
    if pml4e & paging::PRESENT == 0 { return false; }
    let pdpt = pml4e & 0x000F_FFFF_FFFF_F000;
    let pdpe = m.table_read(pdpt, (page >> 30) as usize);
    if pdpe & paging::PRESENT == 0 || pdpe & paging::HUGE != 0 { return map_kernel_2m(page & !(HUGE_2M - 1), true); }
    let pd = pdpe & 0x000F_FFFF_FFFF_F000;
    let idx = ((page & ((1 << 30) - 1)) / HUGE_2M) as usize;
    let cur = m.table_read(pd, idx);
    let uc = |e: u64| e & (1 << 4) != 0;
    if cur & paging::PRESENT == 0 { return map_kernel_2m(page & !(HUGE_2M - 1), true); }
    if cur & paging::HUGE != 0 {
        if !uc(cur) { return false; }
        if cur & paging::WRITE == 0 { m.table_write(pd, idx, cur | paging::WRITE); crate::arch::x86_64::cpu::write_cr3(root); }
        return true;
    }
    let pt = cur & 0x000F_FFFF_FFFF_F000;
    let pi = ((page >> 12) & 511) as usize;
    let pte = m.table_read(pt, pi);
    if pte & paging::PRESENT != 0 && !uc(pte) { return false; }
    if cur & paging::WRITE == 0 { m.table_write(pd, idx, cur | paging::WRITE); }
    m.table_write(pt, pi, page | paging::PRESENT | paging::WRITE | paging::NX | (1 << 3) | (1 << 4));
    crate::arch::x86_64::cpu::write_cr3(root);
    true
}}

unsafe fn map_kernel_2m(phys: u64, rw: bool) -> bool { unsafe {
    if phys < (1 << 30) || phys >= (4u64 << 30) || phys % HUGE_2M != 0 { return false; }
    let mut m = KernelFrames;
    let root = core::ptr::read_volatile(addr_of!(crate::arch::x86_64::cpu::KERNEL_CR3));
    let pml4e = m.table_read(root, 0);
    if pml4e & paging::PRESENT == 0 { return false; }
    let pdpt = pml4e & 0x000F_FFFF_FFFF_F000;
    let g = (phys >> 30) as usize;
    let mut pdpe = m.table_read(pdpt, g);
    if pdpe & paging::PRESENT == 0 {
        let Some(pd) = m.alloc_frame() else { return false };
        m.table_write(pdpt, g, pd | paging::PRESENT | paging::WRITE);
        pdpe = pd | paging::PRESENT;
    }
    if pdpe & paging::HUGE != 0 { return false; }
    let pd = pdpe & 0x000F_FFFF_FFFF_F000;
    let idx = ((phys & ((1 << 30) - 1)) / HUGE_2M) as usize;
    let cur = m.table_read(pd, idx);
    if cur & paging::PRESENT != 0 { return cur & (1 << 4) != 0 && (!rw || cur & paging::WRITE != 0); } // ja mapeado (ex.: pelo framebuffer sem cache): serve para leitura; framebuffer WC (C3.120) nao tem PCD e e recusado, o conservador para MMIO/ACPI
    m.table_write(pd, idx, phys | paging::PRESENT | paging::HUGE | paging::NX | (1 << 3) | (1 << 4) | if rw { paging::WRITE } else { 0 });
    crate::arch::x86_64::cpu::write_cr3(root); // descarta a TLB
    true
}}

/// C27.4: modulos que o carregador pos acima de 1 GiB (num aparelho de 4 ou 8 GB o GRUB pode usar qualquer lugar abaixo
/// de 4 GiB): entram na identidade do kernel em blocos de 2 MiB, so leitura, NX. Antes eram ignorados em silencio: sem o
/// modulo da interface, a tela parava em 0%. Chamar depois de `init_kernel_paging`. Devolve os bytes que mapeou.
pub unsafe fn map_modules(info: &[u8]) -> u64 { unsafe {
    let mut ranges = [(0u64, 0u64); 38];
    let n = crate::boot::mbinfo::module_ranges(info, &mut ranges);
    let mut m = KernelFrames;
    let root = core::ptr::read_volatile(addr_of!(crate::arch::x86_64::cpu::KERNEL_CR3));
    let pdpt = m.table_read(root, 0) & 0x000F_FFFF_FFFF_F000;
    let mut done = 0;
    for &(s, e) in ranges[..n].iter().filter(|r| r.1 > 1 << 30) {
        let mut a = s.max(1 << 30) / HUGE_2M * HUGE_2M;
        while a < e {
            let g = (a >> 30) as usize;
            let mut pdpe = m.table_read(pdpt, g);
            if pdpe & paging::PRESENT == 0 {
                let Some(pd) = m.alloc_frame() else { return done };
                m.table_write(pdpt, g, pd | paging::PRESENT | paging::WRITE);
                pdpe = pd | paging::PRESENT;
            }
            if pdpe & paging::HUGE == 0 {
                let pd = pdpe & 0x000F_FFFF_FFFF_F000;
                let idx = ((a & ((1 << 30) - 1)) / HUGE_2M) as usize;
                if m.table_read(pd, idx) & paging::PRESENT == 0 {
                    m.table_write(pd, idx, a | paging::PRESENT | paging::HUGE | paging::NX);
                    done += HUGE_2M;
                }
            }
            a += HUGE_2M;
        }
    }
    if done > 0 { crate::arch::x86_64::cpu::write_cr3(root); }
    done
}}

/// C27.4: o kernel enxerga `[start, end)` inteiro pelo endereco fisico?
pub fn reachable(start: u64, end: u64) -> bool {
    if start >= end { return false; }
    if end <= 1 << 30 { return true; }
    let root = unsafe { core::ptr::read_volatile(addr_of!(crate::arch::x86_64::cpu::KERNEL_CR3)) };
    let m = KernelFrames;
    let mut a = start / PAGE_SIZE * PAGE_SIZE;
    while a < end {
        if paging::translate(&m, root, a).is_none() { return false; }
        a = (a / HUGE_2M + 1) * HUGE_2M;
    }
    true
}

/// Constroi e carrega as tabelas definitivas do kernel. Devolve o frame do PML4.
pub unsafe fn init_kernel_paging(fb: Option<(u64, u64)>) -> u64 { unsafe {
    let mut m = KernelFrames;
    let root = m.alloc_frame().expect("pool");
    let pdpt = m.alloc_frame().expect("pool");
    let pd = m.alloc_frame().expect("pool");
    m.table_write(root, 0, pdpt | paging::PRESENT | paging::WRITE);
    m.table_write(pdpt, 0, pd | paging::PRESENT | paging::WRITE);
    for i in 0..512u64 {
        m.table_write(pd, i as usize, (i * HUGE_2M) | paging::PRESENT | paging::WRITE | paging::HUGE | paging::NX);
    }
    // Framebuffer acima de 1 GiB: o kernel o mapeia (2 MiB, W+NX, so supervisor) para desenhar a animacao de boot.
    // C3.120: write-combining pela PAT (indice 4: bit PAT de 2 MiB = bit 12, PCD=PWT=0) quando a CPU tem PAT -- o mesmo
    // tipo que o Ring 3 usa para este framebuffer (antes: kernel UC + Ring 3 WC no mesmo endereco fisico, um alias de tipos
    // que a Intel nao suporta). Sem PAT continua sem cache (PCD|PWT). Escrever ~1 MiB por quadro em UC custava ~10 ms.
    if let Some((addr, len)) = fb.filter(|&(a, l)| a >= 1 << 30 && crate::platform::bootfx::fb_mappable(a, l)) {
        let cache = if paging::FB_WC.load(core::sync::atomic::Ordering::Relaxed) { 1 << 12 } else { paging::PWT | paging::PCD };
        let g = addr >> 30;
        let pd2 = m.alloc_frame().expect("pool");
        let (first, last) = ((addr & ((1 << 30) - 1)) / HUGE_2M, ((addr + len - 1) & ((1 << 30) - 1)) / HUGE_2M);
        for p in first..=last {
            m.table_write(pd2, p as usize, ((g << 30) + p * HUGE_2M) | paging::PRESENT | paging::WRITE | paging::HUGE | paging::NX | cache);
        }
        m.table_write(pdpt, g as usize, pd2 | paging::PRESENT | paging::WRITE);
    }
    // C3.128: a RAM do pool acima de 1 GiB entra na identidade (2 MiB, RW, NX, write-back, so supervisor). As tabelas
    // novas saem da RAM baixa (o pool so entrega RAM alta depois disto: `high_ready`).
    let regions: [crate::mem::frames::Region; crate::mem::frames::MAX_REGIONS] = frames().regions;
    for r in regions.iter().take(frames().n).filter(|r| r.base >= 1 << 30) {
        let mut a = r.base;
        while a + HUGE_2M <= r.end() {
            let g = (a >> 30) as usize;
            if g >= 512 { break; }
            let mut pdpe = m.table_read(pdpt, g);
            if pdpe & paging::PRESENT == 0 {
                let pd = m.alloc_frame().expect("pool: tabela da identidade alta");
                m.table_write(pdpt, g, pd | paging::PRESENT | paging::WRITE);
                pdpe = pd | paging::PRESENT;
            }
            if pdpe & paging::HUGE == 0 {
                let pdh = pdpe & 0x000F_FFFF_FFFF_F000;
                let idx = ((a & ((1 << 30) - 1)) / HUGE_2M) as usize;
                if m.table_read(pdh, idx) & paging::PRESENT == 0 {
                    m.table_write(pdh, idx, a | paging::PRESENT | paging::WRITE | paging::HUGE | paging::NX);
                }
            }
            a += HUGE_2M;
        }
    }
    let end = kernel_end();
    let mut r = 0;
    while r < end { paging::split_huge_2m(&mut m, root, r).expect("split 2M"); r += HUGE_2M; }
    let mut a = 0;
    while a < end.div_ceil(PAGE_SIZE) * PAGE_SIZE {
        match kernel_perm_for(a) {
            None => { paging::unmap_4k(&mut m, root, a).expect("unmap null"); }
            Some(p) => paging::set_perm_4k(&mut m, root, a, p).expect("perm"),
        }
        a += PAGE_SIZE;
    }
    crate::arch::x86_64::cpu::write_cr3(root);
    core::ptr::write_volatile(addr_of_mut!(crate::arch::x86_64::cpu::KERNEL_CR3), root);
    // a partir daqui o kernel enxerga toda a RAM do pool: paginas avulsas podem vir de cima de 1 GiB
    frames().high_ready = true;
    root
}}
