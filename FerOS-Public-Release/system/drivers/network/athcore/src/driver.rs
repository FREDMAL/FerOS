//! O driver Wi-Fi do QCA6174 inteiro, sobre `Hw` (BAR0 + uma arena de DMA): sobe o chip (`boot`), carrega o firmware (`fwload`),
//! liga HTC/WMI/HTT, varre redes, associa (aberta ou WPA2-Pessoal) e move quadros Ethernet. Sequencia traduzida de
//! `ath10k_core_start` + `ath10k_start` + o caminho de associacao do mac80211/`ath10k_bss_assoc`/`ath10k_set_key`.
//!
//! Modelo de execucao: `start()` e bloqueante (alguns segundos: firmware de 680 KB pelo BMI). Depois disso NADA bloqueia: quem usa
//! chama `poll()` com frequencia (o `net-svc` faz isso no laco dele) e le `take_notice()`, `rx_frames` e `results()`.
//! Sem interrupcoes: tudo por sondagem dos aneis (as interrupcoes do chip ficam desligadas desde `boot::irq_disable`).
//!
//! Memoria (toda na arena, fisicamente contigua e abaixo de 4 GiB): aneis/buffers dos copy engines | anel de recepcao HTT e
//! seus buffers | vagas de envio HTT | blocos que o firmware pedir no SERVICE_READY.
use crate::fwload::{self, CardIds};
use crate::htc::{self, Htc};
use crate::htt::{self, RxRing, T2h};
use crate::hw::*;
use crate::ieee80211::{self as w, Bss, Security};
use crate::pipe::Ce;
use crate::wmi::{self, Event, MemChunk};
use crate::wmi_ids::*;
use crate::wpa::{self, Supplicant};
use crate::{boot, bmi, crypto};
use alloc::collections::VecDeque;
use alloc::{format, string::String, vec::Vec};

pub const VDEV: u32 = 0;
pub const SCAN_ID: u32 = 0;
pub const RX_RING_SIZE: u32 = 128;
pub const TX_SLOTS: usize = 32;
const TX_SLOT_SIZE: usize = 2048;
/// Onde o quadro comeca dentro da vaga (antes dele: o descritor de fragmentos).
const TX_FRAME_OFF: usize = 64;
const STEP_TIMEOUT_MS: u64 = 3000;
const AUTH_TIMEOUT_MS: u64 = 600;
const HANDSHAKE_TIMEOUT_MS: u64 = 8000;
const SCAN_TIMEOUT_MS: u64 = 25_000;
/// Monitor de conexao: depois de uma perda de beacons ou de um "kickout" do firmware, pergunta ao AP (probe request
/// dirigido) ate `PROBE_TRIES` vezes, uma por `PROBE_GAP_MS`, antes de dar a conexao por perdida. Antes da C3.105 uma
/// unica perda de beacons (sinal fraco por um instante, interferencia, o AP ocupado) derrubava o Wi-Fi na hora.
const PROBE_TRIES: u8 = 4;
const PROBE_GAP_MS: u64 = 1200;
/// Motivo do evento ROAM: perda de beacons (`WMI_ROAM_REASON_BEACON_MISS`).
const ROAM_REASON_BMISS: u32 = 1;
/// Potencia maxima por canal em meio-dBm (20 dBm; o firmware ainda aplica o limite da calibracao da placa).
const MAX_POWER_HALF_DBM: u8 = 40;

/// Canais anunciados ao firmware (`ath10k_update_channel_list`): 2,4 GHz 1-13 e 5 GHz UNII-1/2/2e/3 (Brasil/mundo);
/// DFS (52-144) so passivo, como o ath10k faz com canais de radar.
pub const CHANNELS: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 36, 40, 44, 48, 52, 56, 60, 64, 100, 104, 108, 112, 116, 120, 124, 128, 132, 136, 140, 144, 149, 153, 157, 161, 165];

