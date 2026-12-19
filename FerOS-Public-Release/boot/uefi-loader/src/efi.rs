//! A cola com a UEFI: tabelas, protocolos (arquivos, GOP, imagem carregada, caminho de dispositivo) e a sequência de
//! boot. Só o necessário, escrito à mão (sem dependências).
use crate::logic::{self, Env, Mbi, Mode, Plan};
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr::null_mut;

type Status = usize;
type Handle = *mut c_void;
const OK: Status = 0;
const BUFFER_TOO_SMALL: Status = (1 << 63) | 5;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const LOADED_IMAGE: Guid = Guid(0x5B1B31A1, 0x9562, 0x11d2, [0x8E, 0x3F, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
const SIMPLE_FS: Guid = Guid(0x964E5B22, 0x6459, 0x11D2, [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
const GOP: Guid = Guid(0x9042A9DE, 0x23DC, 0x4A38, [0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A]);
const DEVICE_PATH: Guid = Guid(0x09576E91, 0x6D3F, 0x11D2, [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B]);
const ACPI20: Guid = Guid(0x8868E871, 0xE4F1, 0x11D3, [0xBC, 0x22, 0x00, 0x80, 0xC7, 0x3C, 0x88, 0x81]);
const ACPI10: Guid = Guid(0xEB9D2D30, 0x2D88, 0x11D3, [0x9A, 0x16, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D]);

#[repr(C)]
pub struct SystemTable {
    hdr: [u8; 24],
    vendor: *const u16,
    revision: u32,
    con_in_handle: Handle,
    con_in: *mut TextIn,
    con_out_handle: Handle,
    con_out: *mut TextOut,
    stderr_handle: Handle,
    stderr: *mut TextOut,
    runtime: *mut c_void,
    boot: *mut BootServices,
    n_tables: usize,
    tables: *const ConfigTable,
}
#[repr(C)]
struct ConfigTable { guid: Guid, table: *mut c_void }
#[repr(C)]
struct TextOut { reset: usize, output: extern "efiapi" fn(*mut TextOut, *const u16) -> Status }
#[repr(C)]
struct InputKey { scan: u16, ch: u16 }
#[repr(C)]
struct TextIn { reset: usize, read_key: extern "efiapi" fn(*mut TextIn, *mut InputKey) -> Status }

#[repr(C)]
struct BootServices {
    hdr: [u8; 24],
    raise_tpl: usize,
    restore_tpl: usize,
    allocate_pages: extern "efiapi" fn(u32, u32, usize, *mut u64) -> Status,
    free_pages: extern "efiapi" fn(u64, usize) -> Status,
    get_memory_map: extern "efiapi" fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> Status,
    allocate_pool: extern "efiapi" fn(u32, usize, *mut *mut u8) -> Status,
    free_pool: extern "efiapi" fn(*mut u8) -> Status,
    _events: [usize; 6],
    _protocols: [usize; 3],
    handle_protocol: extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void) -> Status,
    _reserved: usize,
    _notify: usize,
    _locate_handle: usize,
    _locate_dp: usize,
    _install_cfg: usize,
    load_image: extern "efiapi" fn(bool, Handle, *const u8, *const c_void, usize, *mut Handle) -> Status,
    start_image: extern "efiapi" fn(Handle, *mut usize, *mut *mut u16) -> Status,
    _exit: usize,
    _unload: usize,
    exit_boot_services: extern "efiapi" fn(Handle, usize) -> Status,
    _monotonic: usize,
    stall: extern "efiapi" fn(usize) -> Status,
    set_watchdog: extern "efiapi" fn(usize, u64, usize, *const u16) -> Status,
    _connect: [usize; 2],
    _open: [usize; 3],
    _per_handle: usize,
    _locate_buffer: usize,
    locate_protocol: extern "efiapi" fn(*const Guid, *mut c_void, *mut *mut c_void) -> Status,
}

#[repr(C)]
struct LoadedImage { revision: u32, parent: Handle, systab: *mut SystemTable, device: Handle, file_path: *mut u8 }
#[repr(C)]
struct SimpleFs { revision: u64, open_volume: extern "efiapi" fn(*mut SimpleFs, *mut *mut File) -> Status }
#[repr(C)]
struct File {
    revision: u64,
    open: extern "efiapi" fn(*mut File, *mut *mut File, *const u16, u64, u64) -> Status,
    close: extern "efiapi" fn(*mut File) -> Status,
    _delete: usize,
    read: extern "efiapi" fn(*mut File, *mut usize, *mut u8) -> Status,
    write: extern "efiapi" fn(*mut File, *mut usize, *const u8) -> Status,
    get_position: extern "efiapi" fn(*mut File, *mut u64) -> Status,
    set_position: extern "efiapi" fn(*mut File, u64) -> Status,
    _get_info: usize,
    _set_info: usize,
    flush: extern "efiapi" fn(*mut File) -> Status,
}
#[repr(C)]
struct Gop {
    query_mode: extern "efiapi" fn(*mut Gop, u32, *mut usize, *mut *mut ModeInfo) -> Status,
    set_mode: extern "efiapi" fn(*mut Gop, u32) -> Status,
    _blt: usize,
    mode: *mut GopMode,
}
#[repr(C)]
struct GopMode { max_mode: u32, mode: u32, info: *mut ModeInfo, size_of_info: usize, fb_base: u64, fb_size: usize }
#[repr(C)]
struct ModeInfo { version: u32, w: u32, h: u32, format: u32, masks: [u32; 4], stride: u32 }

static mut ST: *mut SystemTable = null_mut();
fn bs() -> &'static BootServices { unsafe { &*(*ST).boot } }

// ---------------------------------------------------------------- memória (pool da UEFI até sair dos serviços)
struct Pool;
unsafe impl core::alloc::GlobalAlloc for Pool {
    unsafe fn alloc(&self, l: core::alloc::Layout) -> *mut u8 {
        // o pool da UEFI alinha em 8; para mais, sobra e alinha à mão (guardando o ponteiro original antes)
        let extra = l.align().max(8);
        let mut p = null_mut();
        if (bs().allocate_pool)(2, l.size() + extra + 8, &mut p) != OK { return null_mut(); }
        let a = ((p as usize + 8 + extra - 1) & !(extra - 1)) as *mut u8;
        unsafe { *(a as *mut *mut u8).sub(1) = p; }
        a
    }
    unsafe fn dealloc(&self, p: *mut u8, _: core::alloc::Layout) { unsafe { (bs().free_pool)(*(p as *mut *mut u8).sub(1)); } }
}
#[global_allocator]
static ALLOC: Pool = Pool;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! { say("carregador do FerOS: erro interno\r\n"); loop { unsafe { core::arch::asm!("hlt") } } }

fn say(s: &str) {
    let st = unsafe { ST };
    if st.is_null() { return; }
    let mut b: Vec<u16> = s.encode_utf16().collect();
    b.push(0);
    unsafe { ((*(*st).con_out).output)((*st).con_out, b.as_ptr()); }
}

/// C27.4: uma página de CÓDIGO (EfiLoaderCode) para o trampolim. Em dados do carregador, um firmware que marca os dados
/// como não executáveis derrubaria o aparelho no salto para o kernel.
fn code_page() -> Result<u64, String> {
    let mut addr = 0;
    let st = (bs().allocate_pages)(0, 1, 1, &mut addr);
    if st != OK { return Err(alloc::format!("sem pagina para o trampolim (status {:#x})", st)); }
    Ok(addr)
}

/// Páginas: `max` = só abaixo deste endereço (1 GiB: a identidade do kernel no começo); `at` = exatamente aqui.
fn pages(n: usize, max: Option<u64>, at: Option<u64>) -> Result<u64, String> {
    let (ty, mut addr) = match (at, max) { (Some(a), _) => (2, a), (None, Some(m)) => (1, m), _ => (0, 0) };
    let st = (bs().allocate_pages)(ty, 2, n, &mut addr);
    if st != OK { return Err(alloc::format!("sem memoria: {} paginas{} (status {:#x})", n, at.map(|a| alloc::format!(" em {:#x}", a)).unwrap_or_default(), st)); }
    Ok(addr)
}

// ---------------------------------------------------------------- arquivos
struct Vol(*mut File);
impl Vol {
    fn open(&self, path: &str, write: bool) -> Result<*mut File, String> {
        let p = logic::efi_path(path);
        let mut f = null_mut();
        let st = unsafe { ((*self.0).open)(self.0, &mut f, p.as_ptr(), if write { 3 } else { 1 }, 0) };
        if st != OK { return Err(alloc::format!("{} nao abriu (status {:#x})", path, st)); }
        Ok(f)
    }
    fn size(f: *mut File) -> u64 {
        let mut n = 0u64;
        unsafe { ((*f).set_position)(f, u64::MAX); ((*f).get_position)(f, &mut n); ((*f).set_position)(f, 0); }
        n
    }
    fn read_into(f: *mut File, dst: *mut u8, len: usize) -> Result<(), String> {
        let mut done = 0;
        while done < len {
            let mut n = (len - done).min(4 << 20);
            let st = unsafe { ((*f).read)(f, &mut n, dst.add(done)) };
            if st != OK || n == 0 { return Err(alloc::format!("leitura parou em {} de {} bytes (status {:#x})", done, len, st)); }
            done += n;
        }
        Ok(())
    }
    fn read(&self, path: &str) -> Result<Vec<u8>, String> {
        let f = self.open(path, false)?;
        let n = Self::size(f) as usize;
        let mut v = alloc::vec![0u8; n];
        let r = Self::read_into(f, v.as_mut_ptr(), n);
        unsafe { ((*f).close)(f); }
        r.map(|_| v)
    }
    fn write_env(&self, data: &[u8]) -> Result<(), String> {
        let f = self.open("/boot/grub/grubenv", true)?;
        let mut n = data.len();
        let st = unsafe { ((*f).set_position)(f, 0); ((*f).write)(f, &mut n, data.as_ptr()) };
        unsafe { ((*f).flush)(f); ((*f).close)(f); }
        if st != OK || n != data.len() { return Err(alloc::format!("grubenv nao gravado (status {:#x})", st)); }
        Ok(())
    }
}

/// Passa a vez ao GRUB do slot (ou do outro). Volta só se não deu para carregar nenhum.
fn chain_grub(image: Handle, li: &LoadedImage, slot: char) -> Status {
    let mut dp: *mut c_void = null_mut();
    if (bs().handle_protocol)(li.device, &DEVICE_PATH, &mut dp) != OK { say("sem caminho do disco para chamar o GRUB\r\n"); return 1; }
    for s in [slot, if slot == 'A' { 'B' } else { 'A' }] {
        let path = alloc::format!("/feros/{}/grubx64.efi", s);
        // caminho do volume (até o nó final) + nó de arquivo + nó final
        let mut v: Vec<u8> = Vec::new();
        unsafe {
            let mut p = dp as *const u8;
            loop {
                let (ty, len) = (*p, u16::from_le_bytes([*p.add(2), *p.add(3)]) as usize);
                if ty == 0x7F || len < 4 { break; }
                v.extend_from_slice(core::slice::from_raw_parts(p, len));
                p = p.add(len);
            }
        }
        let name = logic::efi_path(&path);
        let len = 4 + name.len() * 2;
        v.extend_from_slice(&[4, 4, len as u8, (len >> 8) as u8]);
        for c in &name { v.extend_from_slice(&c.to_le_bytes()); }
        v.extend_from_slice(&[0x7F, 0xFF, 4, 0]);
        let mut h: Handle = null_mut();
        if (bs().load_image)(false, image, v.as_ptr(), core::ptr::null(), 0, &mut h) == OK {
            say("passando ao GRUB\r\n");
            return (bs().start_image)(h, null_mut(), null_mut());
        }
    }
    say("GRUB de reserva nao encontrado\r\n");
    1
}

fn gop_setup() -> Option<(u64, u32, u32, u32, bool)> {
    let mut g: *mut c_void = null_mut();
    if (bs().locate_protocol)(&GOP, null_mut(), &mut g) != OK { return None; }
    let g = g as *mut Gop;
    unsafe {
        let m = &*(*g).mode;
        let mut modes = Vec::new();
        for n in 0..m.max_mode {
            let mut sz = 0;
            let mut info: *mut ModeInfo = null_mut();
            if ((*g).query_mode)(g, n, &mut sz, &mut info) == OK { modes.push(Mode { n, w: (*info).w, h: (*info).h, format: (*info).format }); }
        }
        let want = logic::pick_mode(&modes, m.mode)?;
        if want != m.mode && ((*g).set_mode)(g, want) != OK { say("modo de video nativo recusado; fica o atual\r\n"); }
        let m = &*(*g).mode;
        let i = &*m.info;
        if i.format > 1 { return None; }
        Some((m.fb_base, i.stride * 4, i.w, i.h, i.format == 1))
    }
}

fn rsdp() -> Option<Vec<u8>> {
    let st = unsafe { &*ST };
    let tables = unsafe { core::slice::from_raw_parts(st.tables, st.n_tables) };
    for want in [ACPI20, ACPI10] {
        if let Some(t) = tables.iter().find(|t| t.guid == want) {
            let p = t.table as *const u8;
            let len = if want == ACPI20 { unsafe { u32::from_le_bytes(*(p.add(20) as *const [u8; 4])) as usize }.clamp(36, 64) } else { 20 };
            return Some(unsafe { core::slice::from_raw_parts(p, len) }.to_vec());
        }
    }
    None
}

/// Onde está a imagem do kernel e para onde o trampolim a copia.
struct KernelImage { stub: u64, src: u64, dst: u64, copy_len: u64, zero_len: u64, entry: u64 }
struct Loaded { k: KernelImage, mbi: u64 }

/// Trampolim (código de máquina, sem pilha): copia a imagem (rsi -> rdi, rcx bytes), zera o resto do BSS (rdx bytes) e
/// entra no kernel com EAX = magic do Multiboot2, EBX = info (r9) em r8.
const STUB: [u8; 25] = [
    0xFA,                         // cli
    0xFC,                         // cld
    0xF3, 0xA4,                   // rep movsb
    0x48, 0x89, 0xD1,             // mov rcx, rdx
    0x31, 0xC0,                   // xor eax, eax
    0xF3, 0xAA,                   // rep stosb
    0xB8, 0x89, 0x62, 0xD7, 0x36, // mov eax, 0x36D76289
    0x44, 0x89, 0xCB,             // mov ebx, r9d
    0x41, 0xFF, 0xE0,             // jmp r8
    0xF4, 0xEB, 0xFD,             // hlt; jmp $-1 (nunca chega)
];

/// Reserva a parte livre de [lo, hi) e confere que o resto volta para o sistema ao sair dos serviços de boot.
fn reserve_target(t: &mut Taken, lo: u64, hi: u64) -> Result<(), String> {
    let mut size = 0usize;
    let (mut key, mut dsize, mut dver) = (0usize, 0usize, 0u32);
    (bs().get_memory_map)(&mut size, null_mut(), &mut key, &mut dsize, &mut dver);
    size += 8 * dsize.max(48);
    let mut buf = alloc::vec![0u8; size];
    if (bs().get_memory_map)(&mut size, buf.as_mut_ptr(), &mut key, &mut dsize, &mut dver) != OK { return Err("mapa de memoria da UEFI".into()); }
    let mut free = Vec::new();
    let mut covered = 0u64;
    for d in buf[..size].chunks_exact(dsize) {
        let ty = u32::from_le_bytes(d[0..4].try_into().unwrap());
        let start = u64::from_le_bytes(d[8..16].try_into().unwrap());
        let end = start + u64::from_le_bytes(d[24..32].try_into().unwrap()) * 4096;
        let (a, b) = (start.max(lo), end.min(hi));
        if a >= b { continue; }
        covered += b - a;
        // como o GRUB: a faixa pode cobrir ACPI (9/10; o OVMF põe NVS em 8 MiB); serviços de execução, MMIO e
        // reservado nunca (o firmware continua usando depois do boot)
        if logic::mb2_type(ty) != 1 && ty != 9 && ty != 10 { return Err(alloc::format!("a faixa do kernel ({:#x}..{:#x}) tem memoria do firmware (tipo {}) em {:#x}", lo, hi, ty, a)); }
        if ty == 7 { free.push((a, b)); }
    }
    if covered != hi - lo { return Err(alloc::format!("a faixa do kernel ({:#x}..{:#x}) nao e toda RAM", lo, hi)); }
    for (a, b) in free { t.get(((b - a) / 4096) as usize, None, Some(a))?; }
    Ok(())
}

/// Páginas alocadas durante a preparação: voltam para a UEFI se ela falhar (o GRUB de reserva precisa do 1 MiB).
struct Taken(Vec<(u64, usize)>);
impl Taken {
    fn get(&mut self, n: usize, max: Option<u64>, at: Option<u64>) -> Result<u64, String> { let a = pages(n, max, at)?; self.0.push((a, n)); Ok(a) }
    fn give_back(&mut self) { for (a, n) in self.0.drain(..) { (bs().free_pages)(a, n); } }
}

fn prepare(vol: &Vol, slot: char, mode: &str, mbi_buf: &'static mut [u8]) -> Result<(Loaded, Mbi<'static>), String> {
    let mut t = Taken(Vec::new());
    let r = prepare_in(vol, slot, mode, mbi_buf, &mut t);
    if r.is_err() { t.give_back(); }
    r
}

fn prepare_in(vol: &Vol, slot: char, mode: &str, mbi_buf: &'static mut [u8], t: &mut Taken) -> Result<(Loaded, Mbi<'static>), String> {
    let cfg_text = vol.read(&alloc::format!("/feros/{}/boot.cfg", slot))?;
    let cfg = logic::parse_boot_cfg(core::str::from_utf8(&cfg_text).unwrap_or(""), mode, "fer.selftest=0").ok_or("boot.cfg sem kernel")?;
    // kernel: os endereços dele (1 MiB em diante, ~90 MiB com o BSS) ainda têm memória da própria UEFI; como o GRUB,
    // a imagem vai para uma área temporária e é copiada para o lugar só depois de sair dos serviços de boot, por um
    // trampolim fora da faixa. Antes, a parte livre da faixa fica reservada (nada nosso cai lá) e a faixa inteira tem
    // que ser memória que a UEFI devolve ao sair (livre, do carregador ou dos serviços de boot).
    let elf = vol.read(&cfg.kernel)?;
    let entry = logic::entry64(&elf).ok_or("kernel sem entrada de 64 bits (versao antiga): GRUB")?;
    let segs = logic::elf_segments(&elf).ok_or("kernel nao e um ELF de 64 bits valido")?;
    let (lo, n) = logic::span(&segs);
    let mem_end = lo + n * 4096;
    let file_end = segs.iter().map(|s| s.paddr + s.filesz).max().unwrap_or(lo);
    reserve_target(t, lo, mem_end)?;
    let copy_len = (file_end - lo) as usize;
    let tmp = t.get(copy_len.div_ceil(4096).max(1), None, None)?;
    unsafe {
        core::ptr::write_bytes(tmp as *mut u8, 0, copy_len);
        for s in &segs {
            let dst = tmp + (s.paddr - lo);
            core::ptr::copy_nonoverlapping(elf.as_ptr().add(s.off as usize), dst as *mut u8, s.filesz as usize);
        }
    }
    drop(elf);
    let stub = code_page()?;
    t.0.push((stub, 1));
    unsafe { core::ptr::copy_nonoverlapping(STUB.as_ptr(), stub as *mut u8, STUB.len()); }
    let kimg = KernelImage { stub, src: tmp, dst: lo, copy_len: copy_len as u64, zero_len: mem_end - file_end, entry };
    let mut mbi = Mbi::new(mbi_buf);
    let cmd = alloc::format!("{} fer.boot=uefi", cfg.args);
    mbi.cmdline(&cmd).ok_or("info Multiboot2 cheia")?;
    mbi.loader_name("FerOS UEFI (C22.8)").ok_or("info Multiboot2 cheia")?;
    // módulos lidos direto no lugar: abaixo de 1 GiB; C27.4: se não couberem lá, em qualquer lugar abaixo de 4 GiB (o
    // kernel os mapeia). `FER_TESTE_MODULOS_ALTOS=1` na compilação pula a primeira opção (teste)
    let low = if option_env!("FER_TESTE_MODULOS_ALTOS").is_some() { (4u64 << 30) - 1 } else { (1 << 30) - 1 };
    for (path, name) in &cfg.modules {
        let f = vol.open(path, false)?;
        let size = Vol::size(f) as usize;
        let n = size.div_ceil(4096).max(1);
        let at = match t.get(n, Some(low), None).or_else(|_| t.get(n, Some((4u64 << 30) - 1), None)) { Ok(a) => a, Err(e) => { unsafe { ((*f).close)(f); } return Err(e); } };
        let r = Vol::read_into(f, at as *mut u8, size);
        unsafe { ((*f).close)(f); }
        r?;
        mbi.module(at as u32, (at + size as u64) as u32, name).ok_or("info Multiboot2 cheia")?;
    }
    if let Some((fb, pitch, w, h, bgr)) = gop_setup() { mbi.framebuffer(fb, pitch, w, h, bgr).ok_or("info Multiboot2 cheia")?; }
    if let Some(r) = rsdp() { mbi.acpi(&r).ok_or("info Multiboot2 cheia")?; }
    mbi.efi64(unsafe { ST } as u64).ok_or("info Multiboot2 cheia")?;
    let addr = mbi.buf.as_ptr() as u64;
    Ok((Loaded { k: kimg, mbi: addr }, mbi))
}

#[unsafe(no_mangle)]
pub extern "efiapi" fn efi_main(image: Handle, st: *mut SystemTable) -> Status {
    unsafe { ST = st; }
    (bs().set_watchdog)(0, 0, 0, core::ptr::null());
    let mut li: *mut c_void = null_mut();
    if (bs().handle_protocol)(image, &LOADED_IMAGE, &mut li) != OK { say("FerOS: sem imagem carregada\r\n"); return 1; }
    let li = unsafe { &*(li as *const LoadedImage) };
    let mut fs: *mut c_void = null_mut();
    if (bs().handle_protocol)(li.device, &SIMPLE_FS, &mut fs) != OK { say("FerOS: o disco de boot nao tem FAT\r\n"); return 1; }
    let mut root = null_mut();
    if unsafe { ((*(fs as *mut SimpleFs)).open_volume)(fs as *mut SimpleFs, &mut root) } != OK { say("FerOS: ESP nao abriu\r\n"); return 1; }
    let vol = Vol(root);

    let raw = vol.read("/boot/grub/grubenv").unwrap_or_default();
    let mut env = Env::parse(&raw);
    let mut key = InputKey { scan: 0, ch: 0 };
    let menu = unsafe { ((*(*st).con_in).read_key)((*st).con_in, &mut key) } == OK;
    let plan = logic::plan(&mut env, menu);
    let fallback_slot = if env.get("fer_slot") == "B" { 'B' } else { 'A' };
    let (slot, mode) = match plan {
        Plan::Grub { why } => { say("FerOS: "); say(why); say("\r\n"); return chain_grub(image, li, fallback_slot); }
        Plan::Boot { slot, mode } => (slot, mode),
    };
    if let Some(b) = env.encode() { if let Err(e) = vol.write_env(&b) { say("FerOS: "); say(&e); say("\r\n"); } }

    // buffers do fim (sem alocar depois do último GetMemoryMap): info Multiboot2 e mapa EFI
    let mbi_mem = match pages(16, Some((1 << 30) - 1), None) { Ok(a) => a, Err(e) => { say(&e); return chain_grub(image, li, slot); } };
    let map_mem = match pages(16, None, None) { Ok(a) => a, Err(e) => { say(&e); return chain_grub(image, li, slot); } };
    let mbi_buf = unsafe { core::slice::from_raw_parts_mut(mbi_mem as *mut u8, 16 * 4096) };
    let (loaded, mut mbi) = match prepare(&vol, slot, mode, mbi_buf) {
        Ok(x) => x,
        Err(e) => { say("FerOS: "); say(&e); say("\r\n"); (bs().stall)(2_000_000); return chain_grub(image, li, slot); }
    };
    let pre = mbi.len;
    say("FerOS: subindo o slot ");
    say(if slot == 'A' { "A" } else { "B" });
    say(" pelo carregador UEFI\r\n");
    // GetMemoryMap + ExitBootServices (o mapa muda se algo alocar no meio: tenta de novo)
    for _ in 0..8 {
        let mut size = 16 * 4096;
        let (mut key, mut dsize, mut dver) = (0usize, 0usize, 0u32);
        let st_map = (bs().get_memory_map)(&mut size, map_mem as *mut u8, &mut key, &mut dsize, &mut dver);
        if st_map == BUFFER_TOO_SMALL || st_map != OK { continue; }
        mbi.len = pre;
        let map = unsafe { core::slice::from_raw_parts(map_mem as *const u8, size) };
        if mbi.finish(map, dsize, dver).is_none() { continue; }
        if (bs().exit_boot_services)(image, key) == OK {
            let k = &loaded.k;
            unsafe {
                core::arch::asm!(
                    "cli",
                    "jmp rax",
                    in("rax") k.stub,
                    in("rsi") k.src,
                    in("rdi") k.dst,
                    in("rcx") k.copy_len,
                    in("rdx") k.zero_len,
                    in("r8") k.entry,
                    in("r9") loaded.mbi,
                    options(noreturn)
                );
            }
        }
    }
    say("FerOS: nao consegui sair dos servicos de boot\r\n");
    chain_grub(image, li, slot)
}
