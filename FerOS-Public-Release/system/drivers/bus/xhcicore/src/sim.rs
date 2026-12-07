//! xHC simulado + arvore de dispositivos USB (hubs, pendrive) para testar o driver sem hardware.
//! O simulador FISCALIZA o driver: valida contextos, ciclo dos TRBs, fronteira de 64 KiB, estados de endpoint e ordem dos comandos.
use crate::hw::Hw;
use std::collections::{HashMap, VecDeque};
use std::vec::Vec;

pub const BASE: u64 = 0x1000_3000; // 4 KiB alinhado, de proposito NAO alinhado em 64 KiB
const CAPLEN: usize = 0x20;
const RTS: usize = 0x600;
const DBO: usize = 0x800;
const XECP: usize = 0x900;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ep { Running, Halted, Stopped }
struct SimRing { deq: u64, cycle: bool, state: Ep }

pub struct SimMsc {
    pub image: Vec<u8>,
    pub bs: usize,
    pub write_protected: bool,
    pub not_ready_for: u32,
    in_q: VecDeque<Vec<u8>>,
    out_pending: Option<(Cbw, Vec<u8>)>,
    sense: (u8, u8, u8),
    pub stall_next_in: bool,
    pub dead: bool,
    /// leituras (bulk IN) pedindo mais que isto ficam sem resposta (pendrives que travam com transferências grandes); 0 = sem limite
    pub hang_over: usize,
    pub log: Vec<u8>, // opcodes vistos
    /// START STOP UNIT com LoEj recebido (o pendrive foi ejetado)
    pub ejected: bool,
    /// comandos de ejetar que o dispositivo responde como "não suportado" (ILLEGAL REQUEST), como muitos pendrives
    pub no_eject_cmds: bool,
    /// o próximo estágio de dados de leitura só responde depois de `slow_ms` (pendrive com soluço); `slow_start` marca quando começou a espera
    pub slow_ms: u64,
    slow_start: Option<u64>,
}
#[derive(Clone)]
struct Cbw { tag: u32, len: usize, dir_in: bool, cb: Vec<u8> }

impl SimMsc {
    pub fn new(blocks: usize, bs: usize) -> SimMsc { SimMsc { image: std::vec![0; blocks * bs], bs, write_protected: false, not_ready_for: 0, in_q: VecDeque::new(), out_pending: None, sense: (0, 0, 0), stall_next_in: false, dead: false, hang_over: 0, log: Vec::new(), ejected: false, no_eject_cmds: false, slow_ms: 0, slow_start: None } }
    fn csw(&mut self, tag: u32, resid: u32, status: u8) { let mut c = std::vec![0u8; 13]; c[0..4].copy_from_slice(&0x5342_5355u32.to_le_bytes()); c[4..8].copy_from_slice(&tag.to_le_bytes()); c[8..12].copy_from_slice(&resid.to_le_bytes()); c[12] = status; self.in_q.push_back(c); }
    fn run(&mut self, c: &Cbw, data_out: &[u8]) {
        let op = c.cb[0];
        self.log.push(op);
        let mut resp: Vec<u8> = Vec::new();
        let mut status = 0u8;
        match op {
            0x00 => if self.not_ready_for > 0 { self.not_ready_for -= 1; self.sense = (2, 0x04, 1); status = 1; },
            0x12 => { resp = std::vec![0u8; 36]; resp[4] = 31; resp[8..16].copy_from_slice(b"SimCorp "); resp[16..32].copy_from_slice(b"Flash Disk 3000 "); }
            0x03 => { resp = std::vec![0u8; 18]; resp[0] = 0x70; resp[2] = self.sense.0; resp[7] = 10; resp[12] = self.sense.1; resp[13] = self.sense.2; self.sense = (0, 0, 0); }
            0x25 => { let last = (self.image.len() / self.bs - 1) as u32; resp = std::vec![0u8; 8]; resp[0..4].copy_from_slice(&last.to_be_bytes()); resp[4..8].copy_from_slice(&(self.bs as u32).to_be_bytes()); }
            0x28 | 0x88 => {
                let (lba, n) = if op == 0x28 { (u32::from_be_bytes(c.cb[2..6].try_into().unwrap()) as usize, u16::from_be_bytes([c.cb[7], c.cb[8]]) as usize) } else { (u64::from_be_bytes(c.cb[2..10].try_into().unwrap()) as usize, u32::from_be_bytes(c.cb[10..14].try_into().unwrap()) as usize) };
                if (lba + n) * self.bs > self.image.len() { self.sense = (5, 0x21, 0); status = 1; } else { resp = self.image[lba * self.bs..(lba + n) * self.bs].to_vec(); }
            }
            0x2A | 0x8A => {
                let (lba, n) = if op == 0x2A { (u32::from_be_bytes(c.cb[2..6].try_into().unwrap()) as usize, u16::from_be_bytes([c.cb[7], c.cb[8]]) as usize) } else { (u64::from_be_bytes(c.cb[2..10].try_into().unwrap()) as usize, u32::from_be_bytes(c.cb[10..14].try_into().unwrap()) as usize) };
                if self.write_protected { self.sense = (7, 0x27, 0); status = 1; }
                else if (lba + n) * self.bs > self.image.len() || data_out.len() != n * self.bs { self.sense = (5, 0x21, 0); status = 1; }
                else { self.image[lba * self.bs..(lba + n) * self.bs].copy_from_slice(data_out); }
            }
            0x35 | 0x1E | 0x1B if !self.no_eject_cmds => { if op == 0x1B && c.cb[4] & 2 != 0 { self.ejected = true; } }
            _ => { self.sense = (5, 0x20, 0); status = 1; }
        }
        if c.dir_in && !resp.is_empty() { let n = resp.len().min(c.len); resp.truncate(n); self.in_q.push_back(resp.clone()); }
        let resid = if c.dir_in { c.len - resp.len().min(c.len) } else { 0 };
        self.csw(c.tag, resid as u32, status);
    }
}

