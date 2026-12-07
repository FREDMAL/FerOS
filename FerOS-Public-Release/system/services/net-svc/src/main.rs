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
use netcore::{build_request_ex, is_redirect, parse_head, resolve, FetchSpec, Url, MAX_BODY, MAX_HTML, MAX_FETCH_BODY, MAX_IMG_BODY, MAX_REDIRECTS, MAX_SCRIPT_BODY};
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
}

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
        Stack { nic, iface, sockets, dhcp, dns, ip: None, next_port: 49152, tls_cfg: None, dns_cache: Vec::new(), closing: Vec::new() }
    }

    /// Uma rodada: move quadros, avanca timers e aplica eventos do DHCP.
    fn pump(&mut self) {
        if let Net::Wifi(d) = &mut self.nic { d.poll(); }
        let t = now();
        self.iface.poll(t, &mut self.nic, &mut self.sockets);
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
enum Adv { Pending, Done(Outcome), Redirect(String, u16) }

/// Destino do corpo da resposta.
struct BodyOut { fd: u64, path: String, name: String, status: u16, total: usize, raw: usize, cap: usize, want: Option<usize>, truncated: bool, slim: Option<netcore::slim::Slim>, slim_out: Vec<u8>, keep_on_error: bool }

struct Job {
    id: u32, from: u32, mode: u8,
    spec: FetchSpec, body: Vec<u8>,
    url: Url, hop: u8, phase: Phase,
    query: Option<dns::QueryHandle>, sock: Option<SocketHandle>, tls: Option<tls::Tls>,
    t_phase: u64, last: u64, sent: usize, req: Vec<u8>, head: Vec<u8>, out: Option<BodyOut>,
}

fn fail(error: i16, status: u16) -> Outcome { Outcome { status, error, size: 0, name: String::new() } }

impl Job {
    fn new(req: Request, from: u32) -> Result<Job, Outcome> {
        let (spec, body) = if req.mode == MODE_FETCH {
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
        } else { (FetchSpec { method: String::from("GET"), content_type: String::new(), url: req.url.clone() }, Vec::new()) };
        let url = Url::parse(&spec.url).map_err(|e| fail(e.code(), 0))?;
        let t = sys::time_ms();
        Ok(Job { id: req.id, from, mode: req.mode, spec, body, url, hop: 0, phase: Phase::Resolve, query: None, sock: None, tls: None, t_phase: t, last: t, sent: 0, req: Vec::new(), head: Vec::new(), out: None })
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

    /// Avança o que der sem esperar.
    fn step(&mut self, st: &mut Stack, tmp: &mut [u8]) -> Result<Adv, i16> {
        loop {
            let now = sys::time_ms();
            match self.phase {
                Phase::Resolve => {
                    if st.ip.is_none() { return Err(E_NO_LINK); }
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
                    self.req = build_request_ex(&self.url, &self.spec.method, &self.spec.content_type, &self.body);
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
                        Rd::Eof => if parse_head(&self.head).is_none() { return Err(E_PROTOCOL); },
                        Rd::Pending => { if now - self.last > IDLE_MS { return Err(E_TIMEOUT); } }
                    }
                    let head = match parse_head(&self.head) {
                        Some(Ok(hd)) => hd,
                        Some(Err(())) => return Err(E_PROTOCOL),
                        None => { if self.head.len() > 64 * 1024 { return Err(E_PROTOCOL); } return Ok(Adv::Pending); }
                    };
                    let leftover = self.head.split_off(head.len);
                    if is_redirect(head.status) { if let Some(l) = head.location.clone() { return Ok(Adv::Redirect(l, head.status)); } }
                    // destino do corpo: download explícito, ou página cujo conteúdo não é texto (zip, imagem, pdf...)
                    let is_text = head.content_type.is_empty() || head.content_type.starts_with("text/");
                    let ok = (200..300).contains(&head.status);
                    let wants_file = self.mode == MODE_DOWNLOAD || (self.mode == MODE_PAGE && ok && !is_text);
                    if wants_file && !ok { return Ok(Adv::Done(Outcome { status: head.status, error: 0, size: 0, name: String::new() })); }
                    mkdir_p();
                    let (path, name) = if wants_file {
                        let n = netcore::download_name(&self.url, head.disposition_name.as_deref(), &head.content_type);
                        let p = unique_download(&n);
                        let shown = String::from(&p["/downloads/".len()..]);
                        (p, shown)
                    } else if self.mode == MODE_FETCH {
                        (cache_path(self.id), String::from(&head.content_type[..head.content_type.len().min(48)]))
                    } else { (cache_path(self.id), String::new()) };
                    let fd = sys::open(&path, fer_rt::abi::O_WRITE | fer_rt::abi::O_CREATE | fer_rt::abi::O_TRUNC);
                    if fd < 0 { println!("[net] open {} falhou: {}", path, fd); return Err(E_FS); }
                    // Página HTML: passa pelo enxugador (tira svg/comentários; mantém o JavaScript clássico com teto)
                    let slim = (self.mode == MODE_PAGE && !wants_file && head.content_type.contains("html")).then(netcore::slim::Slim::new);
                    let cap = match self.mode { MODE_IMAGE => MAX_IMG_BODY, MODE_SCRIPT => MAX_SCRIPT_BODY, MODE_FETCH => MAX_FETCH_BODY, MODE_PAGE if !wants_file => MAX_HTML, _ => MAX_BODY };
                    self.out = Some(BodyOut { fd: fd as u64, path, name, status: head.status, total: 0, raw: 0, cap, want: head.content_length.map(|n| n as usize), truncated: false, slim, slim_out: Vec::new(), keep_on_error: false });
                    self.go(Phase::Body);
                    if !leftover.is_empty() { self.write(&leftover, false)?; }
                    continue;
                }
                Phase::Body => {
                    let mut got = 0;
                    loop {
                        let o = self.out.as_ref().ok_or(E_FS)?;
                        if o.truncated || o.want.is_some_and(|w| o.raw >= w) { return self.finish(); }
                        if got >= SLICE { return Ok(Adv::Pending); }
                        match self.read(st, tmp)? {
                            Rd::Data(n) => {
                                self.last = now;
                                got += n;
                                let o = self.out.as_ref().ok_or(E_FS)?;
                                let fim = o.want.is_some_and(|w| o.raw + n >= w);
                                self.write(&tmp[..n], fim)?;
                            }
                            Rd::Eof => return self.finish(),
                            Rd::Pending => { if now - self.last > IDLE_MS { return Err(E_TIMEOUT); } return Ok(Adv::Pending); }
                        }
                    }
                }
            }
        }
    }

    /// Grava um pedaço do corpo (pelo enxugador, se for página), respeitando o teto do modo.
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
            if w == -27 || w == -28 { o.truncated = true; return Ok(()); } // EFBIG/ENOSPC: salva o que coube
            if w != data.len() as i64 { return Err(E_FS); }
        }
        o.total += data.len();
        Ok(())
    }

    fn finish(&mut self) -> Result<Adv, i16> {
        self.write(&[], true)?; // resto pendente do enxugador
        let o = self.out.take().ok_or(E_FS)?;
        sys::close(o.fd);
        if o.raw != o.total { println!("[net] #{}: {} KiB recebidos, {} KiB gravados (enxugado)", self.id, o.raw / 1024, o.total / 1024); }
        Ok(Adv::Done(Outcome { status: o.status, error: if o.truncated { E_TRUNCATED } else { 0 }, size: o.total as u32, name: o.name }))
    }
}

