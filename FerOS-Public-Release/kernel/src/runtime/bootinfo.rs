//! C17: o que o kernel sabe do boot e entrega ao Instalador: modo live (mídia de instalação), slot A/B e se este boot é
//! o teste de uma atualização (`fer.trial=1`), a linha de comando e os módulos que o GRUB carregou.

use super::*;

pub(super) const MAX_MODULES: usize = 32;
#[derive(Clone, Copy)]
pub(super) struct ModEntry { pub start: u32, pub end: u32, pub name: [u8; 24], pub name_len: u8 }

pub(super) static MODULES: Global<([ModEntry; MAX_MODULES], usize)> =
    Global::new(([ModEntry { start: 0, end: 0, name: [0; 24], name_len: 0 }; MAX_MODULES], 0));
pub(super) static CMDLINE: Global<([u8; 256], usize)> = Global::new(([0; 256], 0));
pub static BOOT_LIVE: AtomicBool = AtomicBool::new(false);
pub static BOOT_TRIAL: AtomicBool = AtomicBool::new(false);
/// `b'A'`, `b'B'` ou 0 (sem slot: mídia ou disco de desenvolvimento).
pub static BOOT_SLOT: AtomicU8 = AtomicU8::new(0);

/// Guarda a linha de comando e a lista de módulos. Chamado uma vez, cedo no boot.
pub fn record(mb: Option<&'static [u8]>) {
    let Some(mb) = mb else { return };
    let line = crate::boot::mbinfo::cmdline(mb);
    unsafe {
        let c = CMDLINE.get();
        let n = line.len().min(c.0.len());
        c.0[..n].copy_from_slice(&line.as_bytes()[..n]);
        c.1 = n;
    }
    for w in line.split_ascii_whitespace() {
        match w {
            "fer.live=1" => BOOT_LIVE.store(true, Ordering::Relaxed),
            "fer.trial=1" => BOOT_TRIAL.store(true, Ordering::Relaxed),
            "fer.slot=A" => BOOT_SLOT.store(b'A', Ordering::Relaxed),
            "fer.slot=B" => BOOT_SLOT.store(b'B', Ordering::Relaxed),
            _ => {}
        }
    }
    crate::boot::mbinfo::for_each_module(mb, |m| unsafe {
        let t = MODULES.get();
        if t.1 >= MAX_MODULES || !crate::mem::kernel_space::reachable(m.start as u64, m.end as u64) { return; }
        let name = m.name.split_ascii_whitespace().last().unwrap_or("");
        let mut e = ModEntry { start: m.start, end: m.end, name: [0; 24], name_len: 0 };
        let n = name.len().min(24);
        e.name[..n].copy_from_slice(&name.as_bytes()[..n]);
        e.name_len = n as u8;
        t.0[t.1] = e;
        t.1 += 1;
    });
    let slot = BOOT_SLOT.load(Ordering::Relaxed);
    kprintln!("[BOOT] modo {}{}{}; {} modulo(s) do GRUB",
        if BOOT_LIVE.load(Ordering::Relaxed) { "live (midia de instalacao)" } else if slot != 0 { "instalado" } else { "desenvolvimento" },
        if slot != 0 { if slot == b'A' { ", slot A" } else { ", slot B" } } else { "" },
        if BOOT_TRIAL.load(Ordering::Relaxed) { ", TESTE de atualizacao (sem confirmacao o proximo boot volta ao slot anterior)" } else { "" },
        unsafe { MODULES.get().1 });
    // C22.8: quem carregou (GRUB ou o carregador UEFI do FerOS) e a linha de comando inteira
    kprintln!("[BOOT] carregador: {}; linha do kernel: {}", crate::boot::mbinfo::loader_name(mb).unwrap_or("?"), line);
}

pub(super) fn module(i: usize) -> Option<ModEntry> {
    let t = unsafe { MODULES.get() };
    (i < t.1).then(|| t.0[i])
}

/// Texto do `SYS_BOOT_INFO`.
pub(super) fn write_info(out: &mut [u8], root: &str) -> usize {
    struct W<'a> { b: &'a mut [u8], n: usize }
    impl core::fmt::Write for W<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let k = s.len().min(self.b.len() - self.n);
            self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
            self.n += k;
            Ok(())
        }
    }
    let mut w = W { b: out, n: 0 };
    let slot = BOOT_SLOT.load(Ordering::Relaxed);
    let (c, cn) = unsafe { let c = CMDLINE.get(); (c.0, c.1) };
    let (note, nn) = unsafe { let n = super::ROOT_NOTE.get(); (n.0, n.1) };
    let _ = core::fmt::write(&mut w, format_args!("live={}\nslot={}\ntrial={}\nroot={}\nrootnote={}\ncmdline={}\n",
        BOOT_LIVE.load(Ordering::Relaxed) as u8,
        if slot == 0 { '-' } else { slot as char },
        BOOT_TRIAL.load(Ordering::Relaxed) as u8,
        root,
        core::str::from_utf8(&note[..nn]).unwrap_or(""),
        core::str::from_utf8(&c[..cn]).unwrap_or("")));
    w.n
}
