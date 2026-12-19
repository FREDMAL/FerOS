//! Codec HDA: enumera a árvore de widgets, acha os caminhos pino → DAC e programa a saída (energia, seleção, amplificadores,
//! controle do pino, EAPD, fluxo/formato). Genérico (como o "generic parser" do Linux): vale para qualquer codec bem comportado.
use crate::ctrl::{get, set, set16, Link};
use crate::hw::Hw;
use alloc::{format, string::String, vec, vec::Vec};

pub const T_OUT: u8 = 0;
pub const T_IN: u8 = 1;
pub const T_MIX: u8 = 2;
pub const T_SEL: u8 = 3;
pub const T_PIN: u8 = 4;

#[derive(Clone, Debug, Default)]
pub struct Widget {
    pub nid: u16,
    pub wtype: u8,
    pub caps: u32,
    pub conns: Vec<u16>,
    pub pin_cfg: u32,
    pub pin_caps: u32,
    pub out_amp: u32,
    pub in_amp: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Speaker, Headphone, LineOut }

#[derive(Clone, Debug)]
pub struct Output {
    pub pin: u16,
    pub kind: Kind,
    /// Do pino até o DAC: `(nid, índice da conexão usada)`; o último nó é o DAC (índice 0 sem significado).
    pub path: Vec<(u16, u8)>,
    pub dac: u16,
    pub presence: bool,
    pub enabled: bool,
}

#[derive(Default)]
pub struct Codec {
    pub cad: u8,
    pub vendor: u32,
    pub revision: u32,
    pub afg: u16,
    pub widgets: Vec<Widget>,
    pub outputs: Vec<Output>,
    pub lines: Vec<String>,
}

pub fn wtype_name(t: u8) -> &'static str { match t { 0 => "saida(DAC)", 1 => "entrada(ADC)", 2 => "mixer", 3 => "seletor", 4 => "pino", 5 => "energia", 6 => "botao de volume", 7 => "beep", 0xF => "fornecedor", _ => "?" } }
pub fn device_name(cfg: u32) -> &'static str { match (cfg >> 20) & 0xF { 0 => "line-out", 1 => "alto-falante", 2 => "fone", 3 => "CD", 4 => "SPDIF-out", 5 => "digital-out", 6 => "modem-linha", 7 => "modem-fone", 8 => "line-in", 9 => "aux", 0xA => "microfone", 0xB => "telefone", 0xC => "SPDIF-in", 0xD => "digital-in", _ => "outro" } }
pub fn connectivity_name(cfg: u32) -> &'static str { match cfg >> 30 { 0 => "jack", 1 => "SEM conexao", 2 => "fixo", _ => "jack+fixo" } }

impl Widget {
    fn out_amp_present(&self) -> bool { self.caps & 4 != 0 }
    fn in_amp_present(&self) -> bool { self.caps & 2 != 0 }
}

/// Ganho "0 dB" do amplificador a partir dos caps (offset), limitado ao número de passos.
pub fn amp_gain(caps: u32) -> u32 {
    let (offset, steps) = (caps & 0x7F, (caps >> 8) & 0x7F);
    if offset > 0 { offset } else { steps * 3 / 4 }
}
fn amp_payload(output: bool, input: bool, index: u8, mute: bool, gain: u32) -> u32 {
    (output as u32) << 15 | (input as u32) << 14 | 1 << 13 | 1 << 12 | (index as u32 & 0xF) << 8 | (mute as u32) << 7 | (gain & 0x7F)
}

