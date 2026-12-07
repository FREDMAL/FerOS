//! Orquestracao: inicializa um controlador, varre o barramento e abre o primeiro painel I2C-HID de toque que achar,
//! deixando um relatorio de diagnostico (texto) do que viu — o primeiro teste em hardware real serve, antes de tudo, para isso.
use crate::dw::{Bus, Dw};
use crate::ihid::{self, Panel};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Relogio assumido do I2C do LPSS (Sunrise Point/Kaby Lake PCH-LP: 120 MHz) se o firmware nao deixou contagens de SCL.
pub const LPSS_CLK_MHZ: u32 = 120;

/// Tenta achar o painel de toque neste controlador. Cada passo e anotado em `log`.
pub fn run_controller<B: Bus>(dw: &mut Dw<B>, name: &str, log: &mut Vec<String>) -> Option<Panel> {
    let i = dw.info();
    log.push(format!("{}: tipo {:#010x} versao {:#010x} param1 {:#010x} priv_clk {:#x} priv_rst {:#x}", name, i.comp_type, i.comp_version, i.param1, i.priv_clock, i.priv_resets));
    let i = match dw.init(LPSS_CLK_MHZ) {
        Ok(i) => i,
        Err(e) => { log.push(format!("{}: init falhou ({:?}) — controlador sem clock/em reset/D3?", name, e)); return None; }
    };
    log.push(format!("{}: pronto; CON {:#x} SS_HCNT {} SS_LCNT {}", name, i.con, i.ss_hcnt, i.ss_lcnt));
    let found = dw.scan();
    if found.is_empty() { log.push(format!("{}: nenhum dispositivo respondeu (0x08..0x77)", name)); return None; }
    let list: Vec<String> = found.iter().map(|a| format!("{:#04x}", a)).collect();
    log.push(format!("{}: responderam: {}", name, list.join(" ")));
    for &addr in &found {
        if let Some(p) = open_at(dw, name, addr, log) { return Some(p); }
    }
    None
}

/// Abre o painel I2C-HID que está no endereço `addr` (descritor, power-on, reset, relatório, modo rápido). `None` = não abriu.
fn open_at<B: Bus>(dw: &mut Dw<B>, name: &str, addr: u8, log: &mut Vec<String>) -> Option<Panel> {
        match ihid::find_desc(dw, addr) {
        Err(why) => log.push(format!("{} @{:#04x}: nao e I2C-HID:{}", name, addr, why)),
        Ok((reg, d)) => {
            log.push(format!("{} @{:#04x}: I2C-HID (descritor em {:#06x}) VID {:04X} PID {:04X} v{:04X}, relatorio {} bytes, entrada max {}",
                name, addr, reg, d.vendor, d.product, d.version, d.report_desc_len, d.max_input));
            match ihid::open(dw, addr, d) {
                Err(why) => log.push(format!("{} @{:#04x}: nao abriu: {}", name, addr, why)),
                Ok((p, lay)) => {
                    let (xm, ym) = p.tracker.range();
                    log.push(format!("{} @{:#04x}: TELA DE TOQUE ativa: {} campos HID, X 0..{}, Y 0..{}", name, addr, lay.fields.len(), xm, ym));
                    // modo rapido (~400 kHz): a leitura de um relatorio cai de ~5,7 ms para ~1,5 ms; se falhar, volta ao padrao
                    let mut p = p;
                    if dw.set_fast() {
                        let mut probe_ok = false;
                        for _ in 0..3 { if p.poll(dw).is_ok() && p.errs == 0 { probe_ok = true; } else { break; } }
                        if probe_ok { log.push(format!("{} @{:#04x}: I2C em modo rapido (~400 kHz)", name, addr)); }
                        else { dw.set_standard(); p.errs = 0; log.push(format!("{} @{:#04x}: modo rapido falhou; ficou em 100 kHz", name, addr)); }
                    }
                    for (i, ch) in p.report_desc.chunks(32).enumerate() {
                        let hex: Vec<String> = ch.iter().map(|b| format!("{:02x}", b)).collect();
                        log.push(format!("desc[{:04}]: {}", i * 32, hex.join(" ")));
                    }
                    return Some(p);
                }
            }
        }
    }
    None
}

/// **Recuperação**: o barramento parou de responder (ou o painel travou). Reinicializa o controlador e reabre o painel **no mesmo
/// endereço** (rápido, sem varrer o barramento); se não der, faz a varredura completa. `None` = ainda sem toque (tente de novo depois).
pub fn reopen<B: Bus>(dw: &mut Dw<B>, name: &str, addr: u8, log: &mut Vec<String>) -> Option<Panel> {
    if dw.init(LPSS_CLK_MHZ).is_ok() {
        if let Some(p) = open_at(dw, name, addr, log) { return Some(p); }
    }
    run_controller(dw, name, log)
}