pub enum Class { None, Hub { usb3: bool, depth: u16, status: Vec<(u16, u16)>, powered: Vec<bool>, depth_set: bool }, Msc(SimMsc) }

pub struct Node {
    pub speed: u8, // 1 FS, 2 LS, 3 HS, 4 SS
    pub mps0: u8,
    pub vid: u16,
    pub pid: u16,
    pub class: Class,
    pub children: Vec<Option<Node>>,
    pub configured: bool,
    pub address: u8,
    pub cfg_calls: u32,
    pub broken: bool,
}

impl Node {
    /// reset da porta: o dispositivo esquece endereço e configuração e sai de qualquer travamento
    pub fn on_port_reset(&mut self) {
        self.configured = false; self.address = 0;
        if let Class::Msc(m) = &mut self.class { m.dead = false; m.in_q.clear(); m.out_pending = None; m.slow_start = None; m.stall_next_in = false; m.hang_over = 0; }
    }
    pub fn msc(speed: u8, blocks: usize, bs: usize) -> Node { Node { speed, mps0: if speed >= 4 { 9 } else if speed == 3 { 64 } else { 64 }, vid: 0x0781, pid: 0x5581, class: Class::Msc(SimMsc::new(blocks, bs)), children: Vec::new(), configured: false, address: 0, cfg_calls: 0, broken: false } }
    pub fn hub(speed: u8, nports: usize) -> Node { Node { speed, mps0: if speed >= 4 { 9 } else { 64 }, vid: 0x05e3, pid: 0x0610, class: Class::Hub { usb3: speed >= 4, depth: 0, status: std::vec![(0, 0); nports], powered: std::vec![false; nports], depth_set: false }, children: (0..nports).map(|_| None).collect(), configured: false, address: 0, cfg_calls: 0, broken: false } }
    pub fn generic(speed: u8) -> Node { Node { speed, mps0: 64, vid: 0x1234, pid: 0x5678, class: Class::None, children: Vec::new(), configured: false, address: 0, cfg_calls: 0, broken: false } }
    pub fn msc_mut(&mut self) -> Option<&mut SimMsc> { if let Class::Msc(m) = &mut self.class { Some(m) } else { None } }

    fn dev_desc(&self) -> Vec<u8> {
        let (cl, pr) = match self.class { Class::Hub { usb3, .. } => (9, if usb3 { 3 } else { 1 }), _ => (0, 0) };
        let mut d = std::vec![18, 1, if self.speed >= 4 { 0x00 } else { 0x00 }, if self.speed >= 4 { 3 } else { 2 }, cl, 0, pr, self.mps0, 0, 0, 0, 0, 0, 1, 1, 2, 3, 1];
        d[8..10].copy_from_slice(&self.vid.to_le_bytes()); d[10..12].copy_from_slice(&self.pid.to_le_bytes());
        d
    }
    fn cfg_desc(&self) -> Vec<u8> {
        let mut v = std::vec![9, 2, 0, 0, 1, 1, 0, 0x80, 50];
        let ss = self.speed >= 4;
        match &self.class {
            Class::Msc(_) => {
                v.extend_from_slice(&[9, 4, 0, 0, 2, 8, 6, 0x50, 0]);
                v.extend_from_slice(&[7, 5, 0x81, 2, 0x00, if ss { 4 } else { 2 }, 0]);
                if ss { v.extend_from_slice(&[6, 0x30, 3, 0, 0, 0]); }
                v.extend_from_slice(&[7, 5, 0x02, 2, 0x00, if ss { 4 } else { 2 }, 0]);
                if ss { v.extend_from_slice(&[6, 0x30, 3, 0, 0, 0]); }
            }
            Class::Hub { .. } => {
                v.extend_from_slice(&[9, 4, 0, 0, 1, 9, 0, 0, 0]);
                v.extend_from_slice(&[7, 5, 0x81, 3, 4, 0, 12]);
                if ss { v.extend_from_slice(&[6, 0x30, 0, 0, 2, 0]); }
            }
            Class::None => { v.extend_from_slice(&[9, 4, 0, 0, 1, 3, 1, 1, 0]); v.extend_from_slice(&[7, 5, 0x81, 3, 8, 0, 10]); }
        }
        let n = v.len() as u16;
        v[2..4].copy_from_slice(&n.to_le_bytes());
        v
    }

