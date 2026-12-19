//! Servico de rede do Fer em Ring 3: driver Intel e1000 (82540EM) + pilha TCP/IP (smoltcp) + cliente HTTP.
//!
//! Privilegios (ver `docs/legacy/REDE.md`): `CAP_PCI` (achar a placa e mapear a BAR0), `CAP_DMA` (buffers contiguos e
//! bus-master SO da placa permitida) e `CAP_FS` (gravar o corpo em /tmp ou /downloads) + `CAP_IPC` (falar com o
//! navegador). Nao tem acesso a framebuffer, teclado nem a portas de E/S.
//!
//! SEM IOMMU, uma placa com bus-master enxerga toda a RAM: este processo e CONFIAVEL pelo que a placa faz, nao pelo
//! que o kernel isola. Os buffers de DMA sao apenas as paginas que o kernel entregou a ele.
#![no_std]
#![no_main]
extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};

use netcore::proto::*;
use netcore::{build_request_h, is_redirect, parse_head, resolve, FetchSpec, Url, MAX_BODY, MAX_HTML, MAX_FETCH_BODY, MAX_IMG_BODY, MAX_REDIRECTS, MAX_SCRIPT_BODY};
use fer_rt::{println, sys};
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dhcpv4, dns, tcp};
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{DnsQueryType, EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Address, Ipv4Cidr};

mod rng;
mod tls;
mod wifi;

fer_rt::entry!(main);

// ------------------------------------------------------------------ e1000
const VENDOR: u16 = 0x8086;
const DEVICE: u16 = 0x100E;
const CTRL: usize = 0x0000;
const STATUS: usize = 0x0008;
const IMC: usize = 0x00D8;
const RCTL: usize = 0x0100;
const TCTL: usize = 0x0400;
const TIPG: usize = 0x0410;
const RDBAL: usize = 0x2800;
const RDBAH: usize = 0x2804;
const RDLEN: usize = 0x2808;
const RDH: usize = 0x2810;
const RDT: usize = 0x2818;
const TDBAL: usize = 0x3800;
const TDBAH: usize = 0x3804;
const TDLEN: usize = 0x3808;
const TDH: usize = 0x3810;
const TDT: usize = 0x3818;
const MTA: usize = 0x5200;
const RAL0: usize = 0x5400;
const RAH0: usize = 0x5404;
const CTRL_SLU: u32 = 1 << 6;
const CTRL_RST: u32 = 1 << 26;
const RCTL_EN: u32 = 1 << 1;
const RCTL_BAM: u32 = 1 << 15;
const RCTL_SECRC: u32 = 1 << 26;
const TCTL_EN: u32 = 1 << 1;
const TCTL_PSP: u32 = 1 << 3;
const STATUS_LU: u32 = 1 << 1;

const NDESC: usize = 32;
/// Segmentos por rajada (= janela TCP anunciada / MSS) de cada placa; ver `Device::capabilities`.
const E1000_BURST: usize = 20;
const WIFI_BURST: usize = 40;
/// Buffer de recepção de cada conexão TCP (a janela anunciada nunca passa disso).
const TCP_RX: usize = 64 * 1024;
/// Quanto tempo um endereço resolvido pelo DNS é reaproveitado (página, imagens e redirecionamentos do mesmo site).
const DNS_TTL_MS: u64 = 5 * 60 * 1000;
const BUF: usize = 2048;
const PAGE: usize = 4096;
/// 1 pagina de aneis + 16 de RX + 16 de TX.
const DMA_PAGES: u32 = 1 + (NDESC * BUF / PAGE) as u32 * 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct RxDesc { addr: u64, length: u16, csum: u16, status: u8, errors: u8, special: u16 }
#[repr(C)]
#[derive(Clone, Copy)]
struct TxDesc { addr: u64, length: u16, cso: u8, cmd: u8, status: u8, css: u8, special: u16 }

struct Nic {
    regs: sys::MmioRegion,
    mac: [u8; 6],
    va: u64,
    pa: u64,
    rx_cur: usize,
    tx_cur: usize,
}

impl Nic {
    fn rd(&self, off: usize) -> u32 { self.regs.read32(off).unwrap_or(0) }
    fn wr(&mut self, off: usize, v: u32) { let _ = self.regs.write32(off, v); }

    fn rx_desc(&self, i: usize) -> *mut RxDesc { (self.va as usize + i * 16) as *mut RxDesc }
    fn tx_desc(&self, i: usize) -> *mut TxDesc { (self.va as usize + 512 + i * 16) as *mut TxDesc }
    fn rx_buf(&self, i: usize) -> *mut u8 { (self.va as usize + PAGE + i * BUF) as *mut u8 }
    fn rx_buf_pa(&self, i: usize) -> u64 { self.pa + PAGE as u64 + (i * BUF) as u64 }
    fn tx_buf(&self, i: usize) -> *mut u8 { (self.va as usize + PAGE + NDESC * BUF + i * BUF) as *mut u8 }
    fn tx_buf_pa(&self, i: usize) -> u64 { self.pa + PAGE as u64 + (NDESC * BUF) as u64 + (i * BUF) as u64 }

    fn open() -> Result<Nic, i16> {
        let bdf = sys::pci_find(VENDOR, DEVICE, 0);
        if bdf < 0 { return Err(E_NO_NIC); }
        let bdf = bdf as u16;
        let base = sys::mmio_map(bdf, 0);
        if base < 0 { println!("[net] mmio_map falhou: {base}"); return Err(E_NO_NIC); }
        let (va, pa) = sys::dma_alloc(DMA_PAGES).map_err(|e| { println!("[net] dma_alloc falhou: {e}"); E_NO_NIC })?;
        let b = sys::pci_busmaster(bdf, true);
        if b < 0 { println!("[net] busmaster falhou: {b}"); return Err(E_NO_NIC); }
        let mut n = Nic { regs: unsafe { sys::MmioRegion::new(base as u64, 128 * 1024) }, mac: [0; 6], va, pa, rx_cur: 0, tx_cur: 0 };
        n.wr(IMC, 0xFFFF_FFFF);
        n.wr(CTRL, n.rd(CTRL) | CTRL_RST);
        sys::sleep_ms(20);
        n.wr(IMC, 0xFFFF_FFFF);
        n.wr(CTRL, n.rd(CTRL) | CTRL_SLU);
        let (lo, hi) = (n.rd(RAL0), n.rd(RAH0));
        n.mac = [lo as u8, (lo >> 8) as u8, (lo >> 16) as u8, (lo >> 24) as u8, hi as u8, (hi >> 8) as u8];
        if n.mac == [0; 6] { return Err(E_NO_NIC); }
        for i in 0..128 { n.wr(MTA + i * 4, 0); }
        // anel de recepcao: todos os buffers entregues a placa
        for i in 0..NDESC {
            unsafe { write_volatile(n.rx_desc(i), RxDesc { addr: n.rx_buf_pa(i), length: 0, csum: 0, status: 0, errors: 0, special: 0 }); }
        }
        n.wr(RDBAL, n.pa as u32);
        n.wr(RDBAH, (n.pa >> 32) as u32);
        n.wr(RDLEN, (NDESC * 16) as u32);
        n.wr(RDH, 0);
        fence(Ordering::SeqCst);
        n.wr(RDT, (NDESC - 1) as u32);
        n.wr(RCTL, RCTL_EN | RCTL_BAM | RCTL_SECRC);
        // anel de transmissao: todos "livres" (DD ligado)
        for i in 0..NDESC {
            unsafe { write_volatile(n.tx_desc(i), TxDesc { addr: n.tx_buf_pa(i), length: 0, cso: 0, cmd: 0, status: 1, css: 0, special: 0 }); }
        }
        let tpa = n.pa + 512;
        n.wr(TDBAL, tpa as u32);
        n.wr(TDBAH, (tpa >> 32) as u32);
        n.wr(TDLEN, (NDESC * 16) as u32);
        n.wr(TDH, 0);
        n.wr(TDT, 0);
        n.wr(TIPG, 0x0060_200A);
        n.wr(TCTL, TCTL_EN | TCTL_PSP | (0x0F << 4) | (0x40 << 12));
        Ok(n)
    }

    fn link_up(&self) -> bool { self.rd(STATUS) & STATUS_LU != 0 }

    fn tx_free(&self) -> bool { unsafe { read_volatile(self.tx_desc(self.tx_cur)).status & 1 != 0 } }