fn conn_list(h: &mut dyn Hw, l: &mut Link, nid: u16) -> Vec<u16> {
    let Some(len) = get(h, l, nid, 0xF00, 0x0E) else { return Vec::new() };
    let (long, n) = (len & 0x80 != 0, (len & 0x7F) as usize);
    let n = n.min(32);
    let (per, bits) = if long { (2usize, 16u32) } else { (4usize, 8u32) };
    let mut v: Vec<u16> = Vec::new();
    let mut i = 0;
    while i < n {
        let Some(w) = get(h, l, nid, 0xF02, i as u32) else { break };
        for k in 0..per {
            if i + k >= n { break; }
            let e = (w >> (k as u32 * bits)) & ((1 << bits) - 1);
            let (range, val) = (e >> (bits - 1) & 1 == 1, (e & ((1 << (bits - 1)) - 1)) as u16);
            if range && !v.is_empty() {
                let from = *v.last().unwrap();
                for x in (from + 1)..=val { v.push(x); }
            } else { v.push(val); }
        }
        i += per;
    }
    v.truncate(32);
    v
}

impl Codec {
    /// Lê o codec `l.cad`: raiz → grupo de função de áudio → widgets. Preenche `lines` (dump legível).
    pub fn enumerate(h: &mut dyn Hw, l: &mut Link) -> Result<Codec, String> {
        let mut c = Codec { cad: l.cad, ..Default::default() };
        c.vendor = get(h, l, 0, 0xF00, 0x00).ok_or("o codec nao respondeu ao pedido de ID (verbo get_param 0x00 deu timeout)")?;
        if c.vendor == 0 || c.vendor == 0xFFFF_FFFF { return Err(format!("o codec respondeu ID invalido ({:08x})", c.vendor)); }
        c.revision = get(h, l, 0, 0xF00, 0x02).unwrap_or(0);
        c.lines.push(format!("codec {}: vendor/produto {:08x}  revisao {:08x}", l.cad, c.vendor, c.revision));
        let sub = get(h, l, 0, 0xF00, 0x04).ok_or("sem resposta da raiz (sub node count)")?;
        let (fg0, fgn) = ((sub >> 16) as u16 & 0xFF, (sub & 0xFF) as u16);
        c.lines.push(format!("raiz: {} grupo(s) de funcao a partir do nid {}", fgn, fg0));
        for fg in fg0..fg0 + fgn.min(8) {
            let ty = get(h, l, fg, 0xF00, 0x05).unwrap_or(0) & 0xFF;
            c.lines.push(format!("  grupo nid {}: tipo {} ({})", fg, ty, if ty == 1 { "AUDIO" } else { "outro" }));
            if ty == 1 && c.afg == 0 { c.afg = fg; }
        }
        if c.afg == 0 { return Err("o codec nao tem grupo de funcao de audio".into()); }
        let afg = c.afg;
        set(h, l, afg, 0x705, 0); // D0
        h.sleep_ms(10);
        let sub = get(h, l, afg, 0xF00, 0x04).ok_or("sem resposta do grupo de audio (sub node count)")?;
        let (w0, wn) = ((sub >> 16) as u16 & 0xFF, ((sub & 0xFF) as u16).min(128));
        c.lines.push(format!("grupo de audio nid {}: {} widgets a partir do nid {}", afg, wn, w0));
        let mut dead = 0;
        for nid in w0..w0 + wn {
            let Some(caps) = get(h, l, nid, 0xF00, 0x09) else { dead += 1; if dead >= 5 { return Err("5 widgets sem resposta seguidos: link do codec instavel".into()); } continue };
            dead = 0;
            let mut w = Widget { nid, wtype: (caps >> 20 & 0xF) as u8, caps, ..Default::default() };
            if caps & 0x100 != 0 { w.conns = conn_list(h, l, nid); }
            if w.wtype == T_PIN {
                w.pin_cfg = get(h, l, nid, 0xF1C, 0).unwrap_or(0);
                w.pin_caps = get(h, l, nid, 0xF00, 0x0C).unwrap_or(0);
            }
            if w.out_amp_present() { w.out_amp = if caps & 8 != 0 { get(h, l, nid, 0xF00, 0x12).unwrap_or(0) } else { get(h, l, afg, 0xF00, 0x12).unwrap_or(0) }; }
            if w.in_amp_present() { w.in_amp = if caps & 8 != 0 { get(h, l, nid, 0xF00, 0x0D).unwrap_or(0) } else { get(h, l, afg, 0xF00, 0x0D).unwrap_or(0) }; }
            let mut line = format!("  nid {:>3} {:<14} caps {:08x}", nid, wtype_name(w.wtype), caps);
            if !w.conns.is_empty() { line.push_str(&format!(" conexoes {:?}", w.conns)); }
            if w.wtype == T_PIN { line.push_str(&format!(" cfg {:08x} [{} / {}] pincaps {:08x}", w.pin_cfg, device_name(w.pin_cfg), connectivity_name(w.pin_cfg), w.pin_caps)); }
            if w.out_amp != 0 { line.push_str(&format!(" amp-saida {:08x}", w.out_amp)); }
            if w.in_amp != 0 { line.push_str(&format!(" amp-entrada {:08x}", w.in_amp)); }
            c.lines.push(line);
            c.widgets.push(w);
        }
        // GPIO do grupo (para diagnostico: alto-falantes externos as vezes ligam por GPIO do codec)
        let gpio = get(h, l, afg, 0xF00, 0x11).unwrap_or(0);
        if gpio & 0xFF != 0 {
            let (data, dir, mask) = (get(h, l, afg, 0xF15, 0).unwrap_or(0), get(h, l, afg, 0xF17, 0).unwrap_or(0), get(h, l, afg, 0xF16, 0).unwrap_or(0));
            c.lines.push(format!("GPIO do codec: {} pino(s); dados {:02x} direcao {:02x} mascara {:02x}", gpio & 0xFF, data & 0xFF, dir & 0xFF, mask & 0xFF));
        }
        c.find_outputs();
        Ok(c)
    }