    fn control(&mut self, s: [u8; 8], data_out: &[u8]) -> Result<Vec<u8>, ()> {
        let (rt, req, val, idx, len) = (s[0], s[1], u16::from_le_bytes([s[2], s[3]]), u16::from_le_bytes([s[4], s[5]]), u16::from_le_bytes([s[6], s[7]]) as usize);
        let _ = data_out;
        if self.broken { return Err(()); }
        let cut = |mut v: Vec<u8>| { v.truncate(len); v };
        match (rt, req) {
            (0x80, 6) => match val >> 8 { 1 => Ok(cut(self.dev_desc())), 2 => Ok(cut(self.cfg_desc())), _ => Err(()) },
            (0x00, 9) => { self.configured = true; self.cfg_calls += 1; Ok(Vec::new()) }
            (0xA1, 0xFE) => if matches!(self.class, Class::Msc(_)) { Err(()) } else { Err(()) }, // este pendrive responde STALL a GET MAX LUN (valido)
            (0x02, 1) => Ok(Vec::new()), // CLEAR_FEATURE(ENDPOINT_HALT)
            (0x21, 0xFF) => { if let Class::Msc(m) = &mut self.class { m.in_q.clear(); m.out_pending = None; } Ok(Vec::new()) } // Bulk-Only Mass Storage Reset
            (0x20, 12) => if let Class::Hub { usb3: true, depth, depth_set, .. } = &mut self.class { *depth = val; *depth_set = true; Ok(Vec::new()) } else { Err(()) },
            (0xA0, 6) => if let Class::Hub { usb3, status, .. } = &self.class {
                let n = status.len() as u8;
                if *usb3 && val >> 8 == 0x2A { Ok(cut(std::vec![12, 0x2A, n, 0x09, 0, 3, 0, 0, 0, 0, 0, 0])) }
                else if !*usb3 && val >> 8 == 0x29 { Ok(cut(std::vec![9, 0x29, n, 0x09, 0, 25, 0, 0, 0xFF])) } else { Err(()) }
            } else { Err(()) },
            (0x23, 3) => if let Class::Hub { status, powered, usb3, .. } = &mut self.class {
                let p = idx as usize - 1;
                match val {
                    8 => { powered[p] = true; if self.children[p].is_some() { status[p].0 |= 1 | if *usb3 { 1 << 9 } else { 1 << 8 }; status[p].1 |= 1; } Ok(Vec::new()) }
                    4 => {
                        if let Some(c) = self.children[p].as_mut() {
                            c.on_port_reset();
                            status[p].0 |= 2;
                            status[p].0 &= !((1 << 9) | (1 << 10));
                            if !*usb3 { if c.speed == 2 { status[p].0 |= 1 << 9 } else if c.speed == 3 { status[p].0 |= 1 << 10 } }
                            status[p].1 |= 1 << 4;
                        }
                        Ok(Vec::new())
                    }
                    _ => Err(()),
                }
            } else { Err(()) },
            (0x23, 1) => if let Class::Hub { status, .. } = &mut self.class { let p = idx as usize - 1; status[p].1 &= !(1 << (val - 16)); Ok(Vec::new()) } else { Err(()) },
            (0xA3, 0) => if let Class::Hub { status, .. } = &self.class { let (s, c) = status[idx as usize - 1]; let mut v = s.to_le_bytes().to_vec(); v.extend_from_slice(&c.to_le_bytes()); Ok(cut(v)) } else { Err(()) },
            _ => Err(()),
        }
    }