    /// Tira um quadro do anel de recepcao (e devolve o descritor a placa).
    fn pop_rx(&mut self) -> Option<Vec<u8>> {
        let i = self.rx_cur;
        let d = unsafe { read_volatile(self.rx_desc(i)) };
        if d.status & 1 == 0 { return None; }
        fence(Ordering::SeqCst);
        let len = (d.length as usize).min(BUF);
        let ok = d.status & 2 != 0 && d.errors == 0; // EOP e sem erro
        let frame = if ok { let mut v = vec![0u8; len]; unsafe { core::ptr::copy_nonoverlapping(self.rx_buf(i), v.as_mut_ptr(), len); } Some(v) } else { None };
        unsafe { write_volatile(self.rx_desc(i), RxDesc { addr: self.rx_buf_pa(i), length: 0, csum: 0, status: 0, errors: 0, special: 0 }); }
        fence(Ordering::SeqCst);
        self.wr(RDT, i as u32);
        self.rx_cur = (i + 1) % NDESC;
        match frame { Some(f) => Some(f), None => self.pop_rx() }
    }

    fn push_tx(&mut self, len: usize, fill: impl FnOnce(&mut [u8])) {
        let i = self.tx_cur;
        let len = len.min(BUF);
        let buf = unsafe { core::slice::from_raw_parts_mut(self.tx_buf(i), len) };
        fill(buf);
        unsafe { write_volatile(self.tx_desc(i), TxDesc { addr: self.tx_buf_pa(i), length: len as u16, cso: 0, cmd: 0x0B, status: 0, css: 0, special: 0 }); }
        fence(Ordering::SeqCst);
        self.tx_cur = (i + 1) % NDESC;
        self.wr(TDT, self.tx_cur as u32);
    }
}

/// A placa por onde a pilha fala: a e1000 (QEMU) ou o Wi-Fi QCA6174 (Surface Go), que entrega e recebe quadros Ethernet.
enum Net { E1000(Nic), Wifi(alloc::boxed::Box<athcore::driver::Driver<wifi::AthHw>>) }
impl Net {
    fn mac(&self) -> [u8; 6] { match self { Net::E1000(n) => n.mac, Net::Wifi(d) => d.mac } }
    fn tx_free(&self) -> bool { match self { Net::E1000(n) => n.tx_free(), Net::Wifi(d) => d.tx_ready() } }
}

struct RxTok(Vec<u8>);
struct TxTok<'a>(&'a mut Net);

impl RxToken for RxTok {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R { f(&self.0) }
}
impl TxToken for TxTok<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        match self.0 {
            Net::E1000(n) => {
                let mut out = None;
                n.push_tx(len, |b| out = Some(f(b)));
                out.expect("fill")
            }
            Net::Wifi(d) => {
                let mut v = vec![0u8; len];
                let r = f(&mut v);
                if !d.tx_eth(&v) { println!("[net] wi-fi: quadro descartado (sem vaga)"); }
                r
            }
        }
    }
}
impl Device for Net {
    type RxToken<'a> = RxTok;
    type TxToken<'a> = TxTok<'a>;
    fn receive(&mut self, _t: Instant) -> Option<(RxTok, TxTok<'_>)> {
        if !self.tx_free() { return None; }
        let f = match self { Net::E1000(n) => n.pop_rx()?, Net::Wifi(d) => d.rx_frames.pop_front()? };
        Some((RxTok(f), TxTok(self)))
    }
    fn transmit(&mut self, _t: Instant) -> Option<TxTok<'_>> { if self.tx_free() { Some(TxTok(self)) } else { None } }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ethernet;
        c.max_transmission_unit = 1500;
        // O smoltcp limita a janela TCP anunciada a `max_burst_size` segmentos. Com `Some(1)` (até a C3.101) a janela era
        // UM segmento (~1460 bytes): o servidor mandava 1,4 KB e esperava o ACK — uns 15-30 KB/s pelo Wi-Fi, e uma
        // página levava muitos segundos. Agora a janela cabe no anel de recepção de cada placa: Wi-Fi (128 buffers no
        // HTT) até 40 segmentos (~58 KB); e1000 (32 descritores) até 20 (~29 KB), com folga para não perder quadros.
        c.max_burst_size = Some(match self { Net::Wifi(_) => WIFI_BURST, Net::E1000(_) => E1000_BURST });
        c
    }
}

// ------------------------------------------------------------------ pilha
struct Stack {
    nic: Net,
    iface: Interface,
    sockets: SocketSet<'static>,
    dhcp: SocketHandle,
    dns: SocketHandle,
    ip: Option<Ipv4Cidr>,
    next_port: u16,
    tls_cfg: Option<alloc::sync::Arc<rustls::ClientConfig>>,
    /// Cache de DNS: (host, endereço, expira em ms). Antes, cada pedido (página, cada imagem, cada redirecionamento)
    /// perguntava de novo ao servidor DNS.
    dns_cache: Vec<(String, Ipv4Address, u64)>,
    /// Sockets abortados: saem do conjunto depois da próxima rodada (para o RST sair).
    closing: Vec<SocketHandle>,
    /// C22.9: rodadas seguidas da pilha em que nada mudou (com pedidos andando, o laço passa a dormir 1 ms depois de
    /// algumas: antes girava sem parar, ~98% de um núcleo durante a atualização, disputando a trava global com o som)
    idle_polls: u32,
    /// C24: número desta pilha (uma nova a cada troca de rede): conexões guardadas de outra pilha não valem mais.
    gen: u32,
}

static STACK_GEN: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);

fn now() -> Instant { Instant::from_millis(sys::time_ms() as i64) }

impl Stack {
    fn new(mut nic: Net) -> Stack {
        let mac = nic.mac();
        let mut cfg = Config::new(HardwareAddress::Ethernet(EthernetAddress(mac)));
        cfg.random_seed = sys::time_ms().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from_le_bytes([mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], 0x4E, 0x58]);
        let iface = Interface::new(cfg, &mut nic, now());
        let mut sockets = SocketSet::new(Vec::new());
        let dhcp = sockets.add(dhcpv4::Socket::new());
        let dns = sockets.add(dns::Socket::new(&[], Vec::new()));
        Stack { nic, iface, sockets, dhcp, dns, ip: None, next_port: 49152, tls_cfg: None, dns_cache: Vec::new(), closing: Vec::new(), idle_polls: 0,
            gen: STACK_GEN.fetch_add(1, core::sync::atomic::Ordering::Relaxed) }
    }

    /// Uma rodada: move quadros, avanca timers e aplica eventos do DHCP.
    fn pump(&mut self) {
        if let Net::Wifi(d) = &mut self.nic { d.poll(); }
        let t = now();
        let moved = matches!(self.iface.poll(t, &mut self.nic, &mut self.sockets), smoltcp::iface::PollResult::SocketStateChanged);
        self.idle_polls = if moved { 0 } else { self.idle_polls.saturating_add(1) };
        for h in core::mem::take(&mut self.closing) { self.sockets.remove(h); }
        // Copia o evento antes de mexer em outros sockets (o original empresta o SocketSet).
        enum Ev { None, Cfg(Ipv4Cidr, Option<Ipv4Address>, Vec<IpAddress>), Lost }
        let ev = match self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).poll() {
            None => Ev::None,
            Some(dhcpv4::Event::Configured(c)) => Ev::Cfg(c.address, c.router, c.dns_servers.iter().map(|s| IpAddress::Ipv4(*s)).collect()),
            Some(dhcpv4::Event::Deconfigured) => Ev::Lost,
        };
        match ev {
            Ev::None => {}
            Ev::Cfg(addr, router, servers) => {
                println!("[net] DHCP: ip {} gateway {:?} dns {:?}", addr, router, servers);
                self.iface.update_ip_addrs(|a| { a.clear(); let _ = a.push(IpCidr::Ipv4(addr)); });
                match router {
                    Some(r) => { let _ = self.iface.routes_mut().add_default_ipv4_route(r); }
                    None => { self.iface.routes_mut().remove_default_ipv4_route(); }
                }
                self.sockets.get_mut::<dns::Socket>(self.dns).update_servers(&servers);
                self.ip = Some(addr);
            }
            Ev::Lost => {
                if self.ip.is_some() { println!("[net] DHCP: configuracao perdida"); }
                self.iface.update_ip_addrs(|a| a.clear());
                self.iface.routes_mut().remove_default_ipv4_route();
                self.ip = None;
            }
        }
    }

    /// O enlace (Wi-Fi) subiu ou caiu: recomeca o DHCP do zero e esquece o endereco antigo.
    fn link_changed(&mut self) {
        self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).reset();
        self.iface.update_ip_addrs(|a| a.clear());
        self.iface.routes_mut().remove_default_ipv4_route();
        self.ip = None;
        self.dns_cache.clear();
    }

    fn dns_cached(&mut self, host: &str) -> Option<Ipv4Address> {
        let t = sys::time_ms();
        self.dns_cache.retain(|e| e.2 > t);
        self.dns_cache.iter().find(|e| e.0 == host).map(|e| e.1)
    }
    fn dns_remember(&mut self, host: &str, ip: Ipv4Address) {
        if self.dns_cache.len() >= 32 { self.dns_cache.remove(0); }
        self.dns_cache.push((String::from(host), ip, sys::time_ms() + DNS_TTL_MS));
    }
}