    fn widget(&self, nid: u16) -> Option<&Widget> { self.widgets.iter().find(|w| w.nid == nid) }

    /// Caminho do nó `nid` até um DAC (profundidade máxima 6): `(nid, índice da conexão)` por nó, terminando no DAC.
    fn path_to_dac(&self, nid: u16, depth: u8) -> Option<Vec<(u16, u8)>> {
        let w = self.widget(nid)?;
        if depth > 6 { return None; }
        for (i, &child) in w.conns.iter().enumerate() {
            let Some(cw) = self.widget(child) else { continue };
            if cw.wtype == T_OUT {
                return Some(vec![(nid, i as u8), (child, 0)]);
            }
            if cw.wtype == T_MIX || cw.wtype == T_SEL {
                if let Some(mut rest) = self.path_to_dac(child, depth + 1) {
                    let mut p = vec![(nid, i as u8)];
                    p.append(&mut rest);
                    return Some(p);
                }
            }
        }
        None
    }

    fn find_outputs(&mut self) {
        let mut outs: Vec<Output> = Vec::new();
        let try_pin = |this: &Codec, w: &Widget, kind: Kind, outs: &mut Vec<Output>| {
            if let Some(path) = this.path_to_dac(w.nid, 0) {
                let dac = path.last().unwrap().0;
                outs.push(Output { pin: w.nid, kind, path, dac, presence: false, enabled: false });
            }
        };
        // 1) pelo "default config" que a BIOS deixou nos pinos
        for w in self.widgets.iter().filter(|w| w.wtype == T_PIN && w.pin_caps & 0x10 != 0 && w.pin_cfg >> 30 != 1) {
            let kind = match (w.pin_cfg >> 20) & 0xF { 0 => Kind::LineOut, 1 => Kind::Speaker, 2 => Kind::Headphone, _ => continue };
            try_pin(self, w, kind, &mut outs);
        }
        // 2) sem nada configurado: qualquer pino capaz de saida (diagnostico)
        if outs.is_empty() {
            for w in self.widgets.iter().filter(|w| w.wtype == T_PIN && w.pin_caps & 0x10 != 0) { try_pin(self, w, Kind::LineOut, &mut outs); }
            if !outs.is_empty() { self.lines.push("AVISO: nenhum pino de saida configurado pela BIOS; usando todos os pinos capazes de saida".into()); }
        }
        for o in &outs {
            let p: Vec<String> = o.path.iter().map(|(n, i)| format!("{}[{}]", n, i)).collect();
            self.lines.push(format!("saida: pino {} ({:?}) -> DAC {}  caminho {}", o.pin, o.kind, o.dac, p.join(" -> ")));
        }
        if outs.is_empty() { self.lines.push("NENHUM caminho pino -> DAC encontrado".into()); }
        self.outputs = outs;
    }

