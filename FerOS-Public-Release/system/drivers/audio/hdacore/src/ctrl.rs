//! Controlador HDA: reset do link, anéis CORB/RIRB (comandos ao codec) e o fluxo de saída (BDL + DMA cíclico).
use crate::hw::{reg, wait_until, Hw, AUDIO_LEN, AUDIO_OFF, BDL_ENTRIES, BDL_OFF, CORB_OFF, RIRB_OFF};
use alloc::{format, string::String};

/// Estado do link: tamanho dos anéis e ponteiros de software.
pub struct Link {
    pub corb_n: usize,
    pub rirb_n: usize,
    corb_wp: usize,
    rirb_rp: usize,
    pub cad: u8,
    pub verbs: u32,
    pub timeouts: u32,
}

impl Link {
    pub fn new(cad: u8) -> Link { Link { corb_n: 256, rirb_n: 256, corb_wp: 0, rirb_rp: 0, cad, verbs: 0, timeouts: 0 } }
}

/// Sai e volta do reset (CRST). Devolve STATESTS (bit i = codec i respondeu). Erro só se o controlador não obedece.
pub fn reset_controller(h: &mut dyn Hw) -> Result<u16, String> {
    let g = h.rd(reg::GCTL, 4);
    if g == 0xFFFF_FFFF { return Err("GCTL = 0xFFFFFFFF: o controlador nao responde (desligado ou fora de D0)".into()); }
    h.wr(reg::GCTL, 4, 0);
    if !wait_until(h, 100, |h| h.rd(reg::GCTL, 4) & 1 == 0) { return Err("o controlador nao entrou em reset (GCTL.CRST ficou 1)".into()); }
    h.sleep_ms(2);
    h.wr(reg::GCTL, 4, 1);
    if !wait_until(h, 200, |h| h.rd(reg::GCTL, 4) & 1 == 1) { return Err("o controlador nao saiu do reset (GCTL.CRST ficou 0)".into()); }
    // os codecs levam >= 521 us para sinalizar presenca; espera ate 500 ms pelo primeiro
    wait_until(h, 500, |h| h.rd(reg::STATESTS, 2) & 0x7FFF != 0);
    h.sleep_ms(5);
    Ok((h.rd(reg::STATESTS, 2) & 0x7FFF) as u16)
}

fn size_code(cap: u32) -> (usize, u32) { if cap & 4 != 0 { (256, 2) } else if cap & 2 != 0 { (16, 1) } else { (2, 0) } }

/// Liga CORB e RIRB. A regiao de DMA deve estar zerada pelo chamador ou e zerada aqui.
pub fn init_rings(h: &mut dyn Hw, l: &mut Link) -> Result<(), String> {
    let phys = h.dma_phys();
    if phys & 0x7F != 0 { return Err(format!("regiao de DMA {:#x} nao alinhada em 128 bytes", phys)); }
    if phys >> 32 != 0 && h.rd(reg::GCAP, 2) & 1 == 0 { return Err(format!("DMA em {:#x} (> 4 GiB) mas o controlador nao tem 64 bits (GCAP.64OK=0)", phys)); }
    for o in (0..crate::hw::BDL_OFF).step_by(4) { h.dma_wr32(o, 0); }
    // para os dois anéis
    h.wr(reg::CORBCTL, 1, 0);
    h.wr(reg::RIRBCTL, 1, 0);
    wait_until(h, 50, |h| h.rd(reg::CORBCTL, 1) & 2 == 0);
    wait_until(h, 50, |h| h.rd(reg::RIRBCTL, 1) & 2 == 0);
    let (cn, cc) = size_code(h.rd(reg::CORBSIZE, 1) >> 4);
    let (rn, rc) = size_code(h.rd(reg::RIRBSIZE, 1) >> 4);
    l.corb_n = cn;
    l.rirb_n = rn;
    h.wr(reg::CORBSIZE, 1, cc);
    h.wr(reg::RIRBSIZE, 1, rc);
    let (cb, rb) = (phys + CORB_OFF as u64, phys + RIRB_OFF as u64);
    h.wr(reg::CORBLBASE, 4, cb as u32);
    h.wr(reg::CORBUBASE, 4, (cb >> 32) as u32);
    h.wr(reg::RIRBLBASE, 4, rb as u32);
    h.wr(reg::RIRBUBASE, 4, (rb >> 32) as u32);
    // reset do ponteiro de leitura do CORB (bit 15 sobe, depois desce)
    h.wr(reg::CORBRP, 2, 0x8000);
    wait_until(h, 20, |h| h.rd(reg::CORBRP, 2) & 0x8000 != 0);
    h.wr(reg::CORBRP, 2, 0);
    wait_until(h, 20, |h| h.rd(reg::CORBRP, 2) & 0x8000 == 0);
    h.wr(reg::CORBWP, 2, 0);
    l.corb_wp = 0;
    // reset do ponteiro de escrita do RIRB; sem interrupcoes (consulta por polling)
    h.wr(reg::RIRBWP, 2, 0x8000);
    // C22: contagem máxima (255). Com 1, o QEMU (intel-hda) para de processar o CORB depois de cada resposta até o
    // RINTFL ser limpo: a 3a pergunta ao codec dava timeout e o som não ligava no QEMU
    h.wr(reg::RINTCNT, 2, 0xFF);
    l.rirb_rp = 0;
    h.wr(reg::RIRBCTL, 1, 2); // RIRBDMAEN
    h.wr(reg::CORBCTL, 1, 2); // CORBRUN
    if !wait_until(h, 50, |h| h.rd(reg::CORBCTL, 1) & 2 != 0 && h.rd(reg::RIRBCTL, 1) & 2 != 0) { return Err("CORB/RIRB nao ligaram (RUN nao ficou 1)".into()); }
    Ok(())
}