    /// Liga/desliga um filho numa porta do hub (hot-plug).
    pub fn plug(&mut self, port: usize, mut child: Node) {
        child.address = 0; child.configured = false;
        let Class::Hub { status, powered, usb3, .. } = &mut self.class else { panic!("nao e hub") };
        self.children[port - 1] = Some(child);
        if powered[port - 1] { status[port - 1].0 |= 1 | if *usb3 { 1 << 9 } else { 1 << 8 }; status[port - 1].1 |= 1; }
    }
    pub fn unplug(&mut self, port: usize) {
        let Class::Hub { status, .. } = &mut self.class else { panic!("nao e hub") };
        self.children[port - 1] = None;
        status[port - 1].0 &= !0x3; status[port - 1].1 |= 1;
    }
    fn bulk_out(&mut self, ep: u8, data: &[u8]) -> Result<(), ()> {
        let Class::Msc(m) = &mut self.class else { return Err(()) };
        let _ = ep;
        if let Some((c, mut acc)) = m.out_pending.take() {
            acc.extend_from_slice(data);
            if acc.len() >= c.len { let c2 = c.clone(); m.run(&c2, &acc); } else { m.out_pending = Some((c, acc)); }
            return Ok(());
        }
        if data.len() != 31 || u32::from_le_bytes(data[0..4].try_into().unwrap()) != 0x4342_5355 { return Err(()); }
        let c = Cbw { tag: u32::from_le_bytes(data[4..8].try_into().unwrap()), len: u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize, dir_in: data[12] & 0x80 != 0, cb: data[15..15 + data[14] as usize].to_vec() };
        if !c.dir_in && c.len > 0 { m.out_pending = Some((c, Vec::new())); } else { m.run(&c, &[]); }
        Ok(())
    }
    /// `Ok(None)` = NAK (nada pronto).
    fn bulk_in(&mut self, max: usize, now: u64) -> Result<Option<Vec<u8>>, ()> {
        let Class::Msc(m) = &mut self.class else { return Err(()) };
        if m.slow_ms > 0 && m.in_q.front().is_some_and(|v| v.len() != 13) {
            let t0 = *m.slow_start.get_or_insert(now);
            if now.saturating_sub(t0) < m.slow_ms { return Ok(None); }
            m.slow_start = None; m.slow_ms = 0;
        }
        if m.dead || (m.hang_over > 0 && max > m.hang_over) { return Ok(None); }
        if m.stall_next_in { m.stall_next_in = false; return Err(()); }
        match m.in_q.pop_front() {
            None => Ok(None),
            Some(mut v) => { if v.len() > max { let rest = v.split_off(max); m.in_q.push_front(rest); } Ok(Some(v)) }
        }
    }
}

struct PortSim { node: Option<Node>, portsc: u32, usb3: bool }

pub struct SimXhci {
    pub dma: Vec<u8>,
    pub t: u64,
    /// o "host" simulado diz que pode esperar muito (ver `Hw::patient`)
    pub patient: bool,
    /// transferência que levou NAK: o controlador de verdade tenta de novo sozinho, então o simulador reprocessa o anel a cada passo do relógio
    nak_wait: Option<(u8, u8)>,
    pub csz: usize,
    usbcmd: u32, usbsts: u32, config: u32, dcbaap: u64, crcr_ptr: u64, crcr_cycle: bool,
    erstsz: u32, erstba: u64, erdp: u64, ev_enq: usize, ev_cycle: bool,
    pub ports: Vec<PortSimPub>,
    slots: HashMap<u8, SlotSim>,
    rings: HashMap<(u8, u8), SimRing>,
    bios_owned: bool,
    pub cmds: Vec<u32>,
    pub scratch: usize,
    pub max_slots: u32,
}
pub struct PortSimPub(PortSim);
struct SlotSim { path: (usize, Vec<usize>), hub: bool, hub_ports: u8, entries: u8, ep0_mps: u16, tt: (u8, u8), speed: u8 }

impl SimXhci {
    pub fn new(pages: usize) -> SimXhci {
        let mk = |usb3| PortSimPub(PortSim { node: None, portsc: 0, usb3 });
        SimXhci { dma: std::vec![0; pages * 4096], t: 0, patient: false, nak_wait: None, csz: 32, usbcmd: 0, usbsts: 1, config: 0, dcbaap: 0, crcr_ptr: 0, crcr_cycle: false, erstsz: 0, erstba: 0, erdp: 0, ev_enq: 0, ev_cycle: true,
            ports: std::vec![mk(false), mk(false), mk(true), mk(true)], slots: HashMap::new(), rings: HashMap::new(), bios_owned: true, cmds: Vec::new(), scratch: 2, max_slots: 16 }
    }
    pub fn attach(&mut self, port: usize, node: Node) {
        let p = &mut self.ports[port - 1].0;
        p.portsc |= 1 | 1 << 17; // CCS + CSC
        if p.usb3 { p.portsc |= 2 | (4 << 10); } // SS treinado: ja habilitado
        // USB 2: como no hardware, a velocidade so aparece no PORTSC depois do reset da porta (era `speed << 10 & 0`, que sempre dava 0)
        else { let _ = node.speed; }
        p.node = Some(node);
    }
    pub fn detach(&mut self, port: usize) { let p = &mut self.ports[port - 1].0; p.node = None; p.portsc &= !0x3; p.portsc |= 1 << 17; }
    pub fn node(&mut self, port: usize) -> &mut Node { self.ports[port - 1].0.node.as_mut().unwrap() }
    pub fn portsc(&self, port: usize) -> u32 { self.ports[port - 1].0.portsc }
    pub fn slot_count(&self) -> usize { self.slots.len() }
    pub fn slot_info(&self, slot: u8) -> (u32, u16, (u8, u8)) { let s = &self.slots[&slot]; (s.path.1.iter().rev().fold(0u32, |a, &p| a << 4 | p as u32), s.ep0_mps, s.tt) }