// ------------------------------------------------------------------ HTTP
fn mkdir_p() {
    for d in ["/tmp", "/downloads", "/cache"] { let _ = sys::mkdir(d); }
}

fn exists(p: &str) -> bool { sys::stat(p).is_ok() }

/// "/downloads/nome", sem sobrescrever: acrescenta -2, -3... antes da extensao (40 bytes no maximo).
fn unique_download(name: &str) -> String {
    let (stem, ext) = match name.rfind('.') { Some(i) if i > 0 => (&name[..i], &name[i..]), _ => (name, "") };
    for n in 1..100u32 {
        let suffix = if n == 1 { String::new() } else { alloc::format!("-{n}") };
        let keep = 40usize.saturating_sub(ext.len() + suffix.len()).min(stem.len());
        let cand = alloc::format!("/downloads/{}{}{}", &stem[..keep], suffix, ext);
        if !exists(&cand) { return cand; }
    }
    alloc::format!("/downloads/{name}")
}

// ------------------------------------------------------------------ C24 (N2): estado comum dos pedidos
/// Conexão parada esperando o próximo pedido ao mesmo servidor (HTTP/1.1 *keep-alive*).
struct Pooled { host: String, port: u16, tls: bool, sock: SocketHandle, t: Option<tls::Tls>, since: u64, gen: u32 }
/// No máximo tantas conexões paradas, e por quanto tempo (os servidores costumam fechar em 5–60 s).
const POOL_MAX: usize = 8;
const POOL_IDLE_MS: u64 = 15_000;

/// Cookies, conexões paradas e o índice do cache: vivem nos `Jobs` (sobrevivem à troca da pilha de rede).
struct Shared { jar: netcore::cookie::Jar, jar_dirty: bool, jar_saved: u64, pool: Vec<Pooled>, cache: netcore::cache::Index,
    reused: u32, fresh_conns: u32, cache_hits: u32, revalidated: u32 }

/// O índice do cache mora na memória: ao (re)nascer — boot ou auto-recuperação — o `net-svc` relê o que já está em
/// `/cache/http`. Corpo sem `.meta` (ou `.meta` estragado, ou tamanhos que não batem) é apagado; o que passar do teto
/// sai do mais antigo para o mais novo. Sem isso, cada reinício deixava arquivos órfãos crescendo no disco.
fn rebuild_cache_index() -> netcore::cache::Index {
    let dir = netcore::cache::DIR;
    let mut names: Vec<String> = Vec::new();
    let mut raw = [[0u8; 64]; 32];
    let mut start = 0u64;
    loop {
        let n = sys::readdir(dir, &mut raw, start);
        if n <= 0 { break; }
        for b in &raw[..n as usize] {
            let len = (b[5] as usize).min(56);
            if let Ok(name) = core::str::from_utf8(&b[8..8 + len]) { if name != "." && name != ".." && b[4] != 2 { names.push(String::from(name)); } }
        }
        start += n as u64;
        if names.len() > 20_000 { break; }
    }
    let mut ok: Vec<(String, u64, u64)> = Vec::new();
    for nm in &names {
        let Some(k) = nm.strip_suffix(".meta") else { continue };
        let m = read_all(&netcore::cache::meta_path(k), 64 * 1024).and_then(|t| netcore::cache::Meta::from_text(&String::from_utf8_lossy(&t)));
        let body = sys::stat(&netcore::cache::body_path(k)).ok().map(|(_, sz)| sz);
        match (m, body) {
            (Some(m), Some(sz)) if sz == m.size && sz <= netcore::cache::MAX_ENTRY => ok.push((String::from(k), sz, m.stored)),
            _ => { let _ = sys::unlink(&netcore::cache::meta_path(k)); let _ = sys::unlink(&netcore::cache::body_path(k)); }
        }
    }
    // corpos sem `.meta` (gravação interrompida)
    for nm in &names {
        if let Some(k) = nm.strip_suffix(".bin") { if !ok.iter().any(|e| e.0 == k) { let _ = sys::unlink(&netcore::cache::body_path(k)); } }
    }
    ok.sort_by_key(|e| e.2);
    let mut idx = netcore::cache::Index::new();
    for (k, sz, t) in &ok {
        for gone in idx.put(k, *sz, *t) { let _ = sys::unlink(&netcore::cache::body_path(&gone)); let _ = sys::unlink(&netcore::cache::meta_path(&gone)); }
    }
    if !ok.is_empty() { println!("[net] cache http: {} entradas, {} KiB relidas de {}", idx.len(), idx.total / 1024, dir); }
    idx
}

impl Shared {
    fn new() -> Shared {
        let mut jar = netcore::cookie::Jar::new();
        if let Some(t) = read_all(fer_rt::paths::COOKIES, 4 << 20) {
            let n = jar.load_text(&String::from_utf8_lossy(&t), sys::wall_time().unwrap_or(0));
            println!("[net] cookies: {} lidas de {}", n, fer_rt::paths::COOKIES);
        }
        let _ = sys::mkdir(netcore::cache::DIR);
        let cache = rebuild_cache_index();
        Shared { jar, jar_dirty: false, jar_saved: 0, pool: Vec::new(), cache, reused: 0, fresh_conns: 0, cache_hits: 0, revalidated: 0 }
    }
    /// Grava as cookies persistentes (no máximo a cada 5 s, e só se mudaram).
    fn save_jar(&mut self, force: bool) {
        let now = sys::time_ms();
        if !self.jar_dirty || (!force && now.saturating_sub(self.jar_saved) < 5_000) { return; }
        self.jar_dirty = false;
        self.jar_saved = now;
        let t = self.jar.to_text(sys::wall_time().unwrap_or(0));
        if !write_all(fer_rt::paths::COOKIES, t.as_bytes()) { println!("[net] cookies: nao consegui gravar {}", fer_rt::paths::COOKIES); }
    }
    /// Pega uma conexão parada com o mesmo servidor (viva, da pilha atual).
    fn take_conn(&mut self, st: &mut Stack, u: &Url) -> Option<(SocketHandle, Option<tls::Tls>)> {
        while let Some(i) = self.pool.iter().position(|c| c.host == u.host && c.port == u.port && c.tls == u.tls) {
            let c = self.pool.swap_remove(i);
            if c.gen != st.gen { continue; }
            let s = st.sockets.get::<tcp::Socket>(c.sock);
            if s.is_active() && s.may_send() && s.may_recv() && !s.can_recv() { return Some((c.sock, c.t)); }
            st.sockets.get_mut::<tcp::Socket>(c.sock).abort(); st.closing.push(c.sock);
        }
        None
    }
    /// Solta as paradas há muito tempo, as fechadas pelo servidor e as de outra pilha.
    fn prune(&mut self, st: Option<&mut Stack>) {
        let now = sys::time_ms();
        let Some(st) = st else { self.pool.clear(); return };
        let gen = st.gen;
        let mut keep = Vec::new();
        for c in core::mem::take(&mut self.pool) {
            if c.gen != gen { continue; }
            let s = st.sockets.get::<tcp::Socket>(c.sock);
            if now.saturating_sub(c.since) > POOL_IDLE_MS || !s.is_active() || !s.may_recv() || s.can_recv() {
                st.sockets.get_mut::<tcp::Socket>(c.sock).abort(); st.closing.push(c.sock);
            } else { keep.push(c); }
        }
        self.pool = keep;
    }
}