/// Envia um comando de 20 bits (`verb12 << 8 | payload8` ou `verb4 << 16 | payload16`) ao nó `nid` e espera a resposta.
pub fn send(h: &mut dyn Hw, l: &mut Link, nid: u16, cmd20: u32) -> Option<u32> {
    let cmd = ((l.cad as u32) << 28) | ((nid as u32 & 0xFF) << 20) | (cmd20 & 0xF_FFFF);
    l.corb_wp = (l.corb_wp + 1) % l.corb_n;
    h.dma_wr32(CORB_OFF + l.corb_wp * 4, cmd);
    h.wr(reg::CORBWP, 2, l.corb_wp as u32);
    l.verbs += 1;
    for _ in 0..100 {
        loop {
            let wp = (h.rd(reg::RIRBWP, 2) & 0xFF) as usize % l.rirb_n;
            if wp == l.rirb_rp { break; }
            l.rirb_rp = (l.rirb_rp + 1) % l.rirb_n;
            let (resp, ex) = (h.dma_rd32(RIRB_OFF + l.rirb_rp * 8), h.dma_rd32(RIRB_OFF + l.rirb_rp * 8 + 4));
            h.wr(reg::RIRBSTS, 1, 0x05); // C22: RINTFL/RIRBOIS limpos (o controlador continua entregando respostas)
            if ex & 0x10 != 0 { continue; } // resposta nao solicitada (evento de jack): ignora
            return Some(resp);
        }
        h.sleep_ms(1);
    }
    l.timeouts += 1;
    None
}

/// `get`: verbo de 12 bits + payload de 8 bits.
pub fn get(h: &mut dyn Hw, l: &mut Link, nid: u16, verb: u32, payload: u32) -> Option<u32> { send(h, l, nid, (verb & 0xFFF) << 8 | (payload & 0xFF)) }
/// `set`: verbo de 12 bits + payload de 8 bits (nao interessa a resposta, mas espera para manter a ordem).
pub fn set(h: &mut dyn Hw, l: &mut Link, nid: u16, verb: u32, payload: u32) -> bool { get(h, l, nid, verb, payload).is_some() }
/// Verbos de 4 bits com payload de 16 bits (ganho do amplificador = 0x3, formato do fluxo = 0x2).
pub fn set16(h: &mut dyn Hw, l: &mut Link, nid: u16, verb4: u32, payload: u32) -> bool { send(h, l, nid, (verb4 & 0xF) << 16 | (payload & 0xFFFF)).is_some() }

// ───────────── fluxo de saida ─────────────

/// Formato do fluxo: 48 kHz, 16 bits, 2 canais.
pub const FMT_48K_16_STEREO: u32 = 0x0011;
pub const STREAM_TAG: u32 = 1;

/// Preenche a BDL e programa o descritor do fluxo de saida `sd`. O buffer de audio precisa estar zerado (silencio).
pub fn setup_stream(h: &mut dyn Hw, sd: usize) -> Result<(), String> {
    let base = reg::sd(sd);
    // reset do fluxo
    let c = h.rd(base + reg::SD_CTL, 1);
    h.wr(base + reg::SD_CTL, 1, c | 1);
    if !wait_until(h, 50, |h| h.rd(base + reg::SD_CTL, 1) & 1 == 1) { return Err("o fluxo de saida nao entrou em reset (SRST)".into()); }
    h.wr(base + reg::SD_CTL, 1, 0);
    if !wait_until(h, 50, |h| h.rd(base + reg::SD_CTL, 1) & 1 == 0) { return Err("o fluxo de saida nao saiu do reset (SRST)".into()); }
    let phys = h.dma_phys();
    let chunk = (AUDIO_LEN / BDL_ENTRIES) as u32;
    for i in 0..BDL_ENTRIES {
        let a = phys + (AUDIO_OFF + i * chunk as usize) as u64;
        let o = BDL_OFF + i * 16;
        h.dma_wr32(o, a as u32);
        h.dma_wr32(o + 4, (a >> 32) as u32);
        h.dma_wr32(o + 8, chunk);
        h.dma_wr32(o + 12, 0); // sem interrupcao (IOC): consultamos LPIB
    }
    for o in (0..AUDIO_LEN).step_by(4) { h.dma_wr32(AUDIO_OFF + o, 0); }
    h.wr(base + reg::SD_STS, 1, 0x1C);
    h.wr(base + reg::SD_TAG, 1, STREAM_TAG << 4);
    h.wr(base + reg::SD_CBL, 4, AUDIO_LEN as u32);
    h.wr(base + reg::SD_LVI, 2, (BDL_ENTRIES - 1) as u32);
    h.wr(base + reg::SD_FMT, 2, FMT_48K_16_STEREO);
    let b = phys + BDL_OFF as u64;
    h.wr(base + reg::SD_BDPL, 4, b as u32);
    h.wr(base + reg::SD_BDPU, 4, (b >> 32) as u32);
    Ok(())
}

pub fn stream_run(h: &mut dyn Hw, sd: usize, on: bool) -> bool {
    let base = reg::sd(sd);
    h.wr(base + reg::SD_STS, 1, 0x1C);
    h.wr(base + reg::SD_CTL, 1, if on { 2 } else { 0 });
    wait_until(h, 50, |h| (h.rd(base + reg::SD_CTL, 1) & 2 != 0) == on)
}

pub fn lpib(h: &mut dyn Hw, sd: usize) -> u32 { h.rd(reg::sd(sd) + reg::SD_LPIB, 4) }