    fn mem_r(&self, phys: u64, n: usize) -> &[u8] { let o = (phys - BASE) as usize; &self.dma[o..o + n] }
    fn mem_w(&mut self, phys: u64, d: &[u8]) { let o = (phys - BASE) as usize; self.dma[o..o + d.len()].copy_from_slice(d); }
    fn r32(&self, p: u64) -> u32 { u32::from_le_bytes(self.mem_r(p, 4).try_into().unwrap()) }
    fn r64(&self, p: u64) -> u64 { u64::from_le_bytes(self.mem_r(p, 8).try_into().unwrap()) }
    fn trb_at(&self, p: u64) -> (u64, u32, u32) { (self.r64(p), self.r32(p + 8), self.r32(p + 12)) }

    fn event(&mut self, param: u64, status: u32, control: u32) {
        assert!(self.usbcmd & 1 != 0, "evento com o xHC parado");
        let seg = self.r64(self.erstba);
        let size = self.r32(self.erstba + 8) as usize;
        let at = seg + (self.ev_enq * 16) as u64;
        let mut b = [0u8; 16];
        b[0..8].copy_from_slice(&param.to_le_bytes()); b[8..12].copy_from_slice(&status.to_le_bytes());
        b[12..16].copy_from_slice(&(control & !1 | self.ev_cycle as u32).to_le_bytes());
        self.mem_w(at, &b);
        self.ev_enq += 1;
        if self.ev_enq == size { self.ev_enq = 0; self.ev_cycle = !self.ev_cycle; }
    }

    fn find(&mut self, path: &(usize, Vec<usize>)) -> Option<&mut Node> {
        let mut n = self.ports[path.0].0.node.as_mut()?;
        for &p in &path.1 { n = n.children.get_mut(p - 1)?.as_mut()?; }
        Some(n)
    }

    fn next_trb(&mut self, r: &mut SimRing) -> Option<(u64, (u64, u32, u32))> {
        for _ in 0..4 {
            let t = self.trb_at(r.deq);
            if (t.2 & 1 != 0) != r.cycle { return None; }
            if t.2 >> 10 & 0x3F == 6 { if t.2 & 2 != 0 { r.cycle = !r.cycle; } r.deq = t.0; continue; }
            let at = r.deq;
            r.deq += 16;
            return Some((at, t));
        }
        panic!("anel so com Links");
    }

    fn do_commands(&mut self) {
        let mut ring = SimRing { deq: self.crcr_ptr, cycle: self.crcr_cycle, state: Ep::Running };
        while let Some((at, (param, status, control))) = self.next_trb(&mut ring) {
            let ty = control >> 10 & 0x3F;
            let slot = (control >> 24) as u8;
            self.cmds.push(ty);
            let mut code = 1u8;
            let mut new_slot = slot;
            match ty {
                23 => {}
                9 => { match (1..=16u8).find(|s| !self.slots.contains_key(s)) { Some(s) => { new_slot = s; self.slots.insert(s, SlotSim { path: (usize::MAX, Vec::new()), hub: false, hub_ports: 0, entries: 0, ep0_mps: 0, tt: (0, 0), speed: 0 }); } None => code = 9 } assert!(self.config != 0, "Enable Slot antes de CONFIG"); }
                10 => { if self.slots.remove(&slot).is_none() { code = 11; } self.rings.retain(|k, _| k.0 != slot); }
                11 | 12 | 13 => code = self.ctx_command(ty, slot, param),
                14 => match self.rings.get_mut(&(slot, (control >> 16 & 0x1F) as u8)) { Some(r) if r.state == Ep::Halted => r.state = Ep::Stopped, _ => code = 19 },
                15 => match self.rings.get_mut(&(slot, (control >> 16 & 0x1F) as u8)) { Some(r) if r.state == Ep::Running => r.state = Ep::Stopped, _ => code = 19 },
                16 => match self.rings.get_mut(&(slot, (control >> 16 & 0x1F) as u8)) { Some(r) if r.state == Ep::Stopped => { r.deq = param & !0xF; r.cycle = param & 1 != 0; r.state = Ep::Running; } _ => code = 19 },
                _ => code = 4,
            }
            let _ = status;
            self.event(at, (code as u32) << 24, 33 << 10 | (new_slot as u32) << 24);
        }
        self.crcr_ptr = ring.deq; self.crcr_cycle = ring.cycle;
    }