pub fn channel_list() -> Vec<wmi::Channel> {
    CHANNELS.iter().map(|&c| {
        let freq = w::freq_of_channel(c);
        let radar = (52..=144).contains(&c);
        wmi::Channel { freq, mode: if freq < 3000 { wmi::MODE_11G } else { wmi::MODE_11A }, passive: radar, radar, max_power: MAX_POWER_HALF_DBM, reg_power: MAX_POWER_HALF_DBM }
    }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    ScanDone(usize),
    /// Associado e com as chaves instaladas: pode comecar o DHCP.
    Connected { ssid: String, bssid: [u8; 6] },
    Disconnected(String),
    /// Falha ao conectar (senha errada, AP recusou, tempo esgotado...).
    ConnectFailed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step { VdevStart, PeerMap, Auth, Assoc, Handshake, Keys, Up }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State { Off, Ready, Connecting(Step), Connected }

/// Eventos WMI guardados para as esperas da subida (o resto e tratado na hora).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Waited { ServiceReady(wmi::ServiceReady), Ready([u8; 6], u32), VdevStart(u32), VdevStopped, Echo(u32) }

struct Conn {
    bss: Bss,
    sup: Option<Supplicant>,
    deadline: u64,
    tries: u32,
    aid: u16,
    /// Acoes do suplicante esperando o envio da mensagem 4 sair (msdu id).
    /// msdu id do ultimo EAPOL enviado (para registrar se o AP confirmou).
    eapol_tx: Option<u16>,
    eapol_rx: u32,
    ptk_installed: bool,
    vdev_started: bool,
    peer_created: bool,
    vdev_up: bool,
    /// Monitor de conexao em andamento: (motivo, quando mandar a proxima pergunta, perguntas ja feitas).
    probe: Option<(String, u64, u8)>,
}

pub struct Driver<H: Hw> {
    pub hw: H,
    ce: Ce,
    htc: Htc,
    eid_htt: u8,
    eid_wmi: u8,
    pub ids: CardIds,
    pub chip_id: u32,
    pub mac: [u8; 6],
    pub svc: wmi::ServiceReady,
    pub htt_version: (u8, u8),
    pub state: State,
    rx: RxRing,
    in_ord: bool,
    tx_off: usize,
    tx_free: Vec<u16>,
    host_mem_off: usize,
    ctrl: VecDeque<Vec<u8>>,
    waited: VecDeque<Waited>,
    wmi_queue: VecDeque<Vec<u8>>,
    peers_mapped: Vec<[u8; 6]>,
    scanning: Option<u64>,
    results: Vec<Bss>,
    conn: Option<Conn>,
    notices: VecDeque<Notice>,
    /// Quadros Ethernet recebidos, para a pilha TCP/IP.
    pub rx_frames: VecDeque<Vec<u8>>,
    pub stats: Stats,
    /// C25: economia de energia da estação depois de conectar (o rádio dorme entre beacons; o AP guarda os pacotes).
    /// Ligada por padrão, como no Linux; o `net-svc` desliga se existir `/downloads/sem-economia-wifi.txt`.
    pub power_save: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats { pub rx_frames: u32, pub rx_dropped: u32, pub tx_frames: u32, pub tx_noack: u32, pub tx_full: u32, pub rx_ind: u32, pub rx_in_ord: u32, pub rx_eapol: u32,
    /// Perdas de beacon / kickouts em que o AP respondeu (a conexao ficou) e renovacoes de chave feitas.
    pub probes_saved: u32, pub rekeys: u32 }

fn ms(m: &[u8; 6]) -> String { format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5]) }

impl<H: Hw> Driver<H> {
    /// Divide a arena. Falha se ela for pequena demais para os aneis + RX + TX (os blocos do firmware sao vistos so no SERVICE_READY).
    pub fn new(hw: H, ids: CardIds) -> Result<Driver<H>, String> {
        let ce = Ce::layout(hw.dma_len()).map_err(|_| String::from("arena de DMA pequena demais para os copy engines"))?;
        let mut off = (ce.used + 4095) & !4095;
        let ring_off = off;
        let idx_off = off + RX_RING_SIZE as usize * 4;
        off = (off + RxRing::bytes_needed(RX_RING_SIZE) + 4095) & !4095;
        let rx = RxRing::new(RX_RING_SIZE, ring_off, idx_off, off);
        off += rx.nbufs * htt::RX_BUF_SIZE;
        let tx_off = (off + 4095) & !4095;
        off = tx_off + TX_SLOTS * TX_SLOT_SIZE;
        let host_mem_off = (off + 4095) & !4095;
        if host_mem_off > hw.dma_len() { return Err(format!("arena de DMA pequena: precisa de pelo menos {} KiB", host_mem_off / 1024)); }
        if (hw.dma_phys() as u64) + hw.dma_len() as u64 > 0x1_0000_0000 { return Err("a arena de DMA passa de 4 GiB (o QCA6174 so enxerga 32 bits)".into()); }
        Ok(Driver {
            hw, ce, htc: Htc::new(), eid_htt: 0, eid_wmi: 0, ids, chip_id: 0, mac: [0; 6], svc: Default::default(), htt_version: (0, 0), state: State::Off,
            rx, in_ord: false, tx_off, tx_free: (0..TX_SLOTS as u16).rev().collect(), host_mem_off, ctrl: VecDeque::new(), waited: VecDeque::new(),
            wmi_queue: VecDeque::new(), peers_mapped: Vec::new(), scanning: None, results: Vec::new(), conn: None, notices: VecDeque::new(),
            rx_frames: VecDeque::new(), stats: Stats::default(), power_save: true,
        })
    }

    fn log(&mut self, m: &str) { self.hw.log(m); }
    pub fn take_notice(&mut self) -> Option<Notice> { self.notices.pop_front() }
    pub fn results(&self) -> &[Bss] { &self.results }
    pub fn scanning(&self) -> bool { self.scanning.is_some() }
    pub fn link_up(&self) -> bool { self.state == State::Connected }
    pub fn connected_bss(&self) -> Option<&Bss> { self.conn.as_ref().map(|c| &c.bss) }

    // ───────────── transporte ─────────────

    fn send_ctrl(&mut self, payload: &[u8]) -> Result<(), String> {
        let f = self.htc.frame(0, payload).map_err(|e| format!("HTC: {:?}", e))?;
        self.ce.send(&mut self.hw, 0, &f, 0).map_err(|e| format!("CE0: {:?}", e))
    }

    /// Envia (ou enfileira, se faltam creditos) um comando WMI.
    fn wmi(&mut self, cmd_id: u32, body: Vec<u8>) {
        self.wmi_queue.push_back(wmi::frame(cmd_id, &body));
        self.flush_wmi();
    }
    fn flush_wmi(&mut self) {
        while let Some(m) = self.wmi_queue.front() {
            if !self.htc.can_send(self.eid_wmi, m.len()) { break; }
            let m = self.wmi_queue.pop_front().unwrap();
            let pipe = ul_pipe(SVC_WMI_CONTROL).unwrap_or(3);
            let Ok(f) = self.htc.frame(self.eid_wmi, &m) else { break };
            if self.ce.send(&mut self.hw, pipe, &f, 0).is_err() {
                // anel cheio: devolve os creditos debitados e tenta no proximo poll
                let back = self.htc.credits_for(htc::HDR + m.len());
                if let Some(Some(ep)) = self.htc.eps.get_mut(self.eid_wmi as usize) { ep.credits += back; }
                self.wmi_queue.push_front(m);
                break;
            }
        }
    }

    fn send_htt(&mut self, payload: &[u8]) -> Result<(), String> {
        let f = self.htc.frame(self.eid_htt, payload).map_err(|e| format!("HTC: {:?}", e))?;
        let pipe = ul_pipe(SVC_HTT_DATA_MSG).unwrap_or(4);
        self.ce.send(&mut self.hw, pipe, &f, 0).map_err(|e| format!("CE{}: {:?}", pipe, e))
    }

    /// Recolhe envios terminados, mensagens recebidas (CE1: controle HTC + HTT; CE2: WMI) e despacha.
    fn pump(&mut self) {
        for ce in [0usize, 3, 4] { while let Ok(true) = self.ce.completed_send(&mut self.hw, ce) {} }
        for ce in [1usize, 2] {
            for _ in 0..64 {
                let Ok(Some((n, addr))) = self.ce.completed_recv(&mut self.hw, ce) else { break };
                let phys = self.hw.dma_phys();
                let Some(off) = self.ce.arena_off(phys, addr) else { break };
                let mut buf = alloc::vec![0u8; n as usize];
                self.hw.dma_read(off, &mut buf);
                let _ = self.ce.post_rx(&mut self.hw, ce);
                let Some((eid, body)) = self.htc.on_rx(&buf) else { continue };
                let body = body.to_vec();
                if eid == 0 { self.ctrl.push_back(body); }
                else if eid == self.eid_htt && self.eid_htt != 0 { self.on_htt(&body); }
                else if eid == self.eid_wmi && self.eid_wmi != 0 { self.on_wmi(&body); }
            }
        }
        self.flush_wmi();
    }

    fn wait(&mut self, timeout_ms: u64, mut done: impl FnMut(&mut Self) -> bool) -> bool {
        let t0 = self.hw.now_ms();
        loop {
            self.pump();
            if done(self) { return true; }
            if self.hw.now_ms().saturating_sub(t0) > timeout_ms { return false; }
            self.hw.sleep_ms(1);
        }
    }
    fn wait_ctrl(&mut self, timeout_ms: u64) -> Option<Vec<u8>> {
        if self.wait(timeout_ms, |d| !d.ctrl.is_empty()) { self.ctrl.pop_front() } else { None }
    }
    fn take_waited(&mut self, mut f: impl FnMut(&Waited) -> bool) -> Option<Waited> {
        let i = self.waited.iter().position(|e| f(e))?;
        self.waited.remove(i)
    }
    fn wait_event(&mut self, timeout_ms: u64, mut f: impl FnMut(&Waited) -> bool) -> Option<Waited> {
        let mut got = None;
        self.wait(timeout_ms, |d| { got = d.take_waited(&mut f); got.is_some() });
        got
    }

    // ───────────── subida ─────────────

    /// Sobe tudo: chip, firmware, HTC, WMI, HTT, vdev de estacao. Bloqueia por alguns segundos. Em erro, desliga o chip.
    pub fn start(&mut self) -> Result<(), String> {
        let r = self.start_inner();
        if let Err(e) = &r { let m = format!("subida falhou: {}", e); self.log(&m); self.stop(); }
        r
    }

    fn start_inner(&mut self) -> Result<(), String> {
        self.log("QCA6174: subindo o chip (cold + warm reset como o ath10k)");
        self.chip_id = boot::power_up(&mut self.hw, &mut self.ce).map_err(|e| format!("subida do chip: {:?}", e))?;
        self.log("ROM pronta; carregando o firmware pelo BMI");
        fwload::load(&mut self.hw, &mut self.ce, self.ids).map_err(|e| format!("carga do firmware: {:?}", e))?;
        self.htc = Htc::new();
        bmi::done(&mut self.hw, &mut self.ce).map_err(|e| format!("BMI_DONE: {:?}", e))?;
        self.log("BMI_DONE: o firmware esta rodando; esperando o HTC READY");
        // `ath10k_pci_hif_start` -> `ath10k_pci_rx_post`
        for ce in [1usize, 2] { let _ = self.ce.fill_rx(&mut self.hw, ce); }
        let ready = self.wait_ctrl(3000).ok_or("o firmware nao mandou HTC READY")?;
        let r = self.htc.on_ready(&ready).map_err(|e| format!("HTC READY invalido: {:?}", e))?;
        self.log(&format!("HTC READY: {} creditos de {} bytes, {} endpoints", r.credit_count, r.credit_size, r.max_endpoints));
        for svc in [SVC_HTT_DATA_MSG, SVC_WMI_CONTROL] {
            let req = self.htc.connect_request(svc);
            self.send_ctrl(&req)?;
            let resp = self.wait_ctrl(1000).ok_or_else(|| format!("sem resposta ao CONNECT_SERVICE {:#x}", svc))?;
            let c = self.htc.on_connect_response(&resp).map_err(|e| format!("CONNECT_SERVICE {:#x}: {:?}", svc, e))?;
            if svc == SVC_HTT_DATA_MSG { self.eid_htt = c.eid; } else { self.eid_wmi = c.eid; }
            self.log(&format!("servico {:#06x} -> endpoint {} (mensagem maxima {})", svc, c.eid, c.max_msg));
        }
        self.send_ctrl(&Htc::setup_complete())?;
        // WMI: SERVICE_READY -> INIT (com a memoria pedida) -> READY
        let Some(Waited::ServiceReady(svc)) = self.wait_event(5000, |e| matches!(e, Waited::ServiceReady(_))) else { return Err("sem WMI SERVICE_READY".into()) };
        self.log(&format!("SERVICE_READY: firmware {:#x}, {} cadeias, ht_cap {:#x}, eeprom_rd {:#x}, {} pedidos de memoria", svc.fw_build, svc.num_rf_chains, svc.ht_cap_info, svc.eeprom_rd, svc.mem_reqs.len()));
        let mut chunks = Vec::new();
        let mut off = self.host_mem_off;
        for r in &svc.mem_reqs {
            let n = r.bytes() as usize;
            if n == 0 { continue; }
            if off + n > self.hw.dma_len() { return Err(format!("o firmware pediu {} bytes de memoria (pedido {}) e a arena acabou", n, r.req_id)); }
            self.hw.dma_write(off, &alloc::vec![0u8; n]);
            chunks.push(MemChunk { req_id: r.req_id, paddr: self.hw.dma_phys() + off as u32, len: n as u32 });
            off = (off + n + 4095) & !4095;
        }
        self.in_ord = svc.has(WMI_TLV_SERVICE_RX_FULL_REORDER);
        let init = wmi::init(&chunks, self.in_ord);
        self.svc = svc;
        self.wmi(WMI_TLV_INIT_CMDID, init);
        let Some(Waited::Ready(mac, status)) = self.wait_event(5000, |e| matches!(e, Waited::Ready(..))) else { return Err("sem WMI READY".into()) };
        if status != 0 { return Err(format!("WMI READY com status {}", status)); }
        self.mac = mac;
        self.log(&format!("WMI READY: MAC {}, recepcao {}", ms(&mac), if self.in_ord { "em ordem (full reorder)" } else { "por anel" }));
        // `ath10k_core_reset_rx_filter` (hw_filter_reset_required no QCA6174 hw3.2): cria e apaga um vdev + barreira
        self.wmi(WMI_TLV_VDEV_CREATE_CMDID, wmi::vdev_create(VDEV, wmi::VDEV_TYPE_STA, &mac));
        self.wmi(WMI_TLV_VDEV_DELETE_CMDID, wmi::vdev_delete(VDEV));
        self.barrier(0x5A5A)?;
        // HTT: versao, anel de recepcao
        self.send_htt(&htt::version_req())?;
        if !self.wait(3000, |d| d.htt_version.0 != 0) { return Err("sem HTT VERSION_CONF".into()); }
        let v = self.htt_version;
        self.log(&format!("HTT {}.{}", v.0, v.1));
        if v.0 < 3 { return Err(format!("HTT {}.{} nao suportado (o gerenciamento precisa de TX_FRM, HTT >= 3)", v.0, v.1)); }
        // `ath10k_htt_rx_ring_refill` vem ANTES do `ath10k_htt_setup`: o RX_RING_CFG leva o `alloc_idx` ja com o anel cheio
        self.refill_rx();
        let fw_idx = dma_u32(&mut self.hw, self.rx.idx_off);
        let base = self.hw.dma_phys();
        let cfg = htt::rx_ring_cfg(base + self.rx.idx_off as u32, base + self.rx.ring_off as u32, RX_RING_SIZE as u16, fw_idx as u16);
        self.send_htt(&cfg)?;
        // `ath10k_start` (o necessario para estacao) + `ath10k_add_interface`
        self.wmi(WMI_TLV_SCAN_CHAN_LIST_CMDID, wmi::scan_chan_list(&channel_list()));
        self.wmi(WMI_TLV_VDEV_CREATE_CMDID, wmi::vdev_create(VDEV, wmi::VDEV_TYPE_STA, &mac));
        self.wmi(WMI_TLV_STA_POWERSAVE_PARAM_CMDID, wmi::sta_ps_param(VDEV, wmi::STA_PS_PARAM_RX_WAKE_POLICY, wmi::STA_PS_RX_WAKE_POLICY_WAKE));
        self.barrier(0xA5A5)?;
        self.state = State::Ready;
        self.log("Wi-Fi pronto");
        Ok(())
    }

    fn barrier(&mut self, v: u32) -> Result<(), String> {
        self.wmi(WMI_TLV_ECHO_CMDID, wmi::echo(v));
        match self.wait_event(3000, |e| *e == Waited::Echo(v)) { Some(_) => Ok(()), None => Err("o firmware nao respondeu ao ECHO".into()) }
    }

    /// Para tudo e deixa o chip em reset (sem DMA pendente). O chamador desliga o bus-master depois.
    pub fn stop(&mut self) {
        boot::power_down(&mut self.hw);
        self.state = State::Off;
        self.conn = None;
        self.scanning = None;
    }

    // ───────────── HTT ─────────────

    fn refill_rx(&mut self) {
        let idx = dma_u32(&mut self.hw, self.rx.idx_off);
        let base = self.hw.dma_phys();
        let writes = self.rx.refill(base, idx);
        let n = writes.len();
        for (i, (off, b)) in writes.into_iter().enumerate() {
            if i + 1 == n { core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst); }
            self.hw.dma_write(off, &b);
        }
    }

    fn on_htt(&mut self, m: &[u8]) {
        let Some(t) = htt::decode(m) else { return };
        match t {
            T2h::Version { major, minor } => self.htt_version = (major, minor),
            T2h::RxInd { mpdus } => {
                if self.stats.rx_ind == 0 { let m = format!("primeira recepcao de dados: RX_IND (anel), {} MPDU", mpdus); self.log(&m); }
                self.stats.rx_ind += 1;
                for _ in 0..mpdus { if !self.rx_mpdu() { break; } }
                self.refill_rx();
            }
            T2h::RxInOrd { offload, msdus } => {
                if self.stats.rx_in_ord == 0 { let m = format!("primeira recepcao de dados: RX_IN_ORD (em ordem), {} MSDU, offload {}", msdus.len(), offload); self.log(&m); }
                self.stats.rx_in_ord += 1;
                let base = self.hw.dma_phys();
                for (paddr, len) in msdus {
                    let Some(b) = self.rx.pop_paddr(base, paddr) else { self.stats.rx_dropped += 1; continue };
                    let off = self.rx.buf_off(b);
                    let skip = if offload { 7 } else { htt::RX_DESC_SIZE }; // `struct htt_rx_offload_msdu` = 7 bytes
                    let mut desc = [0u8; htt::RX_DESC_SIZE];
                    if !offload { self.hw.dma_read(off, &mut desc); }
                    let n = (len as usize).min(htt::RX_BUF_SIZE - skip);
                    let mut f = alloc::vec![0u8; n];
                    self.hw.dma_read(off + skip, &mut f);
                    self.rx.release(b);
                    if !offload && htt::rx_bad(&htt::rx_desc(&desc)) { self.stats.rx_dropped += 1; continue; }
                    self.rx_nwifi(&f);
                }
                self.refill_rx();
            }
            T2h::TxCompl { status, ids } => {
                if status == htt::TX_STATUS_OK { self.heard("o AP confirmou um envio (ACK)"); }
                for id in ids {
                    if status == htt::TX_STATUS_NO_ACK { self.stats.tx_noack += 1; }
                    if self.conn.as_ref().is_some_and(|c| c.eapol_tx == Some(id)) {
                        let st = match status { htt::TX_STATUS_OK => "confirmado pelo AP (ACK)", htt::TX_STATUS_NO_ACK => "SEM ACK do AP", htt::TX_STATUS_DISCARD => "DESCARTADO pelo firmware", _ => "status desconhecido" };
                        let m = format!("EAPOL enviado (msdu {}): {}", id, st);
                        self.log(&m);
                        if let Some(c) = self.conn.as_mut() { c.eapol_tx = None; }
                    }
                    if (id as usize) < TX_SLOTS && !self.tx_free.contains(&id) { self.tx_free.push(id); }
                }
            }
            T2h::MgmtTxCompl { status, .. } => if status == 0 { self.heard("o AP confirmou a pergunta (ACK)"); },
            T2h::PeerMap { mac, .. } => if !self.peers_mapped.contains(&mac) { self.peers_mapped.push(mac); },
            T2h::PeerUnmap { .. } => {}
            T2h::Other(_) => {}
        }
    }

    /// Uma MPDU do anel (`ath10k_htt_rx_amsdu_pop`): cada MSDU ate a ultima.
    fn rx_mpdu(&mut self) -> bool {
        loop {
            let Some(b) = self.rx.pop() else { return false };
            let off = self.rx.buf_off(b);
            let mut desc = [0u8; htt::RX_DESC_SIZE];
            self.hw.dma_read(off, &mut desc);
            let d = htt::rx_desc(&desc);
            let n = d.msdu_len.min(htt::RX_BUF_SIZE - htt::RX_DESC_SIZE);
            let mut f = alloc::vec![0u8; n];
            self.hw.dma_read(off + htt::RX_DESC_SIZE, &mut f);
            self.rx.release(b);
            // buffers encadeados (quadro maior que um buffer): descarta, como um A-MSDU gigante que nao usamos
            for _ in 0..d.chained { if let Some(x) = self.rx.pop() { self.rx.release(x); } }
            if d.chained != 0 || htt::rx_bad(&d) { self.stats.rx_dropped += 1; } else { self.rx_nwifi(&f); }
            if d.last_msdu || d.attention & htt::RX_ATTN_MSDU_DONE == 0 { return true; }
        }
    }

    fn rx_nwifi(&mut self, f: &[u8]) {
        let Some(eth) = w::nwifi_to_eth(f) else { self.stats.rx_dropped += 1; return };
        let ty = u16::from_be_bytes([eth[12], eth[13]]);
        if ty == w::ETH_P_EAPOL { self.rx_eapol(&eth[14..]); return; }
        if self.state != State::Connected || eth[..6] != self.mac && eth[0] & 1 == 0 { self.stats.rx_dropped += 1; return; }
        self.stats.rx_frames += 1;
        self.heard("chegaram dados do AP");
        if self.rx_frames.len() < 128 { self.rx_frames.push_back(eth); }
    }

    /// Poe um quadro numa vaga de envio e manda `TX_FRM`. Devolve o msdu id.
    fn tx_raw(&mut self, frame: &[u8], mode: u32, tid: u16, no_encrypt: bool) -> Option<u16> {
        if frame.len() > TX_SLOT_SIZE - TX_FRAME_OFF { return None; }
        let Some(id) = self.tx_free.pop() else { self.stats.tx_full += 1; return None };
        let slot = self.tx_off + id as usize * TX_SLOT_SIZE;
        let phys = self.hw.dma_phys();
        let frame_paddr = phys + (slot + TX_FRAME_OFF) as u32;
        self.hw.dma_write(slot + TX_FRAME_OFF, frame);
        self.hw.dma_write(slot, &htt::frag_desc(frame_paddr, frame.len() as u32));
        let frags = if mode == htt::TXRX_MGMT { frame_paddr } else { phys + slot as u32 };
        let msg = htt::tx_frm(&htt::TxFrm { eid: self.eid_htt, mode, vdev: VDEV as u8, tid, msdu_id: id, frags_paddr: frags, no_encrypt, frame });
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        let pipe = ul_pipe(SVC_HTT_DATA_MSG).unwrap_or(4);
        if self.ce.send(&mut self.hw, pipe, &msg, 0).is_err() {
            while let Ok(true) = self.ce.completed_send(&mut self.hw, pipe) {}
            if self.ce.send(&mut self.hw, pipe, &msg, 0).is_err() { self.tx_free.push(id); self.stats.tx_full += 1; return None; }
        }
        self.stats.tx_frames += 1;
        Some(id)
    }

    fn tx_mgmt(&mut self, frame: &[u8]) -> bool { self.tx_raw(frame, htt::TXRX_MGMT, htt::EXT_TID_MGMT, true).is_some() }

    fn data_tid(&self) -> u16 { if self.conn.as_ref().is_some_and(|c| c.bss.wmm) { 0 } else { htt::EXT_TID_NON_QOS_MCAST_BCAST } }

    /// Envia um quadro Ethernet da pilha TCP/IP. `false` = sem enlace ou sem vaga (a pilha tenta de novo).
    pub fn tx_eth(&mut self, eth: &[u8]) -> bool {
        if self.state != State::Connected { return false; }
        let Some(bssid) = self.conn.as_ref().map(|c| c.bss.bssid) else { return false };
        let Some(f) = w::eth_to_nwifi(eth, &bssid) else { return false };
        let tid = self.data_tid();
        self.tx_raw(&f, htt::TXRX_NATIVE_WIFI, tid, false).is_some()
    }
    pub fn tx_ready(&self) -> bool { self.state == State::Connected && !self.tx_free.is_empty() }

    // ───────────── WMI ─────────────

    fn on_wmi(&mut self, m: &[u8]) {
        let ev = match wmi::decode(m) { Ok(e) => e, Err(e) => { let s = format!("evento WMI invalido: {:?}", e); self.log(&s); return; } };
        match ev {
            Event::ServiceReady(s) => self.waited.push_back(Waited::ServiceReady(s)),
            Event::Ready { mac, status } => self.waited.push_back(Waited::Ready(mac, status)),
            Event::Echo { value } => self.waited.push_back(Waited::Echo(value)),
            Event::VdevStart { vdev, status } => { if vdev == VDEV { self.waited.push_back(Waited::VdevStart(status)); } }
            Event::VdevStopped { .. } => self.waited.push_back(Waited::VdevStopped),
            Event::Scan { kind, reason, .. } => {
                if kind & (wmi::SCAN_EVENT_COMPLETED | wmi::SCAN_EVENT_START_FAILED) != 0 && self.scanning.is_some() {
                    self.scanning = None;
                    self.results.sort_by(|a, b| b.rssi.cmp(&a.rssi));
                    let s = format!("varredura terminada (motivo {}): {} redes", reason, self.results.len());
                    self.log(&s);
                    self.notices.push_back(Notice::ScanDone(self.results.len()));
                }
            }
            Event::MgmtRx { channel, snr, status, frame } => { if status == 0 { let f = frame.to_vec(); self.on_mgmt(&f, channel, wmi::rssi_dbm(snr)); } }
            Event::PeerKickout { mac } => { if self.conn.as_ref().is_some_and(|c| c.bss.bssid == mac) { self.check_ap("o firmware perdeu o AP (kickout)"); } }
            Event::Roam { reason, .. } => { if reason == ROAM_REASON_BMISS && self.state == State::Connected { self.check_ap("sinal perdido (beacons ausentes)"); } }
            Event::Other(id) => {
                if matches!(self.state, State::Connecting(_)) {
                    let m = format!("evento WMI {:#x} durante a conexao", id);
                    self.log(&m);
                }
            }
        }
    }

    fn on_mgmt(&mut self, f: &[u8], channel: u32, rssi: i32) {
        let t = w::stype(f);
        if t == w::FC_MGMT_BEACON || t == w::FC_MGMT_PROBE_RESP {
            if self.scanning.is_some() {
                if let Some(b) = w::parse_bss(f, channel, rssi) {
                    if b.ssid.iter().all(|c| *c == 0) { return; } // rede oculta
                    match self.results.iter_mut().find(|x| x.bssid == b.bssid) {
                        Some(x) => if b.rssi > x.rssi || t == w::FC_MGMT_PROBE_RESP { *x = b; },
                        None => if self.results.len() < 64 { self.results.push(b); },
                    }
                }
            }
            return;
        }
        let Some(c) = self.conn.as_ref() else { return };
        if w::addr2(f) != c.bss.bssid { return; }
        if t == w::FC_MGMT_PROBE_RESP || t == w::FC_MGMT_BEACON { self.heard("o AP respondeu a pergunta"); return; }
        match t {
            w::FC_MGMT_AUTH => if self.state == State::Connecting(Step::Auth) {
                if let Some((alg, seq, status)) = w::parse_auth(f) {
                    if alg == 0 && seq == 2 {
                        if status != 0 { return self.fail(format!("o AP recusou a autenticacao (status {})", status)); }
                        self.goto_assoc();
                    }
                }
            },
            w::FC_MGMT_ASSOC_RESP | w::FC_MGMT_REASSOC_RESP => if self.state == State::Connecting(Step::Assoc) {
                if let Some(r) = w::parse_assoc_resp(f) {
                    if r.status != 0 { return self.fail(format!("o AP recusou a associacao (status {})", r.status)); }
                    self.associated(r);
                }
            },
            w::FC_MGMT_DEAUTH | w::FC_MGMT_DISASSOC => {
                let reason = w::parse_deauth(f).unwrap_or(0);
                if matches!(self.state, State::Connecting(_)) {
                    let got = self.conn.as_ref().map_or(0, |c| c.eapol_rx);
                    let s = format!("deauth do AP motivo {} (EAPOL recebidos: {}, RX_IND {}, RX_IN_ORD {}, descartados {})", reason, got, self.stats.rx_ind, self.stats.rx_in_ord, self.stats.rx_dropped);
                    self.log(&s);
                    let msg = if reason == 15 && got == 0 { "AP desistiu (motivo 15): a mensagem 1 nao chegou".into() } else if reason == 15 || reason == 2 { format!("o AP desconectou durante o handshake (motivo {}): senha errada?", reason) } else { format!("o AP desconectou (motivo {})", reason) };
                    self.fail(msg);
                } else if self.state == State::Connected { self.lost(&format!("o AP desconectou (motivo {})", reason)); }
            }
            _ => {}
        }
    }

    // ───────────── varredura ─────────────

    pub fn scan(&mut self) -> Result<(), String> {
        if self.state == State::Off { return Err("Wi-Fi desligado".into()); }
        if matches!(self.state, State::Connecting(_)) { return Err("conectando; tente de novo em instantes".into()); }
        if self.scanning.is_some() { return Ok(()); }
        self.results.clear();
        let freqs: Vec<u16> = CHANNELS.iter().map(|c| w::freq_of_channel(*c)).collect();
        self.wmi(WMI_TLV_START_SCAN_CMDID, wmi::start_scan(VDEV, SCAN_ID, &freqs, Some(b""), &w::probe_ies()));
        self.scanning = Some(self.hw.now_ms());
        self.log("varredura iniciada");
        Ok(())
    }

    // ───────────── associacao ─────────────

    /// Conecta a `ssid` (a rede de sinal mais forte com esse nome na ultima varredura). `pass` vazio = rede aberta.
    pub fn connect(&mut self, ssid: &[u8], pass: &[u8]) -> Result<(), String> {
        if self.state == State::Off { return Err("Wi-Fi desligado".into()); }
        if self.conn.is_some() { self.disconnect(); }
        let bss = self.results.iter().filter(|b| b.ssid == ssid).max_by_key(|b| b.rssi).cloned()
            .ok_or_else(|| format!("rede \"{}\" nao achada na ultima varredura", String::from_utf8_lossy(ssid)))?;
        let sup = match bss.security {
            Security::Open => None,
            Security::Wpa2Psk { group_tkip } => {
                if pass.len() < 8 || pass.len() > 63 { return Err("a senha WPA2 tem de 8 a 63 caracteres".into()); }
                let ie = w::our_rsn_ie(if group_tkip { w::SUITE_TKIP } else { w::SUITE_CCMP });
                let pmk = crypto::wpa_psk(pass, &bss.ssid);
                Some(Supplicant::new(pmk, bss.bssid, self.mac, ie))
            }
            Security::Unsupported(why) => return Err(format!("seguranca nao suportada: {}", why)),
        };
        if self.scanning.is_some() { self.wmi(WMI_TLV_STOP_SCAN_CMDID, wmi::stop_scan(VDEV, SCAN_ID)); self.scanning = None; }
        let s = format!("conectando a \"{}\" ({}, canal {}, {} dBm, {})", bss.ssid_text(), ms(&bss.bssid), bss.channel, bss.rssi, if bss.use_ht() { "HT20" } else { "legado" });
        self.log(&s);
        let mode = match (bss.freq < 3000, bss.use_ht()) { (true, true) => wmi::MODE_11NG_HT20, (true, false) => wmi::MODE_11G, (false, true) => wmi::MODE_11NA_HT20, (false, false) => wmi::MODE_11A };
        let ch = wmi::Channel { freq: bss.freq, mode, passive: false, radar: false, max_power: MAX_POWER_HALF_DBM, reg_power: MAX_POWER_HALF_DBM };
        self.waited.retain(|e| !matches!(e, Waited::VdevStart(_)));
        self.wmi(WMI_TLV_VDEV_START_REQUEST_CMDID, wmi::vdev_start(VDEV, bss.beacon_int.max(1) as u32, 1, &ch));
        let now = self.hw.now_ms();
        self.conn = Some(Conn { bss, sup, deadline: now + STEP_TIMEOUT_MS, tries: 0, aid: 0, eapol_tx: None, eapol_rx: 0, ptk_installed: false, vdev_started: true, peer_created: false, vdev_up: false, probe: None });
        self.state = State::Connecting(Step::VdevStart);
        Ok(())
    }

    fn set_step(&mut self, s: Step, timeout: u64) {
        self.state = State::Connecting(s);
        let d = self.hw.now_ms() + timeout;
        if let Some(c) = self.conn.as_mut() { c.deadline = d; c.tries = 0; }
    }

    fn send_auth(&mut self) {
        let Some(c) = self.conn.as_mut() else { return };
        c.tries += 1;
        let f = w::auth_open(&c.bss.bssid, &self.mac);
        self.tx_mgmt(&f);
    }
    fn goto_assoc(&mut self) {
        self.set_step(Step::Assoc, AUTH_TIMEOUT_MS);
        self.send_assoc();
    }
    fn send_assoc(&mut self) {
        let Some(c) = self.conn.as_mut() else { return };
        c.tries += 1;
        let f = w::assoc_req(&c.bss, &self.mac);
        self.tx_mgmt(&f);
    }

    /// Resposta de associacao aceita: `ath10k_bss_assoc` (PEER_ASSOC, VDEV_UP, cutucao do power save).
    fn associated(&mut self, r: w::AssocResp) {
        let Some(c) = self.conn.as_mut() else { return };
        c.aid = r.aid;
        let bss = c.bss.clone();
        let mut a = wmi::PeerAssoc { addr: bss.bssid, vdev: VDEV, aid: r.aid as u32, flags: WMI_TLV_PEER_AUTH, caps: r.capability as u32, listen_intval: 1, nss: 1, ..Default::default() };
        if bss.security != Security::Open { a.flags |= WMI_TLV_PEER_NEED_PTK_4_WAY; }
        let wmm = bss.wmm && (r.wmm || bss.wmm);
        if wmm { a.flags |= WMI_TLV_PEER_QOS; }
        let rates = if r.rates.is_empty() { &bss.rates } else { &r.rates };
        a.legacy_rates = w::legacy_rates_for_peer(rates, bss.freq);
        let ht = if bss.use_ht() { r.ht.or(bss.ht) } else { None };
        a.phymode = match (bss.freq < 3000, ht.is_some()) { (true, true) => wmi::MODE_11NG_HT20, (true, false) => wmi::MODE_11G, (false, true) => wmi::MODE_11NA_HT20, (false, false) => wmi::MODE_11A };
        if let Some((cap, ampdu, mcs)) = ht {
            // `ath10k_peer_assoc_h_ht`, limitado as nossas 2 cadeias (MCS 0-15)
            a.flags |= WMI_TLV_PEER_HT;
            a.max_mpdu = (1u32 << (13 + (ampdu & 3) as u32)) - 1;
            a.mpdu_density = match (ampdu >> 2) & 7 { 0 => 0, 1..=3 => 1, 4 => 2, 5 => 4, 6 => 8, _ => 16 };
            a.ht_caps = cap as u32;
            a.rate_caps |= wmi::RC_HT_FLAG;
            if cap & 0x0020 != 0 { a.rate_caps |= wmi::RC_SGI_FLAG; }
            if cap & 0x0080 != 0 { a.rate_caps |= wmi::RC_TX_STBC_FLAG; }
            if cap & 0x0300 != 0 { a.rate_caps |= (((cap & 0x0300) >> 8) as u32) << wmi::RC_RX_STBC_FLAG_S; }
            if mcs[1] != 0 { a.rate_caps |= wmi::RC_DS_FLAG; }
            for i in 0..16u8 { if mcs[(i / 8) as usize] & (1 << (i % 8)) != 0 { a.ht_rates.push(i); } }
            if a.ht_rates.is_empty() { a.ht_rates = (0..8).collect(); }
            a.nss = if a.ht_rates.iter().any(|r| *r >= 8) { 2 } else { 1 };
        }
        self.wmi(WMI_TLV_PEER_ASSOC_CMDID, wmi::peer_assoc(&a));
        self.wmi(WMI_TLV_VDEV_UP_CMDID, wmi::vdev_up(VDEV, r.aid as u32, &bss.bssid));
        self.wmi(WMI_TLV_PEER_SET_PARAM_CMDID, wmi::peer_set_param(VDEV, &bss.bssid, WMI_TLV_PEER_DUMMY_VAR, 1));
        if let Some(c) = self.conn.as_mut() { c.vdev_up = true; }
        let s = format!("associado (AID {}, {} taxas legadas, {} MCS)", r.aid, a.legacy_rates.len(), a.ht_rates.len());
        self.log(&s);
        if bss.security == Security::Open { self.authorized(); } else { self.set_step(Step::Handshake, HANDSHAKE_TIMEOUT_MS); }
    }

    fn rx_eapol(&mut self, body: &[u8]) {
        self.stats.rx_eapol += 1;
        let info = wpa::parse(body).map(|m| (m.info, m.replay));
        let n = self.conn.as_mut().map(|c| { c.eapol_rx += 1; c.eapol_rx }).unwrap_or(0);
        let m = match info {
            Some((i, r)) => format!("EAPOL recebido #{} ({} bytes): key info {:#06x}, replay {} -> mensagem {}", n, body.len(), i, r,
                if i & wpa::KI_PAIRWISE == 0 { "de grupo" } else if i & wpa::KI_MIC == 0 { "1/4" } else { "3/4" }),
            None => format!("EAPOL recebido #{} ({} bytes) que nao e EAPOL-Key valido", n, body.len()),
        };
        self.log(&m);
        let mut seed = [0u8; 32];
        self.hw.fill_random(&mut seed);
        let Some(c) = self.conn.as_mut() else { return };
        let Some(sup) = c.sup.as_mut() else { return };
        let mut rng = |b: &mut [u8]| { for (i, x) in b.iter_mut().enumerate() { *x = seed[i % 32]; } };
        let actions = sup.rx(body, &mut rng);
        self.run_actions(actions);
    }

    fn send_eapol(&mut self, body: &[u8]) -> Option<u16> {
        let c = self.conn.as_ref()?;
        let mut eth = Vec::with_capacity(14 + body.len());
        eth.extend_from_slice(&c.bss.bssid);
        eth.extend_from_slice(&self.mac);
        eth.extend_from_slice(&w::ETH_P_EAPOL.to_be_bytes());
        eth.extend_from_slice(body);
        let f = w::eth_to_nwifi(&eth, &c.bss.bssid)?;
        // Com a PTK ja instalada TODO EAPOL sai cifrado (como o mac80211 faz): e o caso das renovacoes de chave com a
        // conexao no ar. Antes as mensagens de par saiam sempre sem cifra, e um AP que renova a PTK as descartava.
        let no_enc = !c.ptk_installed;
        // o mac80211 manda os quadros da porta de controle (EAPOL) com prioridade 7 (voz) quando ha QoS
        let tid = if c.bss.wmm { 7 } else { htt::EXT_TID_NON_QOS_MCAST_BCAST };
        let id = self.tx_raw(&f, htt::TXRX_NATIVE_WIFI, tid, no_enc);
        let info = wpa::parse(body).map(|m| m.info).unwrap_or(0);
        let m = match id { Some(i) => format!("EAPOL enviado: key info {:#06x}, {} bytes, msdu {}, {}", info, body.len(), i, if no_enc { "sem cifra" } else { "cifrado" }), None => "EAPOL NAO enviado: sem vaga de envio".into() };
        self.log(&m);
        if let (Some(i), Some(c)) = (id, self.conn.as_mut()) { c.eapol_tx = Some(i); }
        id
    }

    fn run_actions(&mut self, actions: Vec<wpa::Action>) {
        let mut it = actions.into_iter();
        while let Some(a) = it.next() {
            match a {
                // Ordem do wpa_supplicant no Linux: entrega a mensagem 4 (marcada "sem cifra" no TX_FRM) e instala as chaves
                // NA HORA, sem esperar a confirmacao do envio. Na C3.97.1 eu esperava a confirmacao: no Surface Go o firmware
                // nunca confirmou a mensagem 4 antes da chave entrar, o AP repetiu a 3/4 e desistiu (motivo 15).
                wpa::Action::Send(b) => { self.send_eapol(&b); }
                wpa::Action::InstallPtk(tk) => {
                    let Some(bssid) = self.conn.as_ref().map(|c| c.bss.bssid) else { return };
                    self.wmi(WMI_TLV_VDEV_INSTALL_KEY_CMDID, wmi::install_key(VDEV, &bssid, 0, wmi::KEY_PAIRWISE, wmi::CIPHER_AES_CCM, &tk));
                    if let Some(c) = self.conn.as_mut() { c.ptk_installed = true; }
                    self.log("chave de par (PTK, CCMP) instalada");
                }
                wpa::Action::InstallGtk { idx, key } => {
                    let Some(bssid) = self.conn.as_ref().map(|c| c.bss.bssid) else { return };
                    let cipher = if key.len() == 32 { 2 } else { wmi::CIPHER_AES_CCM }; // 2 = WMI_TLV_CIPHER_TKIP
                    let mut body = wmi::install_key(VDEV, &bssid, idx as u32, wmi::KEY_GROUP, cipher, &key);
                    if cipher == 2 { patch_mic_lens(&mut body); }
                    self.wmi(WMI_TLV_VDEV_INSTALL_KEY_CMDID, body);
                    let m = format!("chave de grupo (GTK indice {}, {}) instalada", idx, if cipher == 2 { "TKIP" } else { "CCMP" });
                    self.log(&m);
                }
                wpa::Action::Authorized => if self.state == State::Connected {
                    self.stats.rekeys += 1;
                    self.log("chaves renovadas com a conexao no ar");
                } else { self.authorized() },
                wpa::Action::Fail(why) => { self.fail(String::from(why)); return; }
            }
        }
    }


    fn authorized(&mut self) {
        let Some(c) = self.conn.as_ref() else { return };
        let (bssid, ssid) = (c.bss.bssid, c.bss.ssid_text());
        self.wmi(WMI_TLV_PEER_SET_PARAM_CMDID, wmi::peer_set_param(VDEV, &bssid, WMI_TLV_PEER_AUTHORIZE, 1));
        self.state = State::Connected;
        self.log(&format!("conectado a \"{}\"", ssid));
        self.setup_ps();
        self.notices.push_back(Notice::Connected { ssid, bssid });
    }

    /// C25: `ath10k_mac_vif_setup_ps` + os parâmetros de `ath10k_add_interface`: com a economia ligada, o rádio dorme
    /// entre os beacons e acorda para buscar o que o AP guardou (ou na hora em que há o que enviar). Sem isso o QCA6174
    /// ficava escutando o canal o tempo todo. 200 ms sem tráfego antes de voltar a dormir (dois intervalos de beacon).
    fn setup_ps(&mut self) {
        if !self.power_save { self.wmi(WMI_TLV_STA_POWERSAVE_MODE_CMDID, wmi::sta_ps_mode(VDEV, wmi::STA_PS_MODE_DISABLED)); self.log("economia do Wi-Fi desligada (sem-economia-wifi.txt)"); return; }
        self.wmi(WMI_TLV_STA_POWERSAVE_PARAM_CMDID, wmi::sta_ps_param(VDEV, wmi::STA_PS_PARAM_TX_WAKE_THRESHOLD, wmi::STA_PS_TX_WAKE_THRESHOLD_ALWAYS));
        self.wmi(WMI_TLV_STA_POWERSAVE_PARAM_CMDID, wmi::sta_ps_param(VDEV, wmi::STA_PS_PARAM_PSPOLL_COUNT, wmi::STA_PS_PSPOLL_COUNT_NO_MAX));
        self.wmi(WMI_TLV_STA_POWERSAVE_PARAM_CMDID, wmi::sta_ps_param(VDEV, wmi::STA_PS_PARAM_INACTIVITY_TIME, 200));
        self.wmi(WMI_TLV_STA_POWERSAVE_MODE_CMDID, wmi::sta_ps_mode(VDEV, wmi::STA_PS_MODE_ENABLED));
        self.log("economia do Wi-Fi ligada (o rádio dorme entre beacons; 200 ms de inatividade)");
    }

    /// Desfaz a associacao no firmware (`ath10k_bss_disassoc` + `ath10k_sta_state` -> NOTEXIST + `ath10k_vdev_stop`).
    fn teardown(&mut self, send_deauth: bool) {
        let Some(c) = self.conn.take() else { return };
        if send_deauth && c.vdev_up { let f = w::deauth(&c.bss.bssid, &self.mac, 3); self.tx_mgmt(&f); }
        if c.vdev_up { self.wmi(WMI_TLV_VDEV_DOWN_CMDID, wmi::vdev_down(VDEV)); }
        if c.peer_created { self.wmi(WMI_TLV_PEER_DELETE_CMDID, wmi::peer_delete(VDEV, &c.bss.bssid)); self.peers_mapped.retain(|m| *m != c.bss.bssid); }
        if c.vdev_started { self.waited.retain(|e| *e != Waited::VdevStopped); self.wmi(WMI_TLV_VDEV_STOP_CMDID, wmi::vdev_stop(VDEV)); }
        self.rx_frames.clear();
        if self.state != State::Off { self.state = State::Ready; }
    }

    pub fn disconnect(&mut self) {
        if self.conn.is_none() { return; }
        self.log("desconectando a pedido");
        self.teardown(true);
        self.notices.push_back(Notice::Disconnected("desconectado".into()));
    }
    fn fail(&mut self, why: String) {
        let s = format!("falha ao conectar: {}", why);
        self.log(&s);
        self.teardown(true);
        self.notices.push_back(Notice::ConnectFailed(why));
    }
    /// Perda de beacons ou kickout: em vez de derrubar na hora, pergunta ao AP se ele ainda esta ai.
    fn check_ap(&mut self, why: &str) {
        let now = self.hw.now_ms();
        let Some(c) = self.conn.as_mut() else { return };
        if c.probe.is_some() { return; }
        c.probe = Some((String::from(why), now, 0));
        let m = format!("{}: perguntando ao AP antes de desconectar", why);
        self.log(&m);
    }
    /// Sinal de vida do AP: encerra o monitor de conexao (se estava ativo).
    fn heard(&mut self, how: &str) {
        let Some(c) = self.conn.as_mut() else { return };
        let Some((why, _, n)) = c.probe.take() else { return };
        self.stats.probes_saved += 1;
        let m = format!("{} depois de {} pergunta(s): conexao mantida ({})", how, n, why);
        self.log(&m);
    }
    fn probe_tick(&mut self, now: u64) {
        let Some(c) = self.conn.as_mut() else { return };
        let Some((why, next, n)) = c.probe.clone() else { return };
        if now < next { return; }
        if n >= PROBE_TRIES { c.probe = None; let m = format!("{} (o AP nao respondeu a {} perguntas)", why, n); return self.lost(&m); }
        c.probe = Some((why, now + PROBE_GAP_MS, n + 1));
        let f = w::probe_req(&c.bss.bssid, &self.mac, &c.bss.ssid);
        self.tx_mgmt(&f);
    }

    fn lost(&mut self, why: &str) {
        let s = format!("conexao perdida: {}", why);
        self.log(&s);
        self.teardown(false);
        self.notices.push_back(Notice::Disconnected(String::from(why)));
    }

    // ───────────── laco ─────────────

    /// Faz todo o trabalho pendente sem bloquear.
    pub fn poll(&mut self) {
        if self.state == State::Off { return; }
        self.pump();
        let now = self.hw.now_ms();
        if let Some(t0) = self.scanning {
            if now.saturating_sub(t0) > SCAN_TIMEOUT_MS {
                self.scanning = None;
                self.log("varredura sem evento de fim: encerrada por tempo");
                self.notices.push_back(Notice::ScanDone(self.results.len()));
            }
        }
        if self.state == State::Connected { self.probe_tick(now); return; }
        let State::Connecting(step) = self.state else { return };
        let Some((deadline, tries, bssid)) = self.conn.as_ref().map(|c| (c.deadline, c.tries, c.bss.bssid)) else { return };
        match step {
            Step::VdevStart => {
                if let Some(Waited::VdevStart(st)) = self.take_waited(|e| matches!(e, Waited::VdevStart(_))) {
                    if st != 0 { return self.fail(format!("o firmware recusou o canal (status {})", st)); }
                    self.wmi(WMI_TLV_PEER_CREATE_CMDID, wmi::peer_create(VDEV, &bssid));
                    if let Some(c) = self.conn.as_mut() { c.peer_created = true; }
                    self.set_step(Step::PeerMap, STEP_TIMEOUT_MS);
                } else if now > deadline { self.fail("o firmware nao confirmou o canal (VDEV_START)".into()); }
            }
            Step::PeerMap => {
                if self.peers_mapped.contains(&bssid) {
                    self.set_step(Step::Auth, AUTH_TIMEOUT_MS);
                    self.send_auth();
                } else if now > deadline { self.fail("o firmware nao criou o par do AP (PEER_MAP)".into()); }
            }
            Step::Auth | Step::Assoc => {
                if now > deadline {
                    if tries >= 3 { return self.fail(if step == Step::Auth { "o AP nao respondeu a autenticacao".into() } else { "o AP nao respondeu a associacao".into() }); }
                    if let Some(c) = self.conn.as_mut() { c.deadline = now + AUTH_TIMEOUT_MS; }
                    if step == Step::Auth { self.send_auth(); } else { self.send_assoc(); }
                }
            }
            Step::Handshake => if now > deadline {
                let got = self.conn.as_ref().map_or(0, |c| c.eapol_rx);
                self.fail(if got == 0 { "a mensagem 1 do handshake nunca chegou (recepcao de dados)".into() } else { "o handshake WPA2 nao terminou (senha errada?)".into() });
            },
            Step::Keys => {}
            Step::Up => {}
        }
    }
}

/// TKIP: `key_txmic_len` = `key_rxmic_len` = 8 (`ath10k_send_key`). Ficam nos dois u32 antes do TLV de bytes da chave.
fn patch_mic_lens(body: &mut [u8]) {
    // TLV(4) + vdev(4) + mac(8) + idx(4) + flags(4) + cipher(4) + contadores(24) + wpi(32) + key_len(4) -> txmic, rxmic
    let o = 4 + 4 + 8 + 4 + 4 + 4 + 24 + 32 + 4;
    body[o..o + 4].copy_from_slice(&8u32.to_le_bytes());
    body[o + 4..o + 8].copy_from_slice(&8u32.to_le_bytes());
}
