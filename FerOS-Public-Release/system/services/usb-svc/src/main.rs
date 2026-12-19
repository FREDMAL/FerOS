//! **Driver USB em processo próprio** (C22). Até a C21 o driver xHCI, o armazenamento em massa e os sistemas de
//! arquivos dos pendrives rodavam DENTRO da interface: um pendrive que parasse de responder ou um defeito no driver
//! travava ou derrubava a tela. Agora tudo isso roda aqui. A interface pede pelo `svc_protocol` (pedidos pequenos e
//! uma área compartilhada para os dados) e, se este processo travar ou cair, ela recebe "erro de E/S", continua
//! respondendo e o supervisor dela o recria em frações de segundo.
//!
//! Privilégios: `CAP_PCI | CAP_DMA` (só o controlador xHCI da lista do kernel), `CAP_FS` (o diagnóstico em
//! `/downloads/usb.txt`) e `CAP_IPC` (falar com a interface). Sem tela e sem disco interno.
#![no_std]
#![no_main]
#![allow(dead_code)]
extern crate alloc;

mod arq;
mod driver;

use alloc::string::String;
use alloc::vec::Vec;
use fatcore::Block;
use fer_rt::svc::{Handler, Server};
use fer_rt::svc_protocol::{put_entry, usb::*, Req};
use fer_rt::{println, sys};

fer_rt::entry!(main);

struct Svc { usb: driver::Usb, changed: bool }

fn text(area: &[u8], n: u32) -> String { String::from_utf8_lossy(&area[..(n as usize).min(area.len())]).into_owned() }

fn put(area: &mut [u8], b: &[u8]) -> u32 { let n = b.len().min(area.len()); area[..n].copy_from_slice(&b[..n]); n as u32 }

impl Svc {
    fn snapshot(&self) -> String {
        let mut t = String::new();
        for v in self.usb.volume_names() { t.push_str("V\t"); t.push_str(&v); t.push('\n'); }
        for (slot, label, blocks, live) in self.usb.installer_drives() {
            t.push_str(&alloc::format!("I\t{}\t{}\t{}\t{}\n", slot, blocks, live as u8, label.replace(['\t', '\n'], " ")));
        }
        for l in self.usb.diag_tail() { t.push_str("D\t"); t.push_str(&l.replace('\n', " ")); t.push('\n'); }
        t.push_str("S\t"); t.push_str(&self.usb.status); t.push('\n');
        t
    }
}

