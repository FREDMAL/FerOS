//! **Diagnósticos do Wi-Fi em processo próprio** (C3.186). Até a C3.185 a interface lia e escrevia no chip Wi-Fi
//! (QCA6174 ou Marvell) dentro dela: a sondagem da partida e os diagnósticos dos cartões de Ajustes (reset da ROM,
//! etapa 2, testes de DMA, auditorias de IOMMU). Um travamento do chip ou do barramento ali parava a tela inteira.
//!
//! Agora a interface lança este processo com o número do diagnóstico (mensagem `K_RUN`), ele roda, grava o resultado
//! em `/downloads/wifi-diag-resultado.txt` (a sondagem da partida: resumo e linhas em `/downloads/wifi-diag-sondagem.txt`),
//! avisa (`K_DONE`) e sai. Se travar, a interface o encerra depois de 2 minutos e continua.
//!
//! O Wi-Fi de verdade (ligar, procurar redes, conectar) é do `net-svc`; a interface só manda diagnósticos que mexem no
//! chip com o Wi-Fi desligado.
#![no_std]
#![no_main]
#![allow(dead_code)]
extern crate alloc;

mod ath;
mod touch;
mod wifi;

use alloc::string::String;
use fer_rt::{app_protocol, println, sys};

fer_rt::entry!(main);

/// interface → este processo: rode o diagnóstico `id` (1 byte).
pub const K_RUN: u16 = 0xA191;
/// este processo → interface: o diagnóstico `id` terminou (resultado no arquivo).
pub const K_DONE: u16 = 0xA190;
pub const RESULT_FILE: &str = "/downloads/wifi-diag-resultado.txt";
pub const PROBE_FILE: &str = "/downloads/wifi-diag-sondagem.txt";

/// Roda o diagnóstico `id` (a mesma numeração de `fer-gui`, `WIFI_DIAG_*`). Devolve o texto do aviso.
fn run(id: u8) -> String {
    match id {
        0 => {
            // a sondagem da partida (somente leitura) e as etapas opcionais que só rodam com o arquivo .cfg em /downloads
            let wf = match ath::probe() { Some(w) => w, None => wifi::probe() };
            wifi::dma_step();
            ath::step2();
            ath::ce_dma_preflight();
            let mut t = String::new();
            t.push_str(&wf.summary);
            t.push('\n');
            for l in &wf.log { t.push_str(l); t.push('\n'); }
            touch::save_text(PROBE_FILE, &t);
            wf.summary
        }
        1 => ath::step2_now(),
        2 => {
            touch::save_text("/downloads/wifi-ce-preflight.cfg", "ativar=1\ncriado_pelo_fer=1\n");
            ath::ce_dma_preflight();
            "Arquivo criado e anéis CE0/CE1 preparados em RAM. Consulte /downloads/wifi-ce-preflight-diagnostico.txt".into()
        }
        3 => { ath::rom_reset_controlled(); "C3.42 concluida. Consulte /downloads/wifi-rom-reset-diagnostico.txt; se a ROM nao responder, o warm reset sera omitido.".into() }
        4 => { ath::rom_observe(); "C3.44 concluida. Consulte /downloads/wifi-rom-preflight-c344.txt. Nenhum reset ou DMA foi executado.".into() }
        5 => { ath::bmi_transport_audit(); "C3.45 concluida. Consulte /downloads/wifi-pcie-bmi-c345.txt. Nenhum reset, DMA ou firmware foi executado.".into() }
        6 => { ath::qca6174_ce_profile(); "C3.46 concluida. Consulte /downloads/wifi-qca6174-ce-profile-c346.txt. Nenhum reset, DMA ou escrita no hardware foi executado.".into() }
        7 => { ath::qca6174_dma_plan(); "C3.47 concluida. Consulte /downloads/wifi-qca6174-dma-plan-c347.txt. Planejamento CPU-only; nenhum DMA ou acesso ao hardware foi executado.".into() }
        8 => ath::qca6174_dma_alloc_test(),
        9 => ath::qca6174_dma_prepare_c349(),
        10 => ath::qca6174_dma_cache_test_c350(),
        11 => ath::qca6174_dma_sync_test_c351(),
        12 => ath::qca6174_bmi_preflight_c352(),
        13 => ath::qca6174_dmar_audit_c353(),
        14 => ath::qca6174_dmar_scopes_c356(),
        15 => ath::qca6174_pci_topology_c357(),
        16 => ath::qca6174_dmar_path_c359(),
        17 => ath::qca6174_dmar_units_c360(),
        18 => ath::qca6174_iommu_registers_c362(),
        19 => ath::qca6174_iommu_tables_c363(),
        20 => ath::qca6174_iommu_audit_c364(),
        21 => ath::qca6174_iommu_rmrr_detail_c366(),
        22 => ath::qca6174_iommu_scope_correlation_c367(),
        23 => ath::qca6174_dma_policy_audit_c368(),
        24 => ath::qca6174_iommu_context_plan_c369(),
        25 => ath::qca6174_pci_read_policy_audit_c370(),
        26 => ath::qca6174_global_pci_audit_c371(),
        27 => ath::qca6174_vtd_dma_audit_c385(),
        28 => ath::qca6174_pci_isolation_audit_c386(),
        29 => ath::qca6174_dmar_scope_classification_c387(),
        30 => ath::qca6174_dma_isolation_eligibility_c388(),
        31 => ath::qca6174_dmar_capability_decode_c394(),
        32 => ath::qca6174_full_safe_suite_c354(),
        x => alloc::format!("Diagnóstico do Wi-Fi {} desconhecido", x),
    }
}

fn main() -> u8 {
    // a interface manda "eu sou o seu pai" e, logo depois, qual diagnóstico rodar
    let t0 = sys::time_ms();
    let mut buf = [0u8; 72];
    let id = loop {
        if sys::recv_nowait(&mut buf) >= 0 {
            if app_protocol::note_parent(&buf) { continue; }
            let (k, len) = (u16::from_le_bytes([buf[4], buf[5]]), buf[6] as usize);
            if k == K_RUN && len == 1 { app_protocol::set_parent_endpoint(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])); break buf[8]; }
        }
        if sys::time_ms().saturating_sub(t0) > 10_000 { println!("[wifi-diag] a interface nao mandou o diagnostico"); return 2; }
        sys::sleep_ms(2);
    };
    println!("[wifi-diag] diagnostico {} (processo proprio)", id);
    let msg = run(id);
    touch::save_text(RESULT_FILE, &msg);
    println!("[wifi-diag] diagnostico {} terminou em {} ms", id, sys::time_ms().saturating_sub(t0));
    // C27: o fim do diagnóstico é evento na VOLTA da interface
    for _ in 0..200 { if fer_rt::rodovia::avisar(app_protocol::parent_endpoint(), K_DONE, &[id]) >= 0 { break; } sys::sleep_ms(5); }
    0
}