fn read_all(path: &str, max: usize) -> Option<Vec<u8>> {
    let fd = sys::open(path, fer_rt::abi::O_READ);
    if fd < 0 { return None; }
    let (mut out, mut b) = (Vec::new(), [0u8; 4096]);
    loop { let n = sys::read(fd as u64, &mut b); if n <= 0 || out.len() > max { break; } out.extend_from_slice(&b[..n as usize]); }
    sys::close(fd as u64);
    Some(out)
}
fn write_all(path: &str, data: &[u8]) -> bool {
    let fd = sys::open(path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fd < 0 { return false; }
    let mut off = 0;
    while off < data.len() { let n = sys::write(fd as u64, &data[off..(off + 64 * 1024).min(data.len())]); if n <= 0 { break; } off += n as usize; }
    sys::close(fd as u64);
    off == data.len()
}
/// Copia um arquivo (cache → resposta, resposta → cache). Devolve os bytes copiados.
fn copy_file(from: &str, to: &str, max: u64) -> Option<u64> {
    let fi = sys::open(from, fer_rt::abi::O_READ);
    if fi < 0 { return None; }
    let fo = sys::open(to, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
    if fo < 0 { sys::close(fi as u64); return None; }
    let mut b = vec![0u8; 64 * 1024];
    let mut n_total = 0u64;
    let ok = loop {
        let n = sys::read(fi as u64, &mut b);
        if n < 0 { break false; }
        if n == 0 { break true; }
        n_total += n as u64;
        if n_total > max || sys::write(fo as u64, &b[..n as usize]) != n { break false; }
    };
    sys::close(fi as u64); sys::close(fo as u64);
    if ok { Some(n_total) } else { let _ = sys::unlink(to); None }
}

// C3.107: VÁRIOS pedidos andam ao mesmo tempo. Cada pedido é uma máquina de estados (`Job`) que avança um pouco a
// cada volta do laço principal, sem esperar: página, imagens, scripts e os `fetch`/XHR das páginas não fazem mais fila
// um atrás do outro, e o Wi-Fi continua sendo atendido durante downloads longos.
struct Outcome { status: u16, error: i16, size: u32, name: String }

const IDLE_MS: u64 = 15_000;
const CONNECT_MS: u64 = 10_000;
/// Bytes lidos de um pedido por volta (os outros pedidos também precisam andar).
const SLICE: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase { Resolve, Connect, Handshake, Send, Head, Body }
enum Rd { Data(usize), Pending, Eof }
enum Adv { Pending, Done(Outcome), Redirect(String, u16), Retry }

/// Destino do corpo da resposta.
/// C23: `wire` = bytes do fio (o `Content-Length` conta estes); `raw` = bytes do conteúdo já sem `chunked`/`gzip` (o teto
/// do modo conta estes); `dec` tira os pedaços e descomprime.
struct BodyOut { fd: u64, path: String, name: String, status: u16, total: usize, raw: usize, wire: usize, cap: usize, want: Option<usize>, truncated: bool, slim: Option<netcore::slim::Slim>, slim_out: Vec<u8>, keep_on_error: bool, dec: netcore::http::Body, dbuf: Vec<u8>,
    /// C24: próximo aviso de progresso (`K_PROG`, modos de fluxo e download) e o total anunciado.
    prog_next: usize, prog_total: u64 }

struct Job {
    id: u32, from: u32, mode: u8,
    spec: FetchSpec, body: Vec<u8>,
    url: Url, hop: u8, phase: Phase,
    query: Option<dns::QueryHandle>, sock: Option<SocketHandle>, tls: Option<tls::Tls>,
    t_phase: u64, last: u64, sent: usize, req: Vec<u8>, head: Vec<u8>, out: Option<BodyOut>,
    /// C24: a conexão veio do *pool* (se cair antes da resposta, tenta uma vez numa nova); a resposta deixa a conexão
    /// ser guardada de novo (tamanho conhecido e sem `Connection: close`).
    reused: bool, retried: bool, keep: bool,
    /// C24: entrada recém-gravada no cache, para o índice (chave, tamanho, quando).
    evicted: Option<(String, u64, u64)>,
    /// C24: cache: a chave do endereço, a entrada velha sendo revalidada, e se esta resposta pode ser guardada.
    ckey: Option<String>, reval: Option<netcore::cache::Meta>, store: Option<netcore::cache::Meta>,
}

fn fail(error: i16, status: u16) -> Outcome { Outcome { status, error, size: 0, name: String::new() } }

impl Job {
    fn new(req: Request, from: u32, sh: &mut Shared) -> Result<Job, Outcome> {
        let (spec, body) = if req.mode == MODE_FETCH || req.mode == netcore::proto::MODE_STREAM {
            let spec = FetchSpec::decode(&req.url).ok_or(fail(E_PROTOCOL, 0))?;
            // corpo do pedido: a GUI grava em body_path(id) antes de pedir
            let p = body_path(req.id);
            let mut body = Vec::new();
            let fd = sys::open(&p, fer_rt::abi::O_READ);
            if fd >= 0 {
                let mut buf = [0u8; 4096];
                loop { let n = sys::read(fd as u64, &mut buf); if n <= 0 { break; } body.extend_from_slice(&buf[..n as usize]); if body.len() > MAX_FETCH_BODY { break; } }
                sys::close(fd as u64);
                let _ = sys::unlink(&p);
            }
            (spec, body)
        } else { (FetchSpec::get(&req.url), Vec::new()) };
        let url = Url::parse(&spec.url).map_err(|e| fail(e.code(), 0))?;
        let t = sys::time_ms();
        // C24: cache HTTP: só GET sem cabeçalhos da página (um `Range` é outro pedido), nos modos que vão para /cache
        let cacheable = spec.method == "GET" && spec.headers.is_empty() && matches!(req.mode, MODE_PAGE | MODE_IMAGE | MODE_SCRIPT | MODE_FETCH);
        let ckey = cacheable.then(|| netcore::cache::key(&url.to_string()));
        let mut reval = None;
        if let Some(k) = ckey.as_deref().filter(|k| sh.cache.has(k)) {
            let meta = read_all(&netcore::cache::meta_path(k), 64 * 1024).and_then(|t| netcore::cache::Meta::from_text(&String::from_utf8_lossy(&t))).filter(|m| m.url == url.to_string());
            match meta {
                Some(m) if m.fresh(sys::wall_time().unwrap_or(0)) => {
                    if let Some(n) = copy_file(&netcore::cache::body_path(k), &cache_path(req.id), netcore::cache::MAX_ENTRY) {
                        sh.cache.touch(k, sys::wall_time().unwrap_or(0));
                        sh.cache_hits += 1;
                        println!("[net] #{} do cache ({} KiB)", req.id, n / 1024);
                        return Err(Outcome { status: 200, error: 0, size: n as u32, name: if req.mode == MODE_FETCH { String::from(&m.content_type[..m.content_type.len().min(48)]) } else { String::new() } });
                    }
                    sh.cache.remove(k);
                }
                Some(m) if m.validatable() => reval = Some(m),
                _ => { sh.cache.remove(k); }
            }
        }
        Ok(Job { id: req.id, from, mode: req.mode, spec, body, url, hop: 0, phase: Phase::Resolve, query: None, sock: None, tls: None, t_phase: t, last: t, sent: 0, req: Vec::new(), head: Vec::new(), out: None,
            reused: false, retried: false, keep: false, evicted: None, ckey, reval, store: None })
    }

    /// C24: monta o pedido (conexão mantida, cookies, cabeçalhos da página e, revalidando, os condicionais).
    fn build(&mut self, sh: &Shared) {
        let ck = sh.jar.header(&self.url, sys::wall_time().unwrap_or(0));
        let mut extra = self.spec.headers.clone();
        if self.hop == 0 { if let Some(m) = &self.reval { extra.extend(m.conditional()); } }
        self.req = build_request_h(&self.url, &self.spec.method, &self.spec.content_type, &self.body, ck.as_deref(), &extra, true);
    }

    /// C24: terminou bem e a conexão pode servir o próximo pedido ao mesmo servidor: vai para o *pool*.
    fn park(&mut self, st: &mut Stack, sh: &mut Shared) -> bool {
        if !self.keep { return false; }
        let Some(h) = self.sock.take() else { return false };
        let s = st.sockets.get::<tcp::Socket>(h);
        if !(s.is_active() && s.may_send() && s.may_recv()) || sh.pool.len() >= POOL_MAX { self.sock = Some(h); return false; }
        sh.pool.push(Pooled { host: self.url.host.clone(), port: self.url.port, tls: self.url.tls, sock: h, t: self.tls.take(), since: sys::time_ms(), gen: st.gen });
        true
    }

    fn go(&mut self, p: Phase) { self.phase = p; self.t_phase = sys::time_ms(); self.last = self.t_phase; }

    /// Solta o socket, a consulta de DNS e (com erro) o arquivo parcial.
    fn cleanup(&mut self, st: &mut Stack, ok: bool) {
        if let Some(q) = self.query.take() { st.sockets.get_mut::<dns::Socket>(st.dns).cancel_query(q); }
        if let Some(h) = self.sock.take() { st.sockets.get_mut::<tcp::Socket>(h).abort(); st.closing.push(h); }
        self.tls = None;
        if let Some(o) = self.out.take() { sys::close(o.fd); if !ok && !o.keep_on_error { let _ = sys::unlink(&o.path); } }
    }

    /// Redirecionamento: recomeça no endereço novo (fetch POST + 301/302/303 vira GET sem corpo).
    fn redirect(&mut self, st: &mut Stack, loc: &str, status: u16) -> Result<(), i16> {
        self.cleanup(st, false);
        self.hop += 1;
        if self.hop > MAX_REDIRECTS { return Err(E_REDIRECTS); }
        self.url = resolve(&self.url, loc).map_err(|_| E_REDIRECTS)?;
        let mut spec = self.spec.after_redirect(status);
        if spec.method == "GET" && self.spec.method != "GET" { self.body.clear(); }
        spec.url = self.url.to_string();
        self.spec = spec;
        println!("[net] #{} redirecionando para {}", self.id, self.url.to_string());
        self.sent = 0; self.head.clear(); self.req.clear();
        self.reval = None; self.reused = false; self.keep = false;
        self.go(Phase::Resolve);
        Ok(())
    }

    fn read(&mut self, st: &mut Stack, out: &mut [u8]) -> Result<Rd, i16> {
        let h = self.sock.ok_or(E_PROTOCOL)?;
        let s = st.sockets.get_mut::<tcp::Socket>(h);
        match self.tls.as_mut() {
            Some(t) => {
                t.drive(s)?;
                if t.has_plain() { return Ok(Rd::Data(t.take(out))); }
                Ok(if t.eof(s) { Rd::Eof } else { Rd::Pending })
            }
            None => {
                if s.can_recv() { return Ok(Rd::Data(s.recv_slice(out).map_err(|_| E_PROTOCOL)?)); }
                Ok(if !s.may_recv() { Rd::Eof } else { Rd::Pending })
            }
        }
    }

    /// Avança o que der sem esperar. C23: `jar` = as cookies (vivem nos `Jobs`, sobrevivem à troca da pilha de rede).
    fn step(&mut self, st: &mut Stack, tmp: &mut [u8], sh: &mut Shared) -> Result<Adv, i16> {
        loop {
            let now = sys::time_ms();
            match self.phase {
                Phase::Resolve => {
                    if st.ip.is_none() { return Err(E_NO_LINK); }
                    // C24: conexão mantida com o mesmo servidor: sem DNS, sem TCP, sem handshake TLS
                    if !self.retried {
                        if let Some((h, t)) = sh.take_conn(st, &self.url) {
                            self.sock = Some(h); self.tls = t; self.reused = true;
                            sh.reused += 1;
                            self.build(sh);
                            self.go(Phase::Send);
                            continue;
                        }
                    }
                    sh.fresh_conns += 1;
                    let ip = if let Some(o) = self.url.ipv4() { Ipv4Address::new(o[0], o[1], o[2], o[3]) }
                    else if let Some(ip) = st.dns_cached(&self.url.host) { ip }
                    else {
                        let q = match self.query { Some(q) => q, None => {
                            let cx = st.iface.context();
                            let q = st.sockets.get_mut::<dns::Socket>(st.dns).start_query(cx, &self.url.host, DnsQueryType::A).map_err(|_| E_DNS)?;
                            self.query = Some(q);
                            q
                        } };
                        match st.sockets.get_mut::<dns::Socket>(st.dns).get_query_result(q) {
                            Ok(addrs) => {
                                self.query = None;
                                let ip = addrs.iter().find_map(|a| match a { IpAddress::Ipv4(v) => Some(*v) }).ok_or(E_DNS)?;
                                let host = self.url.host.clone();
                                st.dns_remember(&host, ip);
                                ip
                            }
                            Err(dns::GetQueryResultError::Pending) => {
                                if now - self.t_phase > CONNECT_MS { return Err(E_TIMEOUT); }
                                return Ok(Adv::Pending);
                            }
                            Err(_) => { self.query = None; return Err(E_DNS); }
                        }
                    };
                    // TLS configurado ANTES de abrir a conexão: sem RDRAND/relógio o HTTPS é recusado sem tocar na rede
                    self.tls = if self.url.tls {
                        let cfg = match st.tls_cfg.clone() { Some(c) => c, None => { let c = tls::config()?; st.tls_cfg = Some(c.clone()); c } };
                        Some(tls::Tls::new(cfg, &self.url.host)?)
                    } else { None };
                    let h = st.sockets.add(tcp::Socket::new(tcp::SocketBuffer::new(vec![0u8; TCP_RX]), tcp::SocketBuffer::new(vec![0u8; 16 * 1024])));
                    self.sock = Some(h);
                    let port = st.next_port;
                    st.next_port = if st.next_port >= 65000 { 49152 } else { st.next_port + 1 };
                    let cx = st.iface.context();
                    st.sockets.get_mut::<tcp::Socket>(h).connect(cx, IpEndpoint::new(IpAddress::Ipv4(ip), self.url.port), port).map_err(|_| E_CONNECT)?;
                    st.sockets.get_mut::<tcp::Socket>(h).set_timeout(Some(Duration::from_secs(20)));
                    self.build(sh);
                    self.go(Phase::Connect);
                    return Ok(Adv::Pending); // a conexão só anda depois de uma rodada da pilha
                }
                Phase::Connect => {
                    let s = st.sockets.get::<tcp::Socket>(self.sock.ok_or(E_CONNECT)?);
                    if s.may_send() { self.go(if self.tls.is_some() { Phase::Handshake } else { Phase::Send }); continue; }
                    if !s.is_active() { return Err(E_CONNECT); }
                    if now - self.t_phase > CONNECT_MS { return Err(E_TIMEOUT); }
                    return Ok(Adv::Pending);
                }
                Phase::Handshake => {
                    let h = self.sock.ok_or(E_TLS)?;
                    let t = self.tls.as_mut().ok_or(E_TLS)?;
                    t.drive(st.sockets.get_mut::<tcp::Socket>(h))?;
                    if t.ready() { self.go(Phase::Send); continue; }
                    if !st.sockets.get::<tcp::Socket>(h).is_active() { return Err(E_TLS); }
                    if now - self.t_phase > 30_000 { return Err(E_TIMEOUT); }
                    return Ok(Adv::Pending);
                }
                Phase::Send => {
                    let h = self.sock.ok_or(E_CONNECT)?;
                    let s = st.sockets.get_mut::<tcp::Socket>(h);
                    let done = match self.tls.as_mut() {
                        Some(t) => { if self.sent == 0 { t.queue(&self.req); self.sent = self.req.len().max(1); } t.drive(s)?; t.flushed() }
                        None => { if s.can_send() { self.sent += s.send_slice(&self.req[self.sent..]).map_err(|_| E_CONNECT)?; } self.sent >= self.req.len() }
                    };
                    if done { self.go(Phase::Head); continue; }
                    if !st.sockets.get::<tcp::Socket>(h).is_active() { return Err(E_CONNECT); }
                    if now - self.t_phase > CONNECT_MS * 2 { return Err(E_TIMEOUT); }
                    return Ok(Adv::Pending);
                }
                Phase::Head => {
                    match self.read(st, tmp)? {
                        Rd::Data(n) => { self.head.extend_from_slice(&tmp[..n]); self.last = now; }
                        Rd::Eof => if parse_head(&self.head).is_none() {
                            // C24: conexão guardada que o servidor fechou enquanto parada: tenta uma vez numa nova
                            if self.reused && self.head.is_empty() && !self.retried && matches!(self.spec.method.as_str(), "GET" | "HEAD") { return Ok(Adv::Retry); }
                            return Err(E_PROTOCOL);
                        },
                        Rd::Pending => { if now - self.last > IDLE_MS { return Err(E_TIMEOUT); } }
                    }
                    let mut head = match parse_head(&self.head) {
                        Some(Ok(hd)) => hd,
                        Some(Err(())) => return Err(E_PROTOCOL),
                        None => { if self.head.len() > 64 * 1024 { return Err(E_PROTOCOL); } return Ok(Adv::Pending); }
                    };
                    let leftover = self.head.split_off(head.len);
                    // C23: as cookies valem já (inclusive no pedido do redirecionamento)
                    let wall = sys::wall_time().unwrap_or(0);
                    for c in &head.set_cookies { if sh.jar.store(&self.url, c, wall) { sh.jar_dirty = true; } }
                    // C24: a conexão pode ser guardada depois (corpo com tamanho conhecido, sem `Connection: close`)
                    self.keep = !head.conn_close && (head.chunked || head.content_length.is_some() || head.status == 304 || head.status == 204);
                    // C24: revalidação: "não mudou" serve o corpo guardado
                    if head.status == 304 {
                        if let (Some(mut m), Some(k)) = (self.reval.take(), self.ckey.clone()) {
                            if let Some(n) = copy_file(&netcore::cache::body_path(&k), &cache_path(self.id), netcore::cache::MAX_ENTRY) {
                                m.refresh(&head, wall);
                                let _ = write_all(&netcore::cache::meta_path(&k), m.to_text().as_bytes());
                                sh.cache.touch(&k, wall);
                                sh.revalidated += 1;
                                println!("[net] #{} nao mudou (304): do cache, {} KiB", self.id, n / 1024);
                                return Ok(Adv::Done(Outcome { status: 200, error: 0, size: n as u32, name: if self.mode == MODE_FETCH { String::from(&m.content_type[..m.content_type.len().min(48)]) } else { String::new() } }));
                            }
                        }
                    }
                    if is_redirect(head.status) { if let Some(l) = head.location.clone() { return Ok(Adv::Redirect(l, head.status)); } }
                    let coding = netcore::http::Coding::from_header(&head.encoding).ok_or(E_PROTOCOL)?;
                    // destino do corpo: download explícito, ou página cujo conteúdo não é texto (zip, imagem, pdf...)
                    let is_text = head.content_type.is_empty() || head.content_type.starts_with("text/");
                    let ok = (200..300).contains(&head.status);
                    let wants_file = self.mode == MODE_DOWNLOAD || (self.mode == MODE_PAGE && ok && !is_text);
                    if wants_file && !ok { return Ok(Adv::Done(Outcome { status: head.status, error: 0, size: 0, name: String::new() })); }
                    mkdir_p();
                    let streaming = self.mode == netcore::proto::MODE_STREAM;
                    let (path, name) = if wants_file {
                        let n = netcore::download_name(&self.url, head.disposition_name.as_deref(), &head.content_type);
                        let p = unique_download(&n);
                        let shown = String::from(&p["/downloads/".len()..]);
                        (p, shown)
                    } else if self.mode == MODE_FETCH || streaming {
                        (cache_path(self.id), String::from(&head.content_type[..head.content_type.len().min(48)]))
                    } else { (cache_path(self.id), String::new()) };
                    let fd = sys::open(&path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
                    // C25.1: sem arquivo livre (ou sem espaço) no /cache: o cache HTTP é esvaziado para a próxima tentativa
                    if fd < 0 { println!("[net] open {} falhou: {}", path, fd); if path.starts_with("/cache/") { PURGE.store(true, Ordering::Relaxed); } return Err(E_FS); }
                    // C23: depois de redirecionamentos, o endereço final (os links relativos da página partem dele)
                    if self.hop > 0 {
                        let up = netcore::proto::url_path(self.id);
                        let uf = sys::open(&up, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
                        if uf >= 0 { let _ = sys::write(uf as u64, self.url.to_string().as_bytes()); sys::close(uf as u64); }
                    }
                    // Página HTML: passa pelo enxugador (tira svg/comentários; mantém o JavaScript clássico com teto)
                    let slim = (self.mode == MODE_PAGE && !wants_file && head.content_type.contains("html")).then(netcore::slim::Slim::new);
                    let cap = match self.mode { MODE_IMAGE => MAX_IMG_BODY, MODE_SCRIPT => MAX_SCRIPT_BODY, MODE_FETCH => MAX_FETCH_BODY, MODE_PAGE if !wants_file => MAX_HTML, _ => MAX_BODY };
                    // C24: guardar no cache depois (só o que vai para /cache, inteiro e pequeno)
                    self.store = (self.ckey.is_some() && !wants_file && netcore::cache::storable(&self.spec.method, &head) && self.hop == 0)
                        .then(|| netcore::cache::Meta::from_head(&self.url.to_string(), &head, wall, 0));
                    // C24: respostas sem corpo (HEAD, 204, 304, 1xx): com a conexão mantida o servidor não fecha para dizer
                    // que acabou; sem isto o pedido esperaria o fim por 15 s
                    let no_body = self.spec.method == "HEAD" || matches!(head.status, 100..=199 | 204 | 304);
                    if no_body { head.content_length = Some(0); head.chunked = false; }
                    let dec = netcore::http::Body::new(head.chunked, coding);
                    let prog = streaming || self.mode == MODE_DOWNLOAD;
                    // o total do conteúdo: Content-Length (se não comprimido) ou o fim do Content-Range
                    let total = if head.encoding.is_empty() || head.encoding == "identity" { head.content_length.unwrap_or(0) } else { 0 };
                    let total = head.content_range.as_deref().and_then(|r| r.rsplit('/').next()).and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(total);
                    self.out = Some(BodyOut { fd: fd as u64, path, name, status: head.status, total: 0, raw: 0, wire: 0, cap, want: head.content_length.map(|n| n as usize), truncated: false, slim, slim_out: Vec::new(), keep_on_error: false, dec, dbuf: Vec::new(),
                        prog_next: if prog { netcore::proto::PROG_STEP } else { usize::MAX }, prog_total: total });
                    self.go(Phase::Body);
                    if !leftover.is_empty() { self.wire_in(&leftover)?; }
                    continue;
                }
                Phase::Body => {
                    let mut got = 0;
                    loop {
                        let o = self.out.as_ref().ok_or(E_FS)?;
                        if o.truncated || o.dec.wire_done() || (!o.dec.chunked() && o.want.is_some_and(|w| o.wire >= w)) { return self.finish(); }
                        if got >= SLICE { return Ok(Adv::Pending); }
                        match self.read(st, tmp)? {
                            Rd::Data(n) => {
                                self.last = now;
                                got += n;
                                self.wire_in(&tmp[..n])?;
                            }
                            Rd::Eof => return self.finish(),
                            Rd::Pending => { if now - self.last > IDLE_MS { return Err(E_TIMEOUT); } return Ok(Adv::Pending); }
                        }
                    }
                }
            }
        }
    }

    /// C23: bytes do fio: tira os pedaços e descomprime (até o teto do modo) e grava o conteúdo.
    fn wire_in(&mut self, w: &[u8]) -> Result<(), i16> {
        let o = self.out.as_mut().ok_or(E_FS)?;
        // além do Content-Length, o resto é lixo da conexão (o fim já chegou)
        let w = match o.want.filter(|_| !o.dec.chunked()) { Some(want) => &w[..w.len().min(want.saturating_sub(o.wire))], None => w };
        o.wire += w.len();
        let room = o.cap.saturating_sub(o.raw).saturating_add(1); // 1 a mais: saber que passou do teto
        let mut buf = core::mem::take(&mut o.dbuf);
        buf.clear();
        let r = o.dec.feed(w, &mut buf, room);
        let fim = o.dec.wire_done() || (!o.dec.chunked() && o.want.is_some_and(|want| o.wire >= want));
        let res = match r { Ok(()) => self.write(&buf, fim), Err(_) => Err(E_PROTOCOL) };
        if let Some(o) = self.out.as_mut() { o.dbuf = buf; }
        res
    }

    /// Grava um pedaço do conteúdo (pelo enxugador, se for página), respeitando o teto do modo.
    fn write(&mut self, d: &[u8], last: bool) -> Result<(), i16> {
        let o = self.out.as_mut().ok_or(E_FS)?;
        let take = d.len().min(o.cap.saturating_sub(o.raw));
        o.raw += take;
        if take < d.len() { o.truncated = true; }
        let data: &[u8] = match o.slim.as_mut() {
            Some(sl) => { o.slim_out.clear(); sl.feed(&d[..take], &mut o.slim_out); if last || o.truncated { sl.finish(&mut o.slim_out); } &o.slim_out }
            None => &d[..take],
        };
        if !data.is_empty() {
            let w = sys::write(o.fd, data);
            if w == -27 || w == -28 {
                // EFBIG/ENOSPC: salva o que coube; C25.1: se foi o /cache que encheu, o cache HTTP sai para abrir espaço
                if o.path.starts_with("/cache/") { PURGE.store(true, Ordering::Relaxed); }
                o.truncated = true;
                return Ok(());
            }
            if w != data.len() as i64 { return Err(E_FS); }
        }
        o.total += data.len();
        // C24: resposta em fluxo: avisa quem pediu a cada PROG_STEP bytes gravados
        if o.total >= o.prog_next {
            o.prog_next = o.total + netcore::proto::PROG_STEP;
            // C27: pela volta de quem pediu (evento: o progresso não espera lugar; um perdido, o próximo atualiza)
            let _ = fer_rt::rodovia::avisar(self.from, netcore::proto::K_PROG, &netcore::proto::encode_prog(self.id, o.total as u64, o.prog_total));
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<Adv, i16> {
        self.write(&[], true)?; // resto pendente do enxugador
        let o = self.out.take().ok_or(E_FS)?;
        sys::close(o.fd);
        if o.raw != o.total { println!("[net] #{}: {} KiB recebidos, {} KiB gravados (enxugado)", self.id, o.raw / 1024, o.total / 1024); }
        // C22.8: a conexão fechou antes do Content-Length: a resposta está incompleta (antes saía como completa e um bloco
        // de atualização curto derrubava a instalação)
        // C23: com `chunked`, incompleto = a conexão fechou antes do pedaço zero
        let short = if o.dec.chunked() { !o.dec.wire_done() && !o.truncated } else { o.want.is_some_and(|w| o.wire < w) };
        if short { println!("[net] #{}: conexao fechada com {} de {} KiB: resposta incompleta", self.id, o.wire / 1024, o.want.unwrap_or(0) / 1024); }
        if o.truncated || short { self.keep = false; self.store = None; }
        // C24: o corpo inteiro vai para o cache (cópia do arquivo da resposta)
        if let (Some(mut m), Some(k)) = (self.store.take(), self.ckey.clone()) {
            if (o.total as u64) <= netcore::cache::MAX_ENTRY {
                if let Some(n) = copy_file(&o.path, &netcore::cache::body_path(&k), netcore::cache::MAX_ENTRY) {
                    m.size = n;
                    if write_all(&netcore::cache::meta_path(&k), m.to_text().as_bytes()) { self.evicted = Some((k, n, m.stored)); }
                }
            }
        }
        Ok(Adv::Done(Outcome { status: o.status, error: if o.truncated || short { E_TRUNCATED } else { 0 }, size: o.total as u32, name: o.name }))
    }
}

/// C25.1: pedido para esvaziar o cache HTTP (o /cache encheu ou acabou o número de arquivos).
static PURGE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Pedidos em andamento e na fila (até `MAX_PARALLEL` ao mesmo tempo).
struct Jobs { run: Vec<Job>, queue: Vec<(Request, u32)>, tmp: Vec<u8>, sh: Shared }
impl Jobs {
    fn new() -> Jobs { Jobs { run: Vec::new(), queue: Vec::new(), tmp: vec![0u8; 16 * 1024], sh: Shared::new() } }
    fn busy(&self) -> bool { !self.run.is_empty() || !self.queue.is_empty() }
    /// Começa o que couber da fila e avança todos.
    fn tick(&mut self, st: &mut Option<Stack>) {
        // C25.1: o /cache encheu (espaço ou número de arquivos): o cache HTTP sai inteiro, e o pedido que falhou dá certo
        // na próxima tentativa (o atualizador e as páginas tentam de novo sozinhos)
        if PURGE.swap(false, Ordering::Relaxed) {
            let ks = self.sh.cache.clear();
            for k in &ks { let _ = sys::unlink(&netcore::cache::body_path(k)); let _ = sys::unlink(&netcore::cache::meta_path(k)); }
            println!("[net] /cache cheio: cache HTTP esvaziado ({} entradas) para abrir espaço", ks.len());
        }
        while self.run.len() < MAX_PARALLEL && !self.queue.is_empty() {
            let (req, from) = self.queue.remove(0);
            println!("[net] #{} {} (modo {})", req.id, if req.mode == MODE_FETCH { req.url.replace('\x1f', " ") } else { req.url.clone() }, req.mode);
            if st.is_none() { reply(from, req.id, fail(E_NO_NIC, 0)); continue; }
            let id = req.id;
            match Job::new(req, from, &mut self.sh) { Ok(j) => self.run.push(j), Err(o) => reply(from, id, o) }
        }
        self.sh.save_jar(false);
        self.sh.prune(st.as_mut());
        let Some(s) = st.as_mut() else { return };
        let mut i = 0;
        while i < self.run.len() {
            let r = self.run[i].step(s, &mut self.tmp, &mut self.sh);
            // C24: a conexão guardada caiu antes da resposta (ou deu erro nela): uma tentativa numa conexão nova
            let r = match r {
                Err(_) | Ok(Adv::Retry) if self.run[i].reused && !self.run[i].retried && self.run[i].head.is_empty() && matches!(self.run[i].spec.method.as_str(), "GET" | "HEAD") => {
                    let j = &mut self.run[i];
                    println!("[net] #{} conexao guardada estava fechada; tentando numa nova", j.id);
                    j.cleanup(s, false);
                    j.retried = true; j.reused = false; j.sent = 0; j.req.clear();
                    j.go(Phase::Resolve);
                    Ok(Adv::Pending)
                }
                Ok(Adv::Retry) => Err(E_PROTOCOL),
                r => r,
            };
            let end = match r {
                Ok(Adv::Pending) => None,
                Ok(Adv::Redirect(loc, status)) => match self.run[i].redirect(s, &loc, status) { Ok(()) => None, Err(e) => Some(fail(e, 0)) },
                Ok(Adv::Done(o)) => Some(o),
                Ok(Adv::Retry) => Some(fail(E_PROTOCOL, 0)),
                Err(e) => Some(fail(e, 0)),
            };
            match end {
                None => i += 1,
                Some(o) => {
                    let mut j = self.run.remove(i);
                    if let Some((k, n, t)) = j.evicted.take() {
                        for gone in self.sh.cache.put(&k, n, t) { let _ = sys::unlink(&netcore::cache::body_path(&gone)); let _ = sys::unlink(&netcore::cache::meta_path(&gone)); }
                    }
                    // C24: a conexão volta para o pool se a resposta terminou inteira e o servidor deixou
                    if !(o.error == 0 && j.park(s, &mut self.sh)) { j.keep = false; }
                    j.cleanup(s, o.error == 0 || o.error == E_TRUNCATED);
                    println!("[net] #{} resultado: status {} erro {} tamanho {}", j.id, o.status, o.error, o.size);
                    reply(j.from, j.id, o);
                }
            }
        }
    }
    /// O enlace caiu: tudo o que estava andando falha (a fila espera a rede voltar).
    fn link_lost(&mut self, st: &mut Option<Stack>) {
        let Some(s) = st.as_mut() else { return };
        for mut j in core::mem::take(&mut self.run) { j.cleanup(s, false); reply(j.from, j.id, fail(E_NO_LINK, 0)); }
    }
}

fn reply(to: u32, id: u32, o: Outcome) {
    let d = Done { id, status: o.status, error: o.error, size: o.size, name: o.name };
    // C27: o fim de um pedido vai pela VOLTA de quem pediu (a ida dele fica para os comandos). Recusado (volta cheia),
    // guarda e tenta nas próximas voltas deste serviço, sem parar
    send_volta(to, K_DONE, &encode_done(&d));
}

/// C27: eventos para a volta dos clientes que esperam lugar (`(destino, tipo, dados)`).
struct Held(core::cell::UnsafeCell<Vec<(u32, u16, Vec<u8>)>>);
// SEGURANCA: o net-svc tem uma thread so
unsafe impl Sync for Held {}
static HELD: Held = Held(core::cell::UnsafeCell::new(Vec::new()));
fn held() -> &'static mut Vec<(u32, u16, Vec<u8>)> { unsafe { &mut *HELD.0.get() } }
/// Evento pela volta de `to`; recusado, guardado (até 256) para `flush_volta`. Nunca espera.
fn send_volta(to: u32, kind: u16, p: &[u8]) {
    flush_volta();
    if !held().iter().any(|h| h.0 == to) && fer_rt::rodovia::avisar(to, kind, p) >= 0 { return; }
    let h = held();
    if h.len() < 256 { h.push((to, kind, p.to_vec())); } else { println!("[net] volta de {} cheia: aviso {:#x} perdido", to, kind); }
}
/// Manda o que estava guardado, na ordem de cada destino (um destino cheio não segura os outros).
fn flush_volta() {
    let h = held();
    let mut blocked: u32 = 0; // bit = destino cheio nesta passada
    h.retain(|(to, k, p)| {
        let bit = if *to < 32 { 1u32 << to } else { 0 };
        if blocked & bit != 0 { return true; }
        if fer_rt::rodovia::avisar(*to, *k, p) >= 0 { return false; }
        if fer_rt::rodovia::avisar(*to, *k, p) == -3 { return false; } // destino sumiu (o app fechou)
        blocked |= bit;
        true
    });
}

// ------------------------------------------------------------------ servico
fn state_msg(st: &Option<Stack>) -> Vec<u8> {
    let mut v = vec![0u8; 12];
    v[11] = tls::available() as u8;
    if let Some(s) = st {
        v[0] = if s.ip.is_some() { 2 } else { 1 };
        if let Some(ip) = s.ip { v[1..5].copy_from_slice(&ip.address().octets()); }
        v[5..11].copy_from_slice(&s.nic.mac());
    }
    v
}

/// C3.186: caixa de entrada local. A fila do kernel tem 8 lugares e os comandos longos do Wi-Fi (ligar = carregar o
/// firmware, conectar) rodam por segundos dentro de uma volta do laco: antes ninguem lia a fila nesse tempo, ela enchia e
/// a interface ficava tentando mandar. Agora, cada pausa do driver (`AthHw::sleep_ms`) guarda aqui o que chegou, e o laco
/// atende na ordem.
struct Inbox(core::cell::UnsafeCell<Option<alloc::collections::VecDeque<[u8; 72]>>>);
// SEGURANCA: o net-svc tem uma thread so; a caixa nunca e usada de dois lugares ao mesmo tempo
unsafe impl Sync for Inbox {}
static INBOX: Inbox = Inbox(core::cell::UnsafeCell::new(None));
const INBOX_MAX: usize = 1024;
fn inbox() -> &'static mut alloc::collections::VecDeque<[u8; 72]> {
    // SEGURANCA: idem (uma thread; nenhuma referencia anterior sobrevive a chamada)
    unsafe { (*INBOX.0.get()).get_or_insert_with(alloc::collections::VecDeque::new) }
}
/// Guarda o que estiver na fila do kernel (chamado nas pausas do driver do Wi-Fi).
pub fn stash_incoming() {
    let q = inbox();
    let mut m = [0u8; 72];
    while q.len() < INBOX_MAX && sys::recv_nowait(&mut m) >= 0 { q.push_back(m); }
}
/// Proxima mensagem: primeiro as guardadas, depois a fila do kernel.
fn next_msg(buf: &mut [u8; 72]) -> i64 {
    if let Some(m) = inbox().pop_front() { *buf = m; return (m[6] as i64).min(64); }
    sys::recv_nowait(buf)
}

fn main() -> u8 {
    println!("[net] iniciando (caps {:#x}); HTTPS: {}", sys::caps(), if tls::available() { "disponivel (RDRAND + relogio)" } else { "INDISPONIVEL (sem RDRAND ou sem relogio; no QEMU use -cpu max)" });
    let mut st = match Nic::open() {
        Ok(n) => { println!("[net] e1000 pronto, mac {:02x?}, link {}", n.mac, if n.link_up() { "ligado" } else { "desligado" }); Some(Stack::new(Net::E1000(n))) }
        Err(e) => { println!("[net] sem placa de rede ({})", error_text(e)); None }
    };
    mkdir_p();
    // C3.184: um montador por cliente (a interface e o navegador em processo proprio pedem ao mesmo tempo; as partes
    // de um pedido nao podem se misturar com as de outro)
    let mut asms: Vec<(u32, Assembler)> = Vec::new();
    let mut announced = false;
    let mut ctl = wifi::Ctl::new();
    let mut gui: Option<u32> = None;
    let mut buf = [0u8; 72];
    let mut jobs = Jobs::new();
    loop {
        if let Some(s) = st.as_mut() {
            s.pump();
            if !announced && s.ip.is_some() { announced = true; println!("[net] rede pronta"); }
            let mut changed = false;
            if let Net::Wifi(d) = &mut s.nic {
                changed = ctl.notices(d).is_some();
                ctl.tick(d);
            }
            if changed { s.link_changed(); announced = false; }
        }
        if st.as_ref().is_some_and(|s| s.ip.is_none()) && !jobs.run.is_empty() { jobs.link_lost(&mut st); }
        jobs.tick(&mut st);
        if let Some(s) = st.as_mut() { if jobs.busy() { s.pump(); } }
        wifi_flush(&mut ctl, &st, gui);
        let n = next_msg(&mut buf);
        if n >= 0 {
            let from = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
            let kind = u16::from_le_bytes([buf[4], buf[5]]);
            let len = (buf[6] as usize).min(64);
            let payload = &buf[8..8 + len];
            match kind {
                K_HELLO => send_volta(from, K_STATE, &state_msg(&st)),
                K_REQ => {
                    // não espera: o pedido entra na fila e anda junto com os outros
                    let k = match asms.iter().position(|a| a.0 == from) { Some(k) => k, None => { if asms.len() >= 8 { asms.remove(0); } asms.push((from, Assembler::default())); asms.len() - 1 } };
                    if let Some(req) = asms[k].1.feed(payload) { jobs.queue.push((req, from)); }
                }
                netcore::proto::wifi::K_WIFI => {
                    gui = Some(from);
                    let p = payload.to_vec();
                    wifi_cmd(&mut ctl, &mut st, &p, from);
                }
                _ => {}
            }
            continue;
        }
        // com pedidos andando, só cede a CPU; parado, dorme um pouco
        // C22.9: com pedidos andando mas a rede quieta há algumas rodadas (esperando o servidor), 1 ms em vez de girar
        let quiet = st.as_ref().is_some_and(|s| s.idle_polls >= 8);
        // C22.9: parada (sem pedidos e nada mudando há ~100 rodadas), 20 ms: a 2 ms o Wi-Fi acordava o processador 500
        // vezes por segundo à toa (ele não descia aos estados fundos e o tablet esquentava). Um pedido novo espera no
        // máximo isso; qualquer mudança na pilha volta ao ritmo rápido.
        let resting = st.as_ref().is_some_and(|s| s.idle_polls >= 100);
        // C25: parada com a tela apagada, 200 ms (o chip guarda os pacotes que chegarem; nada espera resposta rápida). Com a
        // tela acesa e parada, 40 ms em vez de 20: um pedido novo espera no máximo isso, metade de um quadro de piscar
        // C26: no sono profundo (o rádio Wi-Fi já está desligado pela interface), 1 s
        let rest_ms = sys::pace(40, 200, 1000);
        let ms = if jobs.busy() { if quiet { 1 } else { 0 } } else if resting { rest_ms } else if st.as_ref().is_some_and(|s| matches!(s.nic, Net::Wifi(_))) { 2 } else { 5 };
        flush_volta();
        // C27: dorme na própria ida: um pedido (uma página, o Wi-Fi) acorda o serviço na hora; antes, parado, esperava
        // até 40 ms (1 s no sono profundo) para ser visto
        if ms == 0 { sys::sleep_ms(0); }
        else if fer_rt::rodovia::esperar_ms(&mut buf, ms) >= 0 { inbox().push_front(buf); }
    }
}

/// Estado e mensagens pendentes do Wi-Fi para a GUI.
fn wifi_flush(ctl: &mut wifi::Ctl, st: &Option<Stack>, gui: Option<u32>) {
    let (d, ip) = match st { Some(Stack { nic: Net::Wifi(d), ip, .. }) => (Some(&**d), ip.map(|c| c.address().octets())), _ => (None, None) };
    ctl.push_state(d, ip, false);
    let Some(g) = gui else { ctl.out.clear(); return };
    // C27: pela volta da interface; recusado, guardado para as próximas voltas (antes: até 20 tentativas paradas)
    while let Some((k, p)) = ctl.out.pop_front() { send_volta(g, k, &p); }
}

/// Um comando da GUI para o Wi-Fi.
fn wifi_cmd(ctl: &mut wifi::Ctl, st: &mut Option<Stack>, p: &[u8], from: u32) {
    use netcore::proto::wifi as pw;
    let Some((op, data)) = pw::parse_cmd(p) else { return };
    let wifi_on = matches!(st, Some(Stack { nic: Net::Wifi(_), .. }));
    if ctl.chip.is_none() && op != pw::OP_STATUS { ctl.say("Este aparelho não tem o Wi-Fi Qualcomm QCA6174"); }
    match op {
        pw::OP_STATUS => {
            let has_results = match st { Some(Stack { nic: Net::Wifi(d), .. }) => !d.results().is_empty(), _ => false };
            wifi_flush(ctl, st, Some(from));
            ctl.last_state.clear();
            if has_results { if let Some(Stack { nic: Net::Wifi(d), .. }) = st { ctl.push_results(d); } }
        }
        pw::OP_ENABLE if ctl.chip.is_some() && !wifi_on => {
            if st.is_some() { ctl.say("Já há uma placa de rede com fio em uso; o Wi-Fi fica desligado"); return; }
            ctl.out.push_back((pw::K_WIFI_STATE, pw::State { state: pw::S_STARTING, ..Default::default() }.encode()));
            ctl.say("Ligando o Wi-Fi: carregando o firmware (alguns segundos)…");
            wifi_flush(ctl, st, Some(from));
            let chip = ctl.chip.as_mut().unwrap();
            match chip.start() {
                Ok(mut d) => {
                    ctl.failed = false;
                    let _ = d.scan();
                    println!("[net] wi-fi pronto, mac {:02x?}", d.mac);
                    *st = Some(Stack::new(Net::Wifi(d)));
                    ctl.say("Wi-Fi ligado; procurando redes…");
                }
                Err(e) => { ctl.failed = true; ctl.say(&alloc::format!("Falha ao ligar o Wi-Fi: {}", e)); }
            }
        }
        pw::OP_DISABLE => {
            if let Some(Stack { nic: Net::Wifi(d), .. }) = st.as_mut() {
                if let Some(c) = ctl.chip.as_ref() { c.stop(d); }
                *st = None;
                ctl.forget();
                ctl.connected_ssid.clear();
                ctl.say("Wi-Fi desligado");
            }
        }
        pw::OP_SCAN => if let Some(Stack { nic: Net::Wifi(d), .. }) = st.as_mut() {
            if let Err(e) = d.scan() { ctl.say(&e); }
        } else if ctl.chip.is_some() { ctl.say("Ligue o Wi-Fi primeiro"); },
        pw::OP_SSID => ctl.ssid_pending = data.to_vec(),
        pw::OP_PASS => if let Some(Stack { nic: Net::Wifi(d), .. }) = st.as_mut() {
            let ssid = core::mem::take(&mut ctl.ssid_pending);
            ctl.remember(&ssid, data);
            match d.connect(&ssid, data) {
                Ok(()) => ctl.say(&alloc::format!("Conectando a {}…", String::from_utf8_lossy(&ssid))),
                Err(e) => ctl.say(&e),
            }
        },
        pw::OP_DISCONNECT => if let Some(Stack { nic: Net::Wifi(d), .. }) = st.as_mut() { ctl.forget(); d.disconnect(); },
        _ => {}
    }
}
