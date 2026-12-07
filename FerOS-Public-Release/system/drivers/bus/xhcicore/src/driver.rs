//! Controlador xHCI: inicializacao, comandos, eventos, portas, enderecamento, descritores e hubs.
//! Sincrono: cada comando/transferencia espera o evento (com limite de tempo) dentro da chamada; `poll` e chamado pelo laco da GUI.
use crate::hw::*;
use crate::ring::*;
use alloc::{format, string::String, vec, vec::Vec};

pub const PAGE: usize = 4096;
/// Slots que o driver usa (o resto do controlador fica sem uso): raiz + hubs + pendrives cabem.
pub const MAX_SLOTS: usize = 8;
const CMD_CAP: usize = 64;
const EV_CAP: usize = 128;
const XFER_CAP: usize = 256;
pub const BULK_BUF: usize = 64 * 1024;
/// O Intel Sunrise Point-LP do Surface Go pede 34 paginas (visto no aparelho); a regiao de DMA (256 paginas) comporta ate ~120.
const MAX_SCRATCH_PAGES: usize = 120;

// Registradores operacionais.
const USBCMD: usize = 0x00;
const USBSTS: usize = 0x04;
const PAGESIZE: usize = 0x08;
const CRCR: usize = 0x18;
const DCBAAP: usize = 0x30;
const CONFIG: usize = 0x38;
const PORT_BASE: usize = 0x400;