    /// C27.5: codecs Realtek têm registradores próprios ("coef", no widget de fornecedor 0x20). Nestes modelos o codec
    /// nasce controlando sozinho o amplificador externo (EAPD automático) e o corta ou segura quando acha que pode: o
    /// alto-falante sai baixo ou some. O Linux desliga esse automatismo na partida (`alc_fill_eapd_coef`, coef 0x10 bit
    /// 9, mesma lista de modelos); quem manda no EAPD é o driver (verbo 0x70C, em `program`).
    fn realtek_eapd(&mut self, h: &mut dyn Hw, l: &mut Link) {
        const COEF10_BIT9: [u32; 17] = [0x0230, 0x0233, 0x0235, 0x0236, 0x0245, 0x0255, 0x0256, 0x0257, 0x0282, 0x0283, 0x0286, 0x0287, 0x0288, 0x0298, 0x0300, 0x0225, 0x0295];
        if self.vendor >> 16 != 0x10EC || !COEF10_BIT9.contains(&(self.vendor & 0xFFFF)) { return; }
        if !self.widgets.iter().any(|w| w.nid == 0x20 && w.wtype == 0xF) { return; }
        set16(h, l, 0x20, 0x5, 0x10); // índice
        let Some(v) = get(h, l, 0x20, 0xC00, 0).map(|v| v & 0xFFFF) else { return };
        if v & (1 << 9) != 0 {
            set16(h, l, 0x20, 0x5, 0x10); // a leitura avança o índice
            set16(h, l, 0x20, 0x4, v & !(1 << 9));
        }
        self.lines.push(format!("Realtek {:04x}: coef 0x10 = {:04x}{}", self.vendor & 0xFFFF, v, if v & (1 << 9) != 0 { " -> EAPD automatico desligado" } else { " (EAPD automatico ja desligado)" }));
    }