    fn ctx_command(&mut self, ty: u32, slot: u8, input: u64) -> u8 {
        let csz = self.csz as u64;
        if !self.slots.contains_key(&slot) { return 11; }
        let drop = self.r32(input);
        let add = self.r32(input + 4);
        assert_eq!(drop, 0);
        assert_eq!(input % 64, 0, "contexto de entrada precisa de 64 bytes de alinhamento");
        let s0 = self.r32(input + csz);
        let s1 = self.r32(input + csz + 4);
        let s2 = self.r32(input + csz + 8);
        let route = s0 & 0xFFFFF;
        let speed = (s0 >> 20 & 0xF) as u8;
        let entries = (s0 >> 27) as u8;
        let root = (s1 >> 16 & 0xFF) as usize;
        let hub = s0 >> 26 & 1 != 0;
        let nports = (s1 >> 24) as u8;
        let ep_ctx = |me: &Self, dci: u64| -> (u32, u32, u64, u32) { let o = input + csz * (dci + 1); (me.r32(o), me.r32(o + 4), me.r64(o + 8), me.r32(o + 16)) };
        match ty {
            11 => {
                assert_eq!(add, 0b11, "Address Device so com A0|A1");
                if root == 0 || root > self.ports.len() || entries < 1 { return 17; }
                let mut path = (root - 1, Vec::new());
                let mut r = route;
                while r != 0 { path.1.push((r & 0xF) as usize); r >>= 4; }
                // o dispositivo precisa estar habilitado (portas) e acessivel pela rota
                let port = &self.ports[root - 1].0;
                if port.portsc & 2 == 0 { return 4; }
                { let mut chain = Vec::new(); let mut n = self.ports[root - 1].0.node.as_ref(); for &p in &path.1 { let Some(h) = n else { return 4 }; chain.push(p); if let Class::Hub { status, .. } = &h.class { if status[p - 1].0 & 2 == 0 { return 4; } } else { return 4; } n = h.children[p - 1].as_ref(); } if n.is_none() { return 4; } }
                let (_, e1, deq, _) = ep_ctx(self, 1);
                assert_eq!(e1 >> 3 & 7, 4, "EP0 precisa ser tipo Control");
                let mps = (e1 >> 16) as u16;
                assert!(mps != 0);
                assert_eq!(deq & 0xF, 1, "DCS=1 e alinhado em 16");
                let node_speed = { let n = self.find(&path).unwrap(); n.address = slot; n.speed };
                assert_eq!(speed, node_speed, "velocidade do slot diferente da do dispositivo");
                if speed <= 2 && root > 0 { let n = self.find(&path).unwrap(); let _ = n; }
                let sl = self.slots.get_mut(&slot).unwrap();
                sl.path = path; sl.entries = entries; sl.ep0_mps = mps; sl.speed = speed; sl.tt = ((s2 & 0xFF) as u8, (s2 >> 8 & 0xFF) as u8);
                self.rings.insert((slot, 1), SimRing { deq: deq & !0xF, cycle: true, state: Ep::Running });
                0x01
            }
            13 => {
                assert_eq!(add, 0b10, "Evaluate so com A1 nestes testes");
                let (_, e1, _, _) = ep_ctx(self, 1);
                self.slots.get_mut(&slot).unwrap().ep0_mps = (e1 >> 16) as u16;
                1
            }
            12 => {
                let path = self.slots[&slot].path.clone();
                let configured = self.find(&path).map(|n| n.configured).unwrap_or(false);
                if add & 1 != 0 {
                    let sl = self.slots.get_mut(&slot).unwrap();
                    sl.hub = hub; sl.hub_ports = nports;
                    if hub { let is_hub = matches!(self.find(&path).map(|n| &n.class), Some(Class::Hub { .. })); assert!(is_hub, "slot marcado como hub, mas o dispositivo nao e"); }
                }
                for dci in 2..32u64 {
                    if add & (1 << dci) == 0 { continue; }
                    if !configured { return 19; } // SET_CONFIGURATION antes do Configure Endpoint
                    assert!(entries as u64 >= dci, "Context Entries ({}) menor que o DCI {}", entries, dci);
                    let (e0, e1, deq, e4) = ep_ctx(self, dci);
                    let etype = e1 >> 3 & 7;
                    assert!(matches!(etype, 2 | 6 | 7), "tipo de endpoint {}", etype);
                    assert_eq!(etype == 6 || etype == 7, dci % 2 == 1, "direcao do tipo x DCI");
                    assert!(e1 >> 16 != 0 && deq & !0xF != 0 && deq & 0xF == 1 && e4 & 0xFFFF != 0, "contexto de endpoint incompleto (mps {} deq {:#x} avg {})", e1 >> 16, deq, e4 & 0xFFFF);
                    let _ = e0;
                    self.rings.insert((slot, dci as u8), SimRing { deq: deq & !0xF, cycle: true, state: Ep::Running });
                }
                1
            }
            _ => 4,
        }
    }