/// Pedidos em andamento e na fila (até `MAX_PARALLEL` ao mesmo tempo).
struct Jobs { run: Vec<Job>, queue: Vec<(Request, u32)>, tmp: Vec<u8> }
impl Jobs {
    fn new() -> Jobs { Jobs { run: Vec::new(), queue: Vec::new(), tmp: vec![0u8; 16 * 1024] } }
    fn busy(&self) -> bool { !self.run.is_empty() || !self.queue.is_empty() }
    /// Começa o que couber da fila e avança todos.
    fn tick(&mut self, st: &mut Option<Stack>) {
        while self.run.len() < MAX_PARALLEL && !self.queue.is_empty() {
            let (req, from) = self.queue.remove(0);
            println!("[net] #{} {} (modo {})", req.id, if req.mode == MODE_FETCH { req.url.replace('\x1f', " ") } else { req.url.clone() }, req.mode);
            if st.is_none() { reply(from, req.id, fail(E_NO_NIC, 0)); continue; }
            let id = req.id;
            match Job::new(req, from) { Ok(j) => self.run.push(j), Err(o) => reply(from, id, o) }
        }
        let Some(s) = st.as_mut() else { return };
        let mut i = 0;
        while i < self.run.len() {
            let r = self.run[i].step(s, &mut self.tmp);
            let end = match r {
                Ok(Adv::Pending) => None,
                Ok(Adv::Redirect(loc, status)) => match self.run[i].redirect(s, &loc, status) { Ok(()) => None, Err(e) => Some(fail(e, 0)) },
                Ok(Adv::Done(o)) => Some(o),
                Err(e) => Some(fail(e, 0)),
            };
            match end {
                None => i += 1,
                Some(o) => {
                    let mut j = self.run.remove(i);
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
    let _ = sys::send(to, K_DONE, &encode_done(&d));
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
                K_HELLO => { let _ = sys::send(from, K_STATE, &state_msg(&st)); }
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
        sys::sleep_ms(if jobs.busy() { 0 } else if st.as_ref().is_some_and(|s| matches!(s.nic, Net::Wifi(_))) { 2 } else { 5 });
    }
}

/// Estado e mensagens pendentes do Wi-Fi para a GUI.
fn wifi_flush(ctl: &mut wifi::Ctl, st: &Option<Stack>, gui: Option<u32>) {
    let (d, ip) = match st { Some(Stack { nic: Net::Wifi(d), ip, .. }) => (Some(&**d), ip.map(|c| c.address().octets())), _ => (None, None) };
    ctl.push_state(d, ip, false);
    let Some(g) = gui else { ctl.out.clear(); return };
    while let Some((k, p)) = ctl.out.pop_front() {
        let mut tries = 0;
        while sys::send(g, k, &p) < 0 && tries < 20 { tries += 1; sys::sleep_ms(1); }
    }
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