// PORTSC
const PS_CCS: u32 = 1;
const PS_PED: u32 = 1 << 1;
const PS_PR: u32 = 1 << 4;
const PS_PP: u32 = 1 << 9;
const PS_CHG: u32 = 0x00FE_0000; // CSC, PEC, WRC, OCC, PRC, PLC, CEC (RW1C)
const PS_PRC: u32 = 1 << 21;
/// Bits que uma escrita no PORTSC deve preservar (PP, PIC, WCE/WDE/WOE); os RW1C e o PLS ficam em zero.
const PS_KEEP: u32 = PS_PP | 3 << 14 | 7 << 25;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Timeout(&'static str),
    Cmd(&'static str, u8),
    Xfer(u8),
    Stall,
    Gone,
    NoMem,
    Bad(String),
}
impl Error {
    pub fn text(&self) -> String {
        match self {
            Error::Timeout(w) => format!("tempo esgotado ({})", w),
            Error::Cmd(w, c) => format!("comando {} falhou (codigo {})", w, c),
            Error::Xfer(c) => format!("transferencia falhou (codigo {})", c),
            Error::Stall => "endpoint travado (STALL)".into(),
            Error::Gone => "dispositivo removido".into(),
            Error::NoMem => "sem memoria de DMA".into(),
            Error::Bad(s) => s.clone(),
        }
    }
}
pub type Res<T> = Result<T, Error>;

#[derive(Clone, Debug)]
pub struct Ep { pub addr: u8, pub attrs: u8, pub mps: u16, pub interval: u8, pub burst: u8 }
#[derive(Clone, Debug)]
pub struct Iface { pub num: u8, pub class: u8, pub sub: u8, pub proto: u8, pub eps: Vec<Ep> }

#[derive(Clone, Copy, Debug)]
struct EpCfg { etype: u8, mps: u16, burst: u8, interval: u8, avg: u16 }
struct EpState { cfg: EpCfg, ring: Ring }

/// Onde o armazenamento em massa de um dispositivo fala (DCI = indice de contexto do endpoint).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Storage { pub iface: u8, pub in_dci: u8, pub out_dci: u8, pub in_addr: u8, pub out_addr: u8 }

pub struct Dev {
    pub slot: u8,
    pub speed: u8,
    pub route: u32,
    pub root_port: u8,
    /// (slot do hub pai, porta no hub pai)
    pub parent: Option<(u8, u8)>,
    /// Hub HS que traduz (slot, porta) para dispositivos LS/FS.
    tt: Option<(u8, u8)>,
    pub depth: u8,
    pub vid: u16,
    pub pid: u16,
    pub class: u8,
    pub sub: u8,
    pub proto: u8,
    pub ifaces: Vec<Iface>,
    pub is_hub: bool,
    pub hub_ports: u8,
    ttt: u8,
    pub storage: Option<Storage>,
    out_ctx: usize,
    eps: Vec<Option<EpState>>,
    /// Portas do hub: slot do filho (0 = vazia) e se a ultima tentativa falhou.
    pub children: Vec<u8>,
    failed: Vec<bool>,
}

impl Dev {
    pub fn speed_name(&self) -> &'static str { match self.speed { 1 => "full", 2 => "low", 3 => "high", 4 => "super", 5 => "super+", _ => "?" } }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsbEvent {
    Added(u8),
    Removed(u8),
    /// Dispositivo de armazenamento em massa pronto para o driver SCSI.
    Storage(u8),
}

pub struct Xhci {
    pub log: Vec<String>,
    pub version: u16,
    base: u64,
    op: usize,
    rt: usize,
    db: usize,
    pub max_ports: usize,
    pub max_slots: usize,
    csz: usize,
    pages: Vec<bool>,
    cmd: Ring,
    ev_off: usize,
    ev_deq: usize,
    ev_cycle: bool,
    ctl_buf: usize,
    bulk_buf: usize,
    in_ctx: usize,
    /// Porta raiz -> slot do dispositivo (0 = nenhum).
    root_dev: Vec<u8>,
    root_failed: Vec<bool>,
    /// Tentativas ja feitas e quando tentar de novo (ms) por porta raiz; e o mesmo por porta de hub: (hub, porta, tentativas, quando).
    root_retry: Vec<(u8, u64)>,
    child_retry: Vec<(u8, u8, u8, u64)>,
    /// Backoff por porta de hub cujo GET_STATUS falhou: (hub, porta, tentar novamente em ms).
    hub_status_retry: Vec<(u8, u8, u64)>,
    /// Portas raiz que sao USB 3 (pelo "Supported Protocol" do xHC).
    usb3_ports: Vec<bool>,
    pub devs: Vec<Dev>,
    cmd_done: Option<(u64, u8, u8)>,
    xfers: Vec<(u8, u8, u64, u8, u32)>,
    pub evq: Vec<UsbEvent>,
    last_hub_poll: u64,
    pub fatal: Option<String>,
}

fn dev_idx(devs: &[Dev], slot: u8) -> Option<usize> { devs.iter().position(|d| d.slot == slot) }

impl Xhci {
    fn note(&mut self, s: String) { if self.log.len() < 400 { self.log.push(s); } }

    fn alloc_page(&mut self, h: &mut dyn Hw) -> Res<usize> {
        let i = self.pages.iter().position(|u| !*u).ok_or(Error::NoMem)?;
        self.pages[i] = true;
        dma_zero(h, i * PAGE, PAGE);
        Ok(i * PAGE)
    }
    fn free_page(&mut self, off: usize) { if let Some(u) = self.pages.get_mut(off / PAGE) { *u = false; } }
    fn phys(&self, off: usize) -> u64 { self.base + off as u64 }

    // ───────────────────────── inicializacao ─────────────────────────
    pub fn init(h: &mut dyn Hw) -> Res<Xhci> {
        let mut log = Vec::new();
        let cap0 = rd32(h, 0);
        if cap0 == 0xFFFF_FFFF || cap0 == 0 { return Err(Error::Bad("BAR0 do xHC le 0xFFFFFFFF (dispositivo dormindo ou BAR errada)".into())); }
        let caplen = (cap0 & 0xFF) as usize;
        let version = (cap0 >> 16) as u16;
        let hcs1 = rd32(h, 0x04);
        let hcs2 = rd32(h, 0x08);
        let hcc1 = rd32(h, 0x10);
        let dboff = (rd32(h, 0x14) & !3) as usize;
        let rtsoff = (rd32(h, 0x18) & !0x1F) as usize;
        let (max_slots, max_ports) = ((hcs1 & 0xFF) as usize, (hcs1 >> 24) as usize);
        let csz = if hcc1 & 4 != 0 { 64 } else { 32 };
        let scratch = ((hcs2 >> 27 & 0x1F) | (hcs2 >> 21 & 0x1F) << 5) as usize;
        log.push(format!("xHCI versao {:x}.{:02x}; {} portas, {} slots; contexto de {} bytes; AC64={}; {} paginas de scratchpad; caplen {} dboff {:#x} rtsoff {:#x}",
            version >> 8, version & 0xFF, max_ports, max_slots, csz, hcc1 & 1, scratch, caplen, dboff, rtsoff));
        if max_ports == 0 || max_ports > 64 || max_slots == 0 { return Err(Error::Bad(format!("parametros do xHC absurdos (portas {}, slots {})", max_ports, max_slots))); }
        if scratch > MAX_SCRATCH_PAGES { return Err(Error::Bad(format!("o xHC pede {} paginas de scratchpad (maximo {})", scratch, MAX_SCRATCH_PAGES))); }
        if h.dma_phys() & 0xFFF != 0 { return Err(Error::Bad("regiao de DMA nao alinhada em 4 KiB".into())); }
        if hcc1 & 1 == 0 && h.dma_phys() + h.dma_len() as u64 > 1 << 32 { return Err(Error::Bad("xHC so enderessa 32 bits e a regiao de DMA esta acima de 4 GiB".into())); }
        let op = caplen;
        let npages = h.dma_len() / PAGE;
        let mut pages = vec![false; npages];

        // posse do controlador (BIOS handoff) e portas USB 3 (Supported Protocol)
        let mut usb3 = vec![false; max_ports];
        let mut xecp = (hcc1 >> 16) as usize * 4;
        let mut guard = 0;
        while xecp != 0 && guard < 32 {
            guard += 1;
            let c = rd32(h, xecp);
            match c & 0xFF {
                1 => {
                    if c & (1 << 16) != 0 {
                        log.push("BIOS e dono do controlador: pedindo a posse".into());
                        h.wr(xecp + 3, 1, 1);
                        let t0 = h.now_ms();
                        while rd32(h, xecp) & (1 << 16) != 0 && h.now_ms() - t0 < 1000 { h.sleep_ms(5); }
                        if rd32(h, xecp) & (1 << 16) != 0 { log.push("a BIOS nao soltou o controlador em 1 s; seguindo mesmo assim".into()); }
                    }
                    let ctl = rd32(h, xecp + 4);
                    wr32(h, xecp + 4, (ctl & !((3 << 1) | (0xFF << 5) | (7 << 17))) | (7 << 29)); // sem SMI
                }
                2 => {
                    let major = (c >> 24) as u8;
                    let d2 = rd32(h, xecp + 8);
                    let (first, count) = ((d2 & 0xFF) as usize, (d2 >> 8 & 0xFF) as usize);
                    for p in first..first + count { if p >= 1 && p <= max_ports { usb3[p - 1] = major == 3; } }
                    log.push(format!("protocolo USB {}.x nas portas {}..{}", major, first, first + count.max(1) - 1));
                }
                _ => {}
            }
            let next = (c >> 8 & 0xFF) as usize * 4;
            if next == 0 { break; }
            xecp += next;
        }

        // parar e resetar
        if rd32(h, op + USBSTS) & 1 == 0 {
            let c = rd32(h, op + USBCMD);
            wr32(h, op + USBCMD, c & !1);
            let t0 = h.now_ms();
            while rd32(h, op + USBSTS) & 1 == 0 && h.now_ms() - t0 < 200 { h.sleep_ms(1); }
            if rd32(h, op + USBSTS) & 1 == 0 { return Err(Error::Timeout("parar o controlador")); }
        }
        wr32(h, op + USBCMD, 1 << 1);
        let t0 = h.now_ms();
        while (rd32(h, op + USBCMD) & 2 != 0 || rd32(h, op + USBSTS) & (1 << 11) != 0) && h.now_ms() - t0 < 1000 { h.sleep_ms(2); }
        if rd32(h, op + USBCMD) & 2 != 0 || rd32(h, op + USBSTS) & (1 << 11) != 0 { return Err(Error::Timeout("reset do controlador")); }
        if rd32(h, op + PAGESIZE) & 1 == 0 { return Err(Error::Bad("o xHC nao aceita paginas de 4 KiB".into())); }

        let slots_en = max_slots.min(MAX_SLOTS);
        wr32(h, op + CONFIG, slots_en as u32);

        // memoria: pagina 0 = DCBAA (2 KiB) + anel de comandos (1 KiB); pagina 1 = ERST + anel de eventos
        pages[0] = true; pages[1] = true;
        dma_zero(h, 0, 2 * PAGE);
        let dcbaa = 0usize;
        let cmd_off = 2048usize;
        let erst = PAGE;
        let ev_off = PAGE + 1024;
        // buffer bulk alinhado em 64 KiB FISICOS (um TRB nao pode cruzar essa fronteira)
        let base = h.dma_phys();
        let bulk_pg = (2..npages).find(|&i| (base + (i * PAGE) as u64) % BULK_BUF as u64 == 0 && i + BULK_BUF / PAGE <= npages)
            .ok_or_else(|| Error::Bad("regiao de DMA pequena demais para o buffer de 64 KiB alinhado".into()))?;
        for p in 0..BULK_BUF / PAGE { pages[bulk_pg + p] = true; }
        let mut x = Xhci {
            log, version, base, op, rt: rtsoff, db: dboff, max_ports, max_slots: slots_en, csz, pages,
            cmd: Ring { off: cmd_off, cap: CMD_CAP, enq: 0, cycle: true }, ev_off, ev_deq: 0, ev_cycle: true,
            ctl_buf: 0, bulk_buf: bulk_pg * PAGE, in_ctx: 0, root_dev: vec![0; max_ports], root_failed: vec![false; max_ports], root_retry: vec![(0, 0); max_ports], child_retry: Vec::new(), hub_status_retry: Vec::new(),
            usb3_ports: usb3, devs: Vec::new(), cmd_done: None, xfers: Vec::new(), evq: Vec::new(), last_hub_poll: 0, fatal: None,
        };
        x.cmd = Ring::new(h, cmd_off, CMD_CAP);
        x.ctl_buf = x.alloc_page(h)?;
        x.in_ctx = x.alloc_page(h)?;
        // scratchpad
        if scratch > 0 {
            let arr = x.alloc_page(h)?;
            for i in 0..scratch {
                let pg = x.alloc_page(h)?;
                dma_set_u64(h, arr + i * 8, x.phys(pg));
            }
            dma_set_u64(h, dcbaa, x.phys(arr));
        }
        wr64(h, op + DCBAAP, x.phys(dcbaa));
        wr64(h, op + CRCR, x.cmd.phys(x.base) | 1);
        // anel de eventos: 1 segmento
        dma_zero(h, ev_off, EV_CAP * TRB_SIZE);
        dma_set_u64(h, erst, x.phys(ev_off));
        dma_set_u32(h, erst + 8, EV_CAP as u32);
        let ir = rtsoff + 0x20;
        wr32(h, ir + 8, 1);
        wr64(h, ir + 0x18, x.phys(ev_off));
        wr64(h, ir + 0x10, x.phys(erst));
        wr32(h, ir, 0); // sem interrupcoes: o driver consulta o anel
        wr32(h, op + USBCMD, 1); // RS
        let t0 = h.now_ms();
        while rd32(h, op + USBSTS) & 1 != 0 && h.now_ms() - t0 < 200 { h.sleep_ms(1); }
        if rd32(h, op + USBSTS) & 1 != 0 { return Err(Error::Timeout("iniciar o controlador")); }
        x.note("controlador rodando".into());
        x.command(h, 0, 0, C_NOOP << 10, "NoOp")?;
        x.note("comando NoOp respondeu: anel de comandos e de eventos funcionam".into());
        for p in 0..max_ports {
            let ps = rd32(h, op + PORT_BASE + p * 0x10);
            if ps & PS_PP == 0 { wr32(h, op + PORT_BASE + p * 0x10, (ps & PS_KEEP) | PS_PP); }
        }
        h.sleep_ms(100);
        Ok(x)
    }

    // ───────────────────────── eventos e comandos ─────────────────────────
    fn ring_db(&mut self, h: &mut dyn Hw, slot: u8, target: u8) {
        dma_wmb();
        wr32(h, self.db + slot as usize * 4, target as u32);
    }

    /// Consome os eventos prontos do anel. Devolve quantos.
    fn drain(&mut self, h: &mut dyn Hw) -> usize {
        let mut n = 0;
        loop {
            let at = self.ev_off + self.ev_deq * TRB_SIZE;
            let t = read_trb(h, at);
            if t.cycle() != self.ev_cycle { break; }
            n += 1;
            self.ev_deq += 1;
            if self.ev_deq == EV_CAP { self.ev_deq = 0; self.ev_cycle = !self.ev_cycle; }
            match t.kind() {
                E_COMMAND => self.cmd_done = Some((t.param, t.code(), t.slot())),
                E_TRANSFER => {
                    if self.xfers.len() >= 16 { self.xfers.remove(0); }
                    self.xfers.push((t.slot(), (t.control >> 16 & 0x1F) as u8, t.param, t.code(), t.status & 0xFF_FFFF));
                }
                _ => {} // eventos de porta: as portas sao varridas em `poll`
            }
        }
        if n > 0 {
            let deq = self.phys(self.ev_off + self.ev_deq * TRB_SIZE);
            wr64(h, self.rt + 0x20 + 0x18, deq | 8); // EHB
        }
        n
    }

    fn command(&mut self, h: &mut dyn Hw, param: u64, status: u32, control: u32, what: &'static str) -> Res<(u8, u8)> {
        if let Some(reason) = self.fatal.as_ref() {
            return Err(Error::Bad(format!("controlador xHCI em estado fatal: {}", reason)));
        }
        self.cmd_done = None;
        let at = self.cmd.push(h, param, status, control);
        self.ring_db(h, 0, 0);
        let t0 = h.now_ms();
        loop {
            self.drain(h);
            if let Some((ptr, code, slot)) = self.cmd_done {
                if ptr == at {
                    self.cmd_done = None;
                    return if code == CC_SUCCESS { Ok((slot, code)) } else { Err(Error::Cmd(what, code)) };
                }
                self.cmd_done = None;
            }
            if h.now_ms().saturating_sub(t0) > 1500 {
                self.abort_command_ring(h)?;
                return Err(Error::Timeout(what));
            }
            h.sleep_ms(0);
        }
    }

    /// Um comando que nao completa trava o anel de comandos: aborta (CRCR.CA), espera parar e reaponta o anel no proximo TRB livre.
    fn abort_command_ring(&mut self, h: &mut dyn Hw) -> Res<()> {
        let op = self.op;
        // O CRCR e um registrador de 64 bits. Alguns xHCs exigem que o aborto
        // seja escrito junto com um dequeue pointer valido; escrever apenas CA
        // em 32 bits pode deixar um ponteiro alto/baixo incoerente.
        let deq = self.cmd.enq_phys(h) & !0xF;
        let abort = deq | (self.cmd.cycle as u64) | (1 << 2);
        wr64(h, op + CRCR, abort);
        let t0 = h.now_ms();
        while rd32(h, op + CRCR) & (1 << 3) != 0 && h.now_ms().saturating_sub(t0) < 5000 {
            self.drain(h);
            h.sleep_ms(1);
        }
        self.drain(h);
        self.cmd_done = None;
        if rd32(h, op + CRCR) & (1 << 3) != 0 {
            let msg = String::from("Command Ring Abort nao parou o controlador em 5 s");
            self.fatal = Some(msg.clone());
            self.note(format!("FATAL: {}", msg));
            return Err(Error::Bad(msg));
        }
        // Reinicia no proximo TRB livre somente depois de CRR=0.
        wr64(h, op + CRCR, deq | (self.cmd.cycle as u64));
        self.note("Command Ring Abort confirmado; CRCR reapontado em TRB valido".into());
        Ok(())
    }

    fn wait_xfer(&mut self, h: &mut dyn Hw, slot: u8, dci: u8, td_ptrs: &[u64], timeout: u64) -> Res<(u8, u32)> {
        let t0 = h.now_ms();
        loop {
            self.drain(h);
            // um erro em qualquer TRB da TD (ex.: STALL na fase de dados) vem com o ponteiro daquele TRB, nao do ultimo
            if let Some(i) = self.xfers.iter().position(|e| e.0 == slot && e.1 == dci && td_ptrs.iter().any(|ptr| *ptr == e.2)) {
                let e = self.xfers.remove(i);
                return Ok((e.3, e.4));
            }
            if h.now_ms() - t0 > timeout {
                // o pedido que nao respondeu continuaria na fila do endpoint e travaria tudo que vem depois: descarta
                let _ = self.recover_endpoint(h, slot, dci);
                return Err(Error::Timeout("transferencia"));
            }
            if dev_idx(&self.devs, slot).is_none() { return Err(Error::Gone); }
            h.sleep_ms(0);
        }
    }

    // ───────────────────────── contextos ─────────────────────────
    fn max_dci(d: &Dev) -> u32 { d.eps.iter().enumerate().filter(|(_, e)| e.is_some()).map(|(i, _)| i as u32).max().unwrap_or(1).max(1) }

    fn build_input(&mut self, h: &mut dyn Hw, di: usize, add: u32) {
        let csz = self.csz;
        let base = self.in_ctx;
        dma_zero(h, base, PAGE);
        dma_set_u32(h, base + 4, add);
        let d = &self.devs[di];
        if add & 1 != 0 {
            let s = base + csz;
            let hub = d.is_hub as u32;
            dma_set_u32(h, s, d.route | (d.speed as u32) << 20 | hub << 26 | Self::max_dci(d) << 27);
            dma_set_u32(h, s + 4, (d.hub_ports as u32) << 24 | (d.root_port as u32) << 16);
            let (tth, ttp) = d.tt.unwrap_or((0, 0));
            dma_set_u32(h, s + 8, tth as u32 | (ttp as u32) << 8 | (d.ttt as u32) << 16);
        }
        let phys0 = h.dma_phys();
        for dci in 1..32usize {
            if add & (1 << dci) == 0 { continue; }
            let Some(e) = &d.eps[dci] else { continue };
            let o = base + csz * (dci + 1);
            let c = e.cfg;
            dma_set_u32(h, o, (c.interval as u32) << 16);
            dma_set_u32(h, o + 4, 3 << 1 | (c.etype as u32) << 3 | (c.burst as u32) << 8 | (c.mps as u32) << 16);
            let deq = phys0 + (e.ring.off + e.ring.enq * TRB_SIZE) as u64 | e.ring.cycle as u64;
            dma_set_u64(h, o + 8, deq);
            dma_set_u32(h, o + 16, c.avg as u32 | (c.avg as u32) << 16);
        }
    }

    fn new_ring(&mut self, h: &mut dyn Hw) -> Res<Ring> { let p = self.alloc_page(h)?; Ok(Ring::new(h, p, XFER_CAP)) }

    // ───────────────────────── transferencias ─────────────────────────
    fn submit(&mut self, h: &mut dyn Hw, slot: u8, dci: u8, trbs: &[(u64, u32, u32)]) -> Res<Vec<u64>> {
        let di = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
        let ring = &mut self.devs[di].eps[dci as usize].as_mut().ok_or(Error::Bad(format!("endpoint {} nao configurado", dci)))?.ring;
        let mut submitted = Vec::with_capacity(trbs.len());
        for &(p, s, c) in trbs { submitted.push(ring.push(h, p, s, c)); }
        core::sync::atomic::fence(core::sync::atomic::Ordering::Release);
        self.ring_db(h, slot, dci);
        Ok(submitted)
    }

    /// Transferencia de controle no endpoint 0. `data_out` = dados da fase OUT; `len` = tamanho da fase IN (ou do OUT).
    pub fn control(&mut self, h: &mut dyn Hw, slot: u8, rtype: u8, req: u8, value: u16, index: u16, len: u16, data_out: Option<&[u8]>) -> Res<Vec<u8>> {
        let dir_in = rtype & 0x80 != 0;
        let mut setup = [0u8; 8];
        setup[0] = rtype; setup[1] = req;
        setup[2..4].copy_from_slice(&value.to_le_bytes());
        setup[4..6].copy_from_slice(&index.to_le_bytes());
        setup[6..8].copy_from_slice(&len.to_le_bytes());
        let cb = self.ctl_buf;
        if let Some(d) = data_out { h.dma_write(cb, d); }
        // Resposta curta (dispositivo devolve menos que `len`): o resto do buffer vinha com bytes da transferencia
        // ANTERIOR (de outro dispositivo) e era interpretado como descritor deste. Zerado, `parse_config` para no fim real.
        if dir_in && len > 0 { dma_zero(h, cb, len as usize); }
        let trt = if len == 0 { 0 } else if dir_in { 3 } else { 2 };
        let mut trbs = vec![(u64::from_le_bytes(setup), 8u32, T_SETUP << 10 | 1 << 6 | trt << 16)];
        if len > 0 { trbs.push((self.phys(cb), len as u32, T_DATA << 10 | (dir_in as u32) << 16)); }
        trbs.push((0, 0, T_STATUS << 10 | 1 << 5 | ((len == 0 || !dir_in) as u32) << 16));
        let td_ptrs = self.submit(h, slot, 1, &trbs)?;
        let (code, _) = self.wait_xfer(h, slot, 1, &td_ptrs, 1500)?;
        match code {
            CC_SUCCESS | CC_SHORT => {}
            CC_STALL => { let _ = self.reset_endpoint(h, slot, 1); return Err(Error::Stall); } // o EP0 ficou parado: volta a andar
            c => return Err(Error::Xfer(c)),
        }
        let mut out = vec![0u8; if dir_in { len as usize } else { 0 }];
        if dir_in { dma_rmb(); h.dma_read(cb, &mut out); }
        Ok(out)
    }

    /// Escrita bulk (<= 64 KiB) no endpoint `dci`.
    pub fn bulk_out(&mut self, h: &mut dyn Hw, slot: u8, dci: u8, data: &[u8], timeout: u64) -> Res<()> {
        if data.len() > BULK_BUF { return Err(Error::Bad("bulk acima de 64 KiB".into())); }
        h.dma_write(self.bulk_buf, data);
        let p = self.phys(self.bulk_buf);
        let td_ptrs = self.submit(h, slot, dci, &[(p, data.len() as u32, T_NORMAL << 10 | 1 << 5)])?;
        let (code, resid) = self.wait_xfer(h, slot, dci, &td_ptrs, timeout)?;
        match code {
            CC_SUCCESS => Ok(()),
            CC_SHORT => if resid == 0 { Ok(()) } else { Err(Error::Xfer(code)) },
            CC_STALL => Err(Error::Stall),
            c => Err(Error::Xfer(c)),
        }
    }

    /// Leitura bulk de ate `buf.len()` (<= 64 KiB). Devolve quantos bytes chegaram.
    pub fn bulk_in(&mut self, h: &mut dyn Hw, slot: u8, dci: u8, buf: &mut [u8], timeout: u64) -> Res<usize> {
        if buf.len() > BULK_BUF { return Err(Error::Bad("bulk acima de 64 KiB".into())); }
        let p = self.phys(self.bulk_buf);
        let td_ptrs = self.submit(h, slot, dci, &[(p, buf.len() as u32, T_NORMAL << 10 | 1 << 5 | 1 << 2)])?;
        let (code, resid) = self.wait_xfer(h, slot, dci, &td_ptrs, timeout)?;
        match code {
            CC_SUCCESS | CC_SHORT => {
                let n = buf.len().saturating_sub(resid as usize);
                dma_rmb();
                h.dma_read(self.bulk_buf, &mut buf[..n]);
                Ok(n)
            }
            CC_STALL => Err(Error::Stall),
            c => Err(Error::Xfer(c)),
        }
    }

    /// Recupera um endpoint Halted: Reset Endpoint, CLEAR_FEATURE(ENDPOINT_HALT)
    /// no dispositivo e Set TR Dequeue. Para EP0 nao existe CLEAR_FEATURE.
    pub fn reset_endpoint(&mut self, h: &mut dyn Hw, slot: u8, dci: u8) -> Res<()> {
        let di = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
        let endpoint_addr = self.devs[di].ifaces.iter()
            .flat_map(|iface| iface.eps.iter())
            .find(|ep| ((ep.addr & 0x0F) * 2 + if ep.addr & 0x80 != 0 { 1 } else { 0 }) == dci)
            .map(|ep| ep.addr);
        self.command(h, 0, 0, C_RESET_EP << 10 | (dci as u32) << 16 | (slot as u32) << 24, "Reset Endpoint")?;
        if dci > 1 {
            let addr = endpoint_addr.ok_or_else(|| Error::Bad(format!("DCI {} sem endpoint USB correspondente", dci)))?;
            // Standard endpoint request: bmRequestType=0x02, CLEAR_FEATURE=1,
            // wValue=ENDPOINT_HALT(0), wIndex=endpoint address.
            self.control(h, slot, 0x02, 1, 0, addr as u16, 0, None)?;
        }
        let e = self.devs[di].eps[dci as usize].as_ref().ok_or(Error::Gone)?;
        let deq = (e.ring.enq_phys(h) & !0xF) | e.ring.cycle as u64;
        self.command(h, deq, 0, C_SET_TR_DEQ << 10 | (dci as u32) << 16 | (slot as u32) << 24, "Set TR Dequeue")?;
        Ok(())
    }

    /// Depois de um tempo esgotado: para o endpoint, joga fora o que ficou na fila (Set TR Dequeue no ponteiro de escrita)
    /// e esquece eventos atrasados dele. Melhor esforco: erros dos comandos sao ignorados.
    pub fn recover_endpoint(&mut self, h: &mut dyn Hw, slot: u8, dci: u8) -> Res<()> {
        let di = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
        let ctl = |ty: u32| ty << 10 | (dci as u32) << 16 | (slot as u32) << 24;
        match self.command(h, 0, 0, ctl(C_STOP_EP), "Stop Endpoint") {
            Ok(_) => {
                let e = self.devs[di].eps[dci as usize].as_ref().ok_or(Error::Gone)?;
                let deq = e.ring.enq_phys(h) | e.ring.cycle as u64;
                self.command(h, deq, 0, ctl(C_SET_TR_DEQ), "Set TR Dequeue")?;
            }
            // Se o endpoint ja estiver Halted, executar a sequencia completa
            // de reset + CLEAR_FEATURE no dispositivo + novo dequeue pointer.
            Err(Error::Cmd(_, _)) => self.reset_endpoint(h, slot, dci)?,
            Err(e) => return Err(e),
        }
        self.drain(h);
        self.xfers.retain(|x| !(x.0 == slot && x.1 == dci));
        Ok(())
    }

    // ───────────────────────── descritores ─────────────────────────
    fn get_desc(&mut self, h: &mut dyn Hw, slot: u8, ty: u8, idx: u8, len: u16) -> Res<Vec<u8>> {
        self.control(h, slot, 0x80, 6, (ty as u16) << 8 | idx as u16, 0, len, None)
    }

    fn parse_config(cfg: &[u8]) -> (u8, Vec<Iface>) {
        let mut ifs: Vec<Iface> = Vec::new();
        let mut value = 1;
        let mut i = 0;
        let mut cur_alt0 = false;
        while i + 2 <= cfg.len() {
            let l = cfg[i] as usize;
            if l < 2 || i + l > cfg.len() { break; }
            let d = &cfg[i..i + l];
            match d[1] {
                2 if l >= 9 => value = d[5],
                4 if l >= 9 => {
                    cur_alt0 = d[3] == 0;
                    if cur_alt0 { ifs.push(Iface { num: d[2], class: d[5], sub: d[6], proto: d[7], eps: Vec::new() }); }
                }
                5 if l >= 7 && cur_alt0 => { if let Some(f) = ifs.last_mut() { f.eps.push(Ep { addr: d[2], attrs: d[3], mps: u16::from_le_bytes([d[4], d[5]]), interval: d[6], burst: 0 }); } }
                0x30 if l >= 3 && cur_alt0 => { if let Some(e) = ifs.last_mut().and_then(|f| f.eps.last_mut()) { e.burst = d[2]; } }
                _ => {}
            }
            i += l;
        }
        (value, ifs)
    }

    // ───────────────────────── enumeracao ─────────────────────────
    /// Cria o slot, enderea e le os descritores. Em erro, libera tudo o que alocou.
    fn enumerate(&mut self, h: &mut dyn Hw, root_port: u8, route: u32, speed: u8, parent: Option<(u8, u8)>, tt: Option<(u8, u8)>, depth: u8) -> Res<u8> {
        if self.devs.len() >= self.max_slots { return Err(Error::Bad("sem slots livres".into())); }
        let (slot, _) = self.command(h, 0, 0, C_ENABLE_SLOT << 10, "Enable Slot")?;
        if slot == 0 || slot as usize > self.max_slots || dev_idx(&self.devs, slot).is_some() { return Err(Error::Bad(format!("slot {} invalido", slot))); }
        let r = self.enumerate_slot(h, slot, root_port, route, speed, parent, tt, depth);
        if r.is_err() { self.release_slot(h, slot); }
        r.map(|_| slot)
    }

    fn enumerate_slot(&mut self, h: &mut dyn Hw, slot: u8, root_port: u8, route: u32, speed: u8, parent: Option<(u8, u8)>, tt: Option<(u8, u8)>, depth: u8) -> Res<()> {
        let out_ctx = self.alloc_page(h)?;
        let ring = self.new_ring(h).map_err(|e| { self.free_page(out_ctx); e })?;
        let mps0 = match speed { 2 => 8u16, 1 => 8, 3 => 64, _ => 512 };
        let mut eps: Vec<Option<EpState>> = Vec::new();
        for _ in 0..32 { eps.push(None); }
        eps[1] = Some(EpState { cfg: EpCfg { etype: 4, mps: mps0, burst: 0, interval: 0, avg: 8 }, ring });
        self.devs.push(Dev { slot, speed, route, root_port, parent, tt, depth, vid: 0, pid: 0, class: 0, sub: 0, proto: 0, ifaces: Vec::new(), is_hub: false, hub_ports: 0, ttt: 0, storage: None, out_ctx, eps, children: Vec::new(), failed: Vec::new() });
        let di = self.devs.len() - 1;
        dma_set_u64(h, slot as usize * 8, self.phys(out_ctx));
        self.build_input(h, di, 0b11);
        let inp = self.phys(self.in_ctx);
        self.command(h, inp, 0, C_ADDRESS << 10 | (slot as u32) << 24, "Address Device")?;
        h.sleep_ms(5);
        // 8 primeiros bytes -> bMaxPacketSize0
        let d8 = self.get_desc(h, slot, 1, 0, 8)?;
        if d8.len() < 8 { return Err(Error::Bad("descritor de dispositivo curto".into())); }
        let real = if speed >= 4 { 1u16 << d8[7].min(15) } else { d8[7] as u16 };
        if real != 0 && real != mps0 && speed < 4 && matches!(real, 8 | 16 | 32 | 64) {
            let di = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
            if let Some(e) = self.devs[di].eps[1].as_mut() { e.cfg.mps = real; }
            self.build_input(h, di, 0b10);
            let inp = self.phys(self.in_ctx);
            self.command(h, inp, 0, C_EVALUATE << 10 | (slot as u32) << 24, "Evaluate Context")?;
        }
        let dd = self.get_desc(h, slot, 1, 0, 18)?;
        if dd.len() < 18 { return Err(Error::Bad("descritor de dispositivo curto".into())); }
        let hdr = self.get_desc(h, slot, 2, 0, 9)?;
        let total = u16::from_le_bytes([hdr[2], hdr[3]]).clamp(9, 1024);
        let cfg = self.get_desc(h, slot, 2, 0, total)?;
        let (cfg_value, ifaces) = Self::parse_config(&cfg);
        let di = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
        {
            let d = &mut self.devs[di];
            d.class = dd[4]; d.sub = dd[5]; d.proto = dd[6];
            d.vid = u16::from_le_bytes([dd[8], dd[9]]); d.pid = u16::from_le_bytes([dd[10], dd[11]]);
            d.ifaces = ifaces;
        }
        let (vid, pid, class) = { let d = &self.devs[di]; (d.vid, d.pid, d.class) };
        let desc = self.devs[di].ifaces.iter().map(|f| format!("{:02x}/{:02x}/{:02x}", f.class, f.sub, f.proto)).collect::<Vec<_>>().join(" ");
        let (sp, rp) = (self.devs[di].speed_name(), root_port);
        self.note(format!("dispositivo {:04x}:{:04x} no slot {} (porta raiz {} rota {:#x}, velocidade {}), classe {:02x}, interfaces {}", vid, pid, slot, rp, route, sp, class, desc));
        let is_hub = class == 9 || self.devs[di].ifaces.iter().any(|f| f.class == 9);
        let msc = self.devs[di].ifaces.iter().find(|f| f.class == 8 && f.sub == 6 && f.proto == 0x50).cloned();
        if is_hub {
            self.setup_hub(h, slot, cfg_value)?;
        } else if let Some(f) = msc {
            self.control(h, slot, 0x00, 9, cfg_value as u16, 0, 0, None)?;
            let bin = f.eps.iter().find(|e| e.attrs & 3 == 2 && e.addr & 0x80 != 0).cloned();
            let bout = f.eps.iter().find(|e| e.attrs & 3 == 2 && e.addr & 0x80 == 0).cloned();
            let (Some(bin), Some(bout)) = (bin, bout) else { return Err(Error::Bad("interface de armazenamento sem endpoints bulk".into())) };
            let dci = |e: &Ep| (e.addr & 15) * 2 + (e.addr >> 7);
            let (id, od) = (dci(&bin), dci(&bout));
            let mut add = 1u32;
            for (e, d) in [(&bin, id), (&bout, od)] {
                let ring = self.new_ring(h)?;
                let di = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
                self.devs[di].eps[d as usize] = Some(EpState { cfg: EpCfg { etype: if e.addr & 0x80 != 0 { 6 } else { 2 }, mps: e.mps, burst: e.burst, interval: 0, avg: 1024 }, ring });
                add |= 1 << d;
            }
            let di = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
            self.build_input(h, di, add);
            let inp = self.phys(self.in_ctx);
            self.command(h, inp, 0, C_CONFIGURE << 10 | (slot as u32) << 24, "Configure Endpoint")?;
            self.devs[di].storage = Some(Storage { iface: f.num, in_dci: id, out_dci: od, in_addr: bin.addr, out_addr: bout.addr });
        }
        self.evq.push(UsbEvent::Added(slot));
        if self.devs[dev_idx(&self.devs, slot).ok_or(Error::Gone)?].storage.is_some() { self.evq.push(UsbEvent::Storage(slot)); }
        Ok(())
    }

    fn setup_hub(&mut self, h: &mut dyn Hw, slot: u8, cfg_value: u8) -> Res<()> {
        let di = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
        let (speed, depth) = (self.devs[di].speed, self.devs[di].depth);
        self.control(h, slot, 0x00, 9, cfg_value as u16, 0, 0, None)?;
        // o endpoint de interrupcao entra na configuracao (o slot passa a "Configured"); o driver consulta as portas por GET_STATUS
        let intr = self.devs[di].ifaces.iter().flat_map(|f| f.eps.iter()).find(|e| e.attrs & 3 == 3 && e.addr & 0x80 != 0).cloned();
        let mut add = 1u32;
        if let Some(e) = intr {
            let d = (e.addr & 15) * 2 + 1;
            let ring = self.new_ring(h)?;
            let interval = if speed >= 3 { e.interval.clamp(1, 16) + 0 } else { 8 };
            self.devs[di].eps[d as usize] = Some(EpState { cfg: EpCfg { etype: 7, mps: e.mps, burst: e.burst, interval, avg: e.mps }, ring });
            add |= 1 << d;
        }
        self.build_input(h, di, add);
        let inp = self.phys(self.in_ctx);
        self.command(h, inp, 0, C_CONFIGURE << 10 | (slot as u32) << 24, "Configure Endpoint (hub)")?;
        if speed >= 4 { self.control(h, slot, 0x20, 12, depth as u16, 0, 0, None)?; } // SET_HUB_DEPTH
        let ty = if speed >= 4 { 0x2A } else { 0x29 };
        let d = self.control(h, slot, 0xA0, 6, (ty as u16) << 8, 0, 12, None)?;
        let nports = d[2].min(15);
        let chars = u16::from_le_bytes([d[3], d[4]]);
        let pwr_ms = (d[5] as u32 * 2).clamp(100, 500);
        {
            let dv = &mut self.devs[di];
            dv.is_hub = true; dv.hub_ports = nports; dv.ttt = (chars >> 5 & 3) as u8;
            dv.children = vec![0; nports as usize]; dv.failed = vec![false; nports as usize];
        }
        self.build_input(h, di, 1);
        let inp = self.phys(self.in_ctx);
        self.command(h, inp, 0, C_CONFIGURE << 10 | (slot as u32) << 24, "Configure Endpoint (hub, atualizar slot)")?;
        self.note(format!("hub no slot {}: {} portas, {}", slot, nports, if speed >= 4 { "USB 3" } else { "USB 2" }));
        for p in 1..=nports { let _ = self.control(h, slot, 0x23, 3, 8, p as u16, 0, None); } // PORT_POWER
        h.sleep_ms(pwr_ms);
        Ok(())
    }

    fn release_slot(&mut self, h: &mut dyn Hw, slot: u8) {
        let _ = self.command(h, 0, 0, C_DISABLE_SLOT << 10 | (slot as u32) << 24, "Disable Slot");
        dma_set_u64(h, slot as usize * 8, 0);
        if let Some(i) = dev_idx(&self.devs, slot) {
            let d = self.devs.remove(i);
            self.free_page(d.out_ctx);
            for e in d.eps.into_iter().flatten() { self.free_page(e.ring.off); }
        }
    }

    /// Reset completo de um dispositivo que parou de responder (visto no aparelho: pendrive mudo por mais de 15 s no meio da cópia): derruba o slot e
    /// tudo que está pendurado nele, faz **reset da porta** e deixa o `poll` enumerar de novo (endereço novo, configuração nova, slot novo).
    /// Atrás de hub, o reset da porta é feito pelo próprio caminho de enumeração. Gera `Removed(slot)` e, depois, `Added/Storage` do slot novo.
    pub fn reset_device(&mut self, h: &mut dyn Hw, slot: u8) -> Res<()> {
        let i = dev_idx(&self.devs, slot).ok_or(Error::Gone)?;
        let (root, parent) = (self.devs[i].root_port as usize, self.devs[i].parent);
        self.note(format!("slot {}: parou de responder; reset da porta e nova enumeracao", slot));
        self.remove_tree(h, slot);
        match parent {
            None => {
                let p = root.checked_sub(1).filter(|p| *p < self.max_ports).ok_or(Error::Gone)?;
                self.root_dev[p] = 0;
                self.root_failed[p] = false;
                self.root_retry[p] = (0, 0);
                if self.portsc(h, p) & PS_CCS != 0 { self.reset_root_port(h, p)?; }
            }
            Some((hub, port)) => {
                if let Some(hi) = dev_idx(&self.devs, hub) { if let Some(f) = self.devs[hi].failed.get_mut(port as usize - 1) { *f = false; } }
                self.child_retry.retain(|r| !(r.0 == hub && r.1 == port));
            }
        }
        Ok(())
    }

    /// Remove o dispositivo e tudo que estiver pendurado nele (hubs).
    fn remove_tree(&mut self, h: &mut dyn Hw, slot: u8) {
        let kids: Vec<u8> = dev_idx(&self.devs, slot).map(|i| self.devs[i].children.iter().copied().filter(|&c| c != 0).collect()).unwrap_or_default();
        for k in kids { self.remove_tree(h, k); }
        if dev_idx(&self.devs, slot).is_some() {
            if let Some(i) = dev_idx(&self.devs, slot) {
                if let Some((ps, pp)) = self.devs[i].parent {
                    if let Some(pi) = dev_idx(&self.devs, ps) { if let Some(c) = self.devs[pi].children.get_mut(pp as usize - 1) { *c = 0; } }
                }
            }
            self.release_slot(h, slot);
            self.hub_status_retry.retain(|r| r.0 != slot);
            self.evq.push(UsbEvent::Removed(slot));
            self.note(format!("slot {} removido", slot));
        }
    }

    // ───────────────────────── portas ─────────────────────────
    fn portsc(&mut self, h: &mut dyn Hw, p: usize) -> u32 { rd32(h, self.op + PORT_BASE + p * 0x10) }
    fn set_portsc(&mut self, h: &mut dyn Hw, p: usize, v: u32) { wr32(h, self.op + PORT_BASE + p * 0x10, v) }

    fn reset_root_port(&mut self, h: &mut dyn Hw, p: usize) -> Res<u32> {
        let ps = self.portsc(h, p);
        self.set_portsc(h, p, (ps & PS_KEEP) | PS_PR);
        let t0 = h.now_ms();
        loop {
            let ps = self.portsc(h, p);
            if ps & PS_PRC != 0 && ps & PS_PR == 0 { self.set_portsc(h, p, (ps & PS_KEEP) | (ps & PS_CHG)); return Ok(self.portsc(h, p)); }
            if h.now_ms() - t0 > 600 { return Err(Error::Timeout("reset da porta")); }
            h.sleep_ms(5);
        }
    }

    /// Marca a porta raiz como falha; ate 3 tentativas no total, a cada 1,5 s (hub/pendrive ainda acordando).
    fn fail_root(&mut self, h: &mut dyn Hw, p: usize) {
        self.root_failed[p] = true;
        let tries = self.root_retry[p].0.saturating_add(1);
        self.root_retry[p] = (tries, h.now_ms() + 1500);
        if tries < 3 { self.note(format!("porta raiz {}: vai tentar de novo (tentativa {} de 3)", p + 1, tries + 1)); }
    }

    fn try_root_port(&mut self, h: &mut dyn Hw, p: usize) {
        h.sleep_ms(100); // debounce (USB 2.0: 100 ms de conexao estavel)
        let mut ps = self.portsc(h, p);
        if ps & PS_CCS == 0 { return; }
        self.note(format!("porta raiz {}: conexao (PORTSC {:#010x}, {})", p + 1, ps, if self.usb3_ports[p] { "USB 3" } else { "USB 2" }));
        if ps & PS_PED == 0 {
            match self.reset_root_port(h, p) { Ok(v) => ps = v, Err(e) => { self.note(format!("porta raiz {}: {}", p + 1, e.text())); self.fail_root(h, p); return; } }
            if ps & PS_PED == 0 || ps & PS_CCS == 0 { self.note(format!("porta raiz {}: nao habilitou apos o reset (PORTSC {:#010x})", p + 1, ps)); self.fail_root(h, p); return; }
        }
        let speed = (ps >> 10 & 0xF) as u8;
        match self.enumerate(h, p as u8 + 1, 0, speed, None, None, 0) {
            Ok(slot) => { self.root_dev[p] = slot; self.scan_hub(h, slot); }
            Err(e) => { self.note(format!("porta raiz {}: enumeracao falhou: {}", p + 1, e.text())); self.fail_root(h, p); }
        }
    }

    // ───────────────────────── hubs ─────────────────────────
    fn hub_status(&mut self, h: &mut dyn Hw, slot: u8, port: u8) -> Res<(u16, u16)> {
        let d = self.control(h, slot, 0xA3, 0, 0, port as u16, 4, None)?;
        Ok((u16::from_le_bytes([d[0], d[1]]), u16::from_le_bytes([d[2], d[3]])))
    }

    /// Olha as portas de um hub: novas conexoes viram dispositivos, desconexoes removem a arvore.
    fn scan_hub(&mut self, h: &mut dyn Hw, hub: u8) {
        let Some(hi) = dev_idx(&self.devs, hub) else { return };
        if !self.devs[hi].is_hub { return; }
        let n = self.devs[hi].hub_ports;
        for port in 1..=n {
            let Some(hi) = dev_idx(&self.devs, hub) else { return };
            let _ = hi;
            let now = h.now_ms();
            if self.hub_status_retry.iter().any(|r| r.0 == hub && r.1 == port && now < r.2) {
                continue;
            }
            let (st, ch) = match self.hub_status(h, hub, port) {
                Ok(x) => {
                    self.hub_status_retry.retain(|r| !(r.0 == hub && r.1 == port));
                    x
                }
                Err(e) => {
                    // Não martelar uma porta que não responde a cada ciclo de 250 ms.
                    // O backoff reduz tráfego de controle no mesmo hub e preserva o restante
                    // das portas enquanto a conexão/firmware do hub se recupera.
                    self.hub_status_retry.retain(|r| !(r.0 == hub && r.1 == port));
                    self.hub_status_retry.push((hub, port, now.saturating_add(1500)));
                    self.note(format!("hub {} porta {}: GET_STATUS falhou: {}; nova tentativa em 1500 ms", hub, port, e.text()));
                    continue;
                }
            };
            let hi = match dev_idx(&self.devs, hub) { Some(i) => i, None => return };
            let child = self.devs[hi].children[port as usize - 1];
            let conn = st & 1 != 0;
            if ch & 0x1F != 0 {
                for f in [16u16, 17, 18, 19, 20] { if ch & (1 << (f - 16)) != 0 { let _ = self.control(h, hub, 0x23, 1, f, port as u16, 0, None); } }
            }
            if ch & 1 != 0 && child != 0 { self.remove_tree(h, child); }
            let hi = match dev_idx(&self.devs, hub) { Some(i) => i, None => return };
            let child = self.devs[hi].children[port as usize - 1];
            if !conn {
                self.child_retry.retain(|r| !(r.0 == hub && r.1 == port));
                self.devs[hi].failed[port as usize - 1] = false;
                if child != 0 { self.remove_tree(h, child); }
                continue;
            }
            if child == 0 && self.devs[hi].failed[port as usize - 1] {
                let now = h.now_ms();
                if self.child_retry.iter().any(|r| r.0 == hub && r.1 == port && r.2 < 3 && now >= r.3) { self.devs[hi].failed[port as usize - 1] = false; }
            }
            if child != 0 || self.devs[hi].failed[port as usize - 1] { continue; }
            if let Err(e) = self.enumerate_behind(h, hub, port) {
                self.note(format!("hub {} porta {}: enumeracao falhou: {}", hub, port, e.text()));
                if let Some(hi) = dev_idx(&self.devs, hub) { self.devs[hi].failed[port as usize - 1] = true; }
                let due = h.now_ms() + 1500;
                match self.child_retry.iter_mut().find(|r| r.0 == hub && r.1 == port) { Some(r) => { r.2 = r.2.saturating_add(1); r.3 = due; } None => self.child_retry.push((hub, port, 1, due)) }
            }
        }
    }

    fn enumerate_behind(&mut self, h: &mut dyn Hw, hub: u8, port: u8) -> Res<()> {
        let hi = dev_idx(&self.devs, hub).ok_or(Error::Gone)?;
        let (hspeed, hroute, hdepth, hroot, htt) = { let d = &self.devs[hi]; (d.speed, d.route, d.depth, d.root_port, d.tt) };
        if hdepth >= 4 { return Err(Error::Bad("hubs demais em cascata".into())); }
        h.sleep_ms(100);
        // reset da porta pelo hub
        self.control(h, hub, 0x23, 3, 4, port as u16, 0, None)?; // SET_FEATURE PORT_RESET
        let t0 = h.now_ms();
        let st = loop {
            let (st, ch) = self.hub_status(h, hub, port)?;
            if ch & (1 << 4) != 0 { break st; }
            if h.now_ms() - t0 > 600 { return Err(Error::Timeout("reset da porta do hub")); }
            h.sleep_ms(10);
        };
        let _ = self.control(h, hub, 0x23, 1, 20, port as u16, 0, None); // C_PORT_RESET
        h.sleep_ms(20);
        if st & 1 == 0 || st & 2 == 0 { return Err(Error::Bad(format!("a porta nao habilitou apos o reset (status {:#06x})", st))); }
        let speed = if hspeed >= 4 { 4 } else if st & (1 << 10) != 0 { 3 } else if st & (1 << 9) != 0 { 2 } else { 1 };
        let tt = if speed <= 2 { if hspeed == 3 { Some((hub, port)) } else { htt } } else { None };
        let route = hroute | (port as u32) << (4 * hdepth as u32);
        let slot = self.enumerate(h, hroot, route, speed, Some((hub, port)), tt, hdepth + 1)?;
        if let Some(hi) = dev_idx(&self.devs, hub) { self.devs[hi].children[port as usize - 1] = slot; }
        self.scan_hub(h, slot);
        Ok(())
    }

    // ───────────────────────── laco principal ─────────────────────────
    /// Chamar a cada ~200 ms: olha portas e hubs, enumera o que chegou, remove o que saiu. Devolve os eventos.
    pub fn poll(&mut self, h: &mut dyn Hw) -> Vec<UsbEvent> {
        if self.fatal.is_some() { return Vec::new(); }
        self.drain(h);
        for p in 0..self.max_ports {
            let ps = self.portsc(h, p);
            if ps & PS_CHG != 0 { self.set_portsc(h, p, (ps & PS_KEEP) | (ps & PS_CHG)); }
            let conn = ps & PS_CCS != 0;
            let slot = self.root_dev[p];
            if ps & (1 << 17) != 0 && slot != 0 { self.remove_tree(h, slot); self.root_dev[p] = 0; }
            if conn {
                let (tries, due) = self.root_retry[p];
                if self.root_failed[p] && tries < 3 && h.now_ms() >= due { self.root_failed[p] = false; }
                if self.root_dev[p] == 0 && !self.root_failed[p] { self.try_root_port(h, p); }
            } else {
                self.root_retry[p] = (0, 0);
                if self.root_dev[p] != 0 { let s = self.root_dev[p]; self.remove_tree(h, s); self.root_dev[p] = 0; }
                self.root_failed[p] = false;
            }
        }
        let now = h.now_ms();
        if now.saturating_sub(self.last_hub_poll) >= 250 {
            self.last_hub_poll = now;
            let hubs: Vec<u8> = self.devs.iter().filter(|d| d.is_hub).map(|d| d.slot).collect();
            for hb in hubs { self.scan_hub(h, hb); }
        }
        core::mem::take(&mut self.evq)
    }

    pub fn used_pages(&self) -> usize { self.pages.iter().filter(|u| **u).count() }
    pub fn dev(&self, slot: u8) -> Option<&Dev> { dev_idx(&self.devs, slot).map(|i| &self.devs[i]) }

    pub fn summary(&self) -> String {
        let n = self.devs.len();
        let st = self.devs.iter().filter(|d| d.storage.is_some()).count();
        format!("USB: xHCI {:x}.{:02x}, {} portas; {} dispositivo(s), {} de armazenamento", self.version >> 8, self.version & 0xFF, self.max_ports, n, st)
    }
}