    fn do_transfers(&mut self, slot: u8, dci: u8) {
        let Some(mut ring) = self.rings.remove(&(slot, dci)) else { return };
        let Some(sl) = self.slots.get(&slot) else { self.rings.insert((slot, dci), ring); return };
        let path = sl.path.clone();
        let mut td: Vec<(u64, (u64, u32, u32))> = Vec::new();
        while ring.state == Ep::Running {
            let save = (ring.deq, ring.cycle);
            let Some((at, t)) = self.next_trb(&mut ring) else { break };
            let ty = t.2 >> 10 & 0x3F;
            if dci == 1 {
                td.push((at, t));
                if ty != 4 { continue; }
                // TD de controle completo: Setup [Data] Status
                assert_eq!(td[0].1 .2 >> 10 & 0x3F, 2);
                let setup = td[0].1 .0.to_le_bytes();
                let data = td.get(1).filter(|x| x.1 .2 >> 10 & 0x3F == 3).cloned();
                let dir_in = setup[0] & 0x80 != 0;
                let mut out_data = Vec::new();
                if let Some((_, (buf, len, _))) = data { if !dir_in { out_data = self.mem_r(buf, len as usize & 0x1FFFF).to_vec(); } }
                let last_ioc = t.2 & (1 << 5) != 0;
                let res = match self.find(&path) { Some(n) => n.control(setup, &out_data), None => Err(()) };
                match res {
                    Ok(resp) => {
                        if let Some((_, (buf, len, c))) = data { assert_eq!(c >> 16 & 1 != 0, dir_in, "DIR do Data TRB"); let n = resp.len().min(len as usize); self.mem_w(buf, &resp[..n]); }
                        assert_eq!(t.2 >> 16 & 1 != 0, data.is_none() || !dir_in, "DIR do Status TRB");
                        if last_ioc { self.event(at, 1 << 24, 32 << 10 | (dci as u32) << 16 | (slot as u32) << 24); }
                    }
                    Err(()) => {
                        let (eat, _) = *td.get(1).unwrap_or(&td[0]);
                        self.event(eat, 6 << 24, 32 << 10 | (dci as u32) << 16 | (slot as u32) << 24);
                        ring.state = Ep::Halted;
                    }
                }
                td.clear();
            } else {
                assert_eq!(ty, 1, "so TRBs Normal em bulk");
                let (buf, len, c) = t;
                let len = len as usize & 0x1FFFF;
                assert!(len > 0 && len <= 65536);
                assert_eq!(buf >> 16, (buf + len as u64 - 1) >> 16, "TRB cruzou a fronteira de 64 KiB ({:#x}+{})", buf, len);
                let node_ep = dci / 2;
                let mut resp_code = 1u8; let mut resid = 0usize;
                if dci % 2 == 1 {
                    let now = self.t;
                    match self.find(&path).map(|n| n.bulk_in(len, now)) {
                        Some(Ok(Some(d))) => { self.mem_w(buf, &d); if d.len() < len { resp_code = 13; resid = len - d.len(); } }
                        Some(Ok(None)) => { ring.deq = save.0; ring.cycle = save.1; self.nak_wait = Some((slot, dci)); break; } // NAK: o TRB fica pendente
                        _ => { self.event(at, 6 << 24, 32 << 10 | (dci as u32) << 16 | (slot as u32) << 24); ring.state = Ep::Halted; break; }
                    }
                } else {
                    let d = self.mem_r(buf, len).to_vec();
                    if self.find(&path).map(|n| n.bulk_out(node_ep, &d)) != Some(Ok(())) { self.event(at, 6 << 24, 32 << 10 | (dci as u32) << 16 | (slot as u32) << 24); ring.state = Ep::Halted; break; }
                }
                if c & (1 << 5) != 0 { self.event(at, (resp_code as u32) << 24 | resid as u32, 32 << 10 | (dci as u32) << 16 | (slot as u32) << 24); }
            }
        }
        self.rings.insert((slot, dci), ring);
    }

    fn port_write(&mut self, i: usize, v: u32) {
        let p = &mut self.ports[i].0;
        p.portsc &= !(v & 0x00FE_0000); // RW1C
        if v & 2 != 0 { p.portsc &= !2; p.portsc |= 1 << 18; } // PED escrito com 1 desabilita (o driver NAO deve fazer isso)
        p.portsc = p.portsc & !(1 << 9) | (v & (1 << 9));
        if v & (1 << 4) != 0 && p.portsc & 1 != 0 {
            let sp = p.node.as_ref().map(|n| n.speed).unwrap_or(1) as u32;
            p.portsc |= 2 | 1 << 21; // PED + PRC (reset instantaneo)
            if let Some(n) = p.node.as_mut() { n.on_port_reset(); }
            p.portsc = p.portsc & !(0xF << 10) | sp << 10;
        }
    }
}