    /// Liga todo o caminho de cada saída e aponta os DACs para o fluxo `tag` com o formato `fmt`.
    pub fn program(&mut self, h: &mut dyn Hw, l: &mut Link, tag: u32, fmt: u32) {
        self.realtek_eapd(h, l);
        let outs = self.outputs.clone();
        let mut log: Vec<String> = Vec::new();
        for o in &outs {
            for (k, &(nid, idx)) in o.path.iter().enumerate() {
                let Some(w) = self.widget(nid).cloned() else { continue };
                if w.caps & 0x80 != 0 { set(h, l, nid, 0x705, 0); } // energia D0
                let last = k + 1 == o.path.len();
                if last {
                    set(h, l, nid, 0x706, tag << 4); // fluxo, canal 0
                    set16(h, l, nid, 0x2, fmt);
                } else if (w.wtype == T_SEL || w.wtype == T_PIN) && w.conns.len() > 1 {
                    set(h, l, nid, 0x701, idx as u32);
                }
                if w.out_amp_present() && w.out_amp != 0 { set16(h, l, nid, 0x3, amp_payload(true, false, 0, false, amp_gain(w.out_amp))); }
                if (w.wtype == T_MIX || w.wtype == T_SEL) && w.in_amp_present() && w.in_amp != 0 && !last {
                    // so a conexao usada fica aberta (as outras ficam mudas, para nao somar ruido de outras fontes)
                    for i in 0..w.conns.len().min(15) as u8 { set16(h, l, nid, 0x3, amp_payload(false, true, i, i != idx, amp_gain(w.in_amp))); }
                }
            }
            if let Some(p) = self.widget(o.pin).cloned() {
                if p.pin_caps & 0x10000 != 0 { set(h, l, p.nid, 0x70C, 2); } // EAPD ligado
            }
            let dac = o.dac;
            let (sf, ss) = (get(h, l, dac, 0xA00, 0).unwrap_or(0xFFFF_FFFF), get(h, l, dac, 0xF06, 0).unwrap_or(0xFFFF_FFFF));
            // C27.5: o volume que cada amplificador do caminho aceitou (passo lido de volta / 0 dB / máximo): "som baixo" se vê aqui
            let mut amps = String::new();
            for &(nid, _) in &o.path {
                let Some(w) = self.widget(nid).filter(|w| w.out_amp_present() && w.out_amp & 0x7F00 != 0) else { continue };
                let (le, ri) = (get(h, l, nid, 0xBA0, 0).unwrap_or(0xFF), get(h, l, nid, 0xB80, 0).unwrap_or(0xFF));
                amps.push_str(&format!(" nid {} {}/{} (0 dB {}, max {})", nid, le & 0xFF, ri & 0xFF, w.out_amp & 0x7F, (w.out_amp >> 8) & 0x7F));
            }
            if !amps.is_empty() { log.push(format!("  amplificadores do pino {}:{}", o.pin, amps)); }
            log.push(format!("  DAC {}: formato lido {:04x} (pedido {:04x}), fluxo/canal lido {:02x} (pedido {:02x})", dac, sf & 0xFFFF, fmt, ss & 0xFF, tag << 4));
        }
        self.lines.append(&mut log);
        self.apply_pins(h, l, true);
    }

    /// Lê a presença do fone (pinos com detecção) e liga/desliga os pinos de saída: com fone, o alto-falante cala.
    /// Devolve `true` se algo mudou.
    pub fn apply_pins(&mut self, h: &mut dyn Hw, l: &mut Link, force: bool) -> bool {
        let mut hp_plugged = false;
        for i in 0..self.outputs.len() {
            if self.outputs[i].kind != Kind::Headphone { continue; }
            let pin = self.outputs[i].pin;
            let caps = self.widget(pin).map(|w| w.pin_caps).unwrap_or(0);
            if caps & 4 == 0 { continue; } // sem detecção de presença
            if caps & 2 != 0 { set(h, l, pin, 0x709, 0); h.sleep_ms(2); } // dispara a medida
            let sense = get(h, l, pin, 0xF09, 0).unwrap_or(0);
            let plugged = sense & 0x8000_0000 != 0;
            self.outputs[i].presence = plugged;
            hp_plugged |= plugged;
        }
        let mut changed = false;
        for i in 0..self.outputs.len() {
            let (pin, kind) = (self.outputs[i].pin, self.outputs[i].kind);
            let want = !(kind == Kind::Speaker && hp_plugged);
            if want == self.outputs[i].enabled && !force { continue; }
            let ctl = if !want { 0 } else if kind == Kind::Headphone { 0xC0 } else { 0x40 };
            set(h, l, pin, 0x707, ctl);
            if force || want != self.outputs[i].enabled { changed = true; }
            self.outputs[i].enabled = want;
        }
        changed
    }

    /// Experimento (arquivo som.cfg): põe nos GPIO do grupo de áudio os bits de `mask` em 1 (máscara, direção de saída e dados).
    pub fn set_gpio(&mut self, h: &mut dyn Hw, l: &mut Link, mask: u32) {
        let afg = self.afg;
        set(h, l, afg, 0x716, mask & 0xFF);
        set(h, l, afg, 0x717, mask & 0xFF);
        set(h, l, afg, 0x715, mask & 0xFF);
        let back = get(h, l, afg, 0xF15, 0).unwrap_or(0);
        self.lines.push(format!("GPIO: pedido {:02x}, dados lidos {:02x}", mask & 0xFF, back & 0xFF));
    }
}