impl Handler for Svc {
    fn request(&mut self, r: Req, area: &mut [u8]) -> (i64, u32) {
        let neg = |e: i64| -(e.abs().max(1));
        match r.op {
            OP_LIST => match self.usb.u_list(&text(area, r.n)) {
                Ok(v) => {
                    let mut out = Vec::new();
                    for e in v { put_entry(&mut out, &e.name, e.dir, e.size); }
                    (0, put(area, &out))
                }
                Err(e) => (neg(e), 0),
            },
            OP_STAT => match self.usb.u_stat(&text(area, r.n)) {
                Ok((dir, size)) => { let mut b = [0u8; 9]; b[0] = dir as u8; b[1..].copy_from_slice(&size.to_le_bytes()); (0, put(area, &b)) }
                Err(e) => (neg(e), 0),
            },
            OP_OPEN_R => match self.usb.u_open_read(&text(area, r.n)) { Ok(h) => (h as i64, 0), Err(e) => (neg(e), 0) },
            OP_OPEN_W => match self.usb.u_open_write(&text(area, r.n)) { Ok(h) => (h as i64, 0), Err(e) => (neg(e), 0) },
            OP_READ => {
                let want = (r.b as usize).min(area.len());
                match self.usb.u_read(r.a, &mut area[..want]) { Ok(n) => (n as i64, n as u32), Err(e) => (neg(e), 0) }
            }
            OP_READ_AT => {
                let path = text(area, r.n);
                let want = (r.b as usize).min(area.len());
                match self.usb.u_read_at(&path, r.a, &mut area[..want]) { Ok(n) => (n as i64, n as u32), Err(e) => (neg(e), 0) }
            }
            OP_WRITE => {
                let n = (r.n as usize).min(area.len());
                match self.usb.u_write(r.a, &area[..n]) { Ok(k) => (k as i64, 0), Err(e) => (neg(e), 0) }
            }
            OP_CLOSE => { self.usb.u_close(r.a); (0, 0) }
            OP_MKDIR => match self.usb.u_mkdir(&text(area, r.n)) { Ok(()) => (0, 0), Err(e) => (neg(e), 0) },
            OP_UNLINK => match self.usb.u_unlink(&text(area, r.n)) { Ok(()) => (0, 0), Err(e) => (neg(e), 0) },
            OP_RMDIR => match self.usb.u_rmdir(&text(area, r.n)) { Ok(()) => (0, 0), Err(e) => (neg(e), 0) },
            OP_SYNC => { self.usb.sync(); (0, 0) }
            OP_EJECT => {
                let vol = text(area, r.n);
                match self.usb.eject(&vol) {
                    Ok(label) => { self.changed = true; (0, put(area, label.as_bytes())) }
                    Err(why) => (-1, put(area, why.as_bytes())),
                }
            }
            OP_POLL => {
                let c = core::mem::take(&mut self.changed);
                let t = self.snapshot();
                (c as i64, put(area, t.as_bytes()))
            }
            OP_BLK_READ => {
                let (slot, count) = ((r.b >> 32) as u8, (r.b & 0xFFFF_FFFF) as u32);
                let mut res = (-5i64, 0u32);
                let mut out = Vec::new();
                let ok = self.usb.with_block(slot, &mut |b: &mut dyn Block| {
                    res = match b.read(r.a, count, &mut out) { Ok(()) => (0, 0), Err(e) => { println!("[usb-svc] leitura em bloco: {}", e); (-5, 0) } };
                });
                if ok && res.0 == 0 { (0, put(area, &out)) } else { (if ok { res.0 } else { -6 }, 0) }
            }
            OP_BLK_WRITE => {
                let slot = r.b as u8;
                let n = (r.n as usize).min(area.len());
                let data = area[..n].to_vec();
                let mut res = -5i64;
                let ok = self.usb.with_block(slot, &mut |b: &mut dyn Block| {
                    res = match b.write(r.a, &data) { Ok(()) => 0, Err(e) => { println!("[usb-svc] gravacao em bloco: {}", e); -5 } };
                });
                (if ok { res } else { -6 }, 0)
            }
            _ => (-38, 0),
        }
    }
}

fn main() -> u8 {
    let mut srv = Server::new();
    println!("[usb-svc] driver USB em processo proprio (C22)");
    let mut svc = Svc { usb: driver::Usb::new(), changed: true };
    // a área chega logo depois do KIND_PARENT; atende o que vier enquanto o controlador liga
    let t0 = sys::time_ms();
    while !srv.has_area() && sys::time_ms().saturating_sub(t0) < 2000 { srv.poll(&mut svc); srv.wait(5); }
    let status = svc.usb.start();
    println!("[usb-svc] {} ({} ms)", status, sys::time_ms().saturating_sub(t0));
    srv.hello(&status);
    let mut last_poll = 0u64;
    let mut last_req = 0u64;
    loop {
        let now = sys::time_ms();
        if srv.poll(&mut svc) > 0 { last_req = sys::time_ms(); }
        if now.saturating_sub(last_poll) >= 200 {
            last_poll = now;
            if svc.usb.update(now) { svc.changed = true; srv.event(&[1]); }
        }
        // pedidos seguidos (uma cópia de arquivos): responde rápido; parado: dorme 20 ms (C22.1: antes 5 ms, 200
        // despertares por segundo à toa, que não deixavam o processador descansar e esquentavam o tablet)
        // C25: com a tela apagada, 100 ms (o teclado USB que acorda a tela espera no máximo isso)
        // C27: dorme na própria ida: o pedido da interface acorda o serviço na hora (antes, numa cópia, acordava a cada
        // 1 ms para olhar a fila; parado, o pedido esperava até 20 ms)
        let _ = last_req;
        srv.wait(sys::pace(20, 100, 500));
    }
}