impl Hw for SimXhci {
    fn rd(&mut self, off: usize, w: u8) -> u32 {
        let dword = |me: &mut Self, o: usize| -> u32 {
            match o {
                0x00 => CAPLEN as u32 | 0x0100 << 16,
                0x04 => me.max_slots | 1 << 8 | (me.ports.len() as u32) << 24,
                0x08 => ((me.scratch as u32 & 31) << 27) | ((me.scratch as u32 >> 5) << 21),
                0x0C => 0,
                0x10 => ((me.csz == 64) as u32) << 2 | 1 | ((XECP / 4) as u32) << 16,
                0x14 => DBO as u32,
                0x18 => RTS as u32,
                o if o == CAPLEN => me.usbcmd,
                o if o == CAPLEN + 4 => me.usbsts,
                o if o == CAPLEN + 8 => 1,
                o if o == CAPLEN + 0x38 => me.config,
                o if o >= CAPLEN + 0x400 && o < CAPLEN + 0x400 + 0x10 * me.ports.len() => { let i = (o - CAPLEN - 0x400) / 0x10; if (o - CAPLEN - 0x400) % 0x10 == 0 { me.ports[i].0.portsc } else { 0 } }
                o if o == XECP => 1 | 2 << 8 | (me.bios_owned as u32) << 16,
                o if o == XECP + 4 => 0,
                o if o == XECP + 8 => 2 | 4 << 8 | 2 << 24,
                o if o == XECP + 8 + 8 => 1 | 2 << 8,
                o if o == XECP + 8 + 16 => 2 | 3 << 24,
                o if o == XECP + 8 + 16 + 8 => 3 | 2 << 8,
                _ => 0,
            }
        };
        let d = dword(self, off & !3);
        match w { 4 => d, 2 => (d >> ((off & 2) * 8)) & 0xFFFF, _ => (d >> ((off & 3) * 8)) & 0xFF }
    }
    fn wr(&mut self, off: usize, w: u8, v: u32) {
        if off == XECP + 3 && w == 1 { if v & 1 != 0 { self.bios_owned = false; } return; }
        assert_eq!(w, 4, "so escritas de 32 bits nos registradores (off {:#x})", off);
        match off {
            o if o == CAPLEN => {
                if v & 2 != 0 { self.usbcmd = 0; self.usbsts = 1; self.slots.clear(); self.rings.clear(); self.ev_enq = 0; self.ev_cycle = true; self.dcbaap = 0; self.config = 0; return; }
                self.usbcmd = v & 1;
                self.usbsts = if v & 1 != 0 { 0 } else { 1 };
            }
            o if o == CAPLEN + 0x18 => { self.crcr_ptr = self.crcr_ptr & !0xFFFF_FFFF | (v & !0x3F) as u64; self.crcr_cycle = v & 1 != 0; }
            o if o == CAPLEN + 0x1C => { self.crcr_ptr = self.crcr_ptr & 0xFFFF_FFFF | (v as u64) << 32; }
            o if o == CAPLEN + 0x30 => self.dcbaap = self.dcbaap & !0xFFFF_FFFF | v as u64,
            o if o == CAPLEN + 0x34 => self.dcbaap = self.dcbaap & 0xFFFF_FFFF | (v as u64) << 32,
            o if o == CAPLEN + 0x38 => self.config = v,
            o if o >= CAPLEN + 0x400 && o < CAPLEN + 0x400 + 0x10 * self.ports.len() => { let i = (o - CAPLEN - 0x400) / 0x10; self.port_write(i, v); }
            o if o == RTS + 0x20 + 8 => self.erstsz = v,
            o if o == RTS + 0x20 + 0x10 => self.erstba = self.erstba & !0xFFFF_FFFF | (v & !0x3F) as u64,
            o if o == RTS + 0x20 + 0x14 => { self.erstba = self.erstba & 0xFFFF_FFFF | (v as u64) << 32; assert!(self.erstsz == 1 && self.erstba != 0); }
            o if o == RTS + 0x20 + 0x18 => self.erdp = self.erdp & !0xFFFF_FFFF | v as u64,
            o if o == RTS + 0x20 + 0x1C => self.erdp = self.erdp & 0xFFFF_FFFF | (v as u64) << 32,
            o if o >= DBO && o < DBO + 4 * 17 => {
                assert!(self.usbcmd & 1 != 0, "campainha com o xHC parado");
                let n = ((o - DBO) / 4) as u8;
                if n == 0 { self.do_commands(); } else { self.do_transfers(n, v as u8); }
            }
            _ => {}
        }
    }
    fn sleep_ms(&mut self, ms: u32) {
        self.t += ms.max(1) as u64;
        if let Some((s, d)) = self.nak_wait.take() { self.do_transfers(s, d); }
    }
    fn now_ms(&mut self) -> u64 { self.t }
    fn patient(&self) -> bool { self.patient }
    fn dma_phys(&self) -> u64 { BASE }
    fn dma_len(&self) -> usize { self.dma.len() }
    fn dma_read(&self, off: usize, out: &mut [u8]) { out.copy_from_slice(&self.dma[off..off + out.len()]); }
    fn dma_write(&mut self, off: usize, data: &[u8]) { self.dma[off..off + data.len()].copy_from_slice(data); }
}
