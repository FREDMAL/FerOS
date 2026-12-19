//! App **Monitor**: mostra, com números medidos pelo laço principal (Ring 3), onde o sistema gasta tempo por volta do laço
//! (toque, entrada, atualização, desenho, cópia para a tela, espera) e sugere onde melhorar. Só mede e mostra; não muda nada.
use super::*;

/// Medições de uma janela de ~0,5 s, entregues pelo laço principal (tempos em milissegundos).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerfData {
    /// Mapa Multiboot2 capturado pelo kernel no boot; somente leitura.
    pub boot_map: Vec<BootMapRegion>,
    pub uptime_s: u32,
    /// Voltas do laço por segundo e quadros desenhados por segundo.
    pub loops_per_s: f32,
    pub fps: f32,
    /// Duração média e máxima de uma volta inteira (inclui a espera).
    pub cycle_ms: f32,
    pub cycle_max_ms: f32,
    /// Médias por volta: leitura do toque, entrada (teclado/mouse), atualização (rede + animações), espera (sleep).
    pub touch_ms: f32,
    pub input_ms: f32,
    pub update_ms: f32,
    /// C3.108: decodificar + converter o vídeo que está tocando (fora da "atualização").
    pub video_ms: f32,
    pub sleep_ms: f32,
    /// Médias por quadro DESENHADO: desenho (software) e cópia para o framebuffer.
    pub render_ms: f32,
    pub present_ms: f32,
    /// Toque: leituras I2C por segundo, duração média de uma leitura, porcentagem de leituras vazias, erros acumulados.
    pub touch_polls_per_s: f32,
    pub i2c_read_ms: f32,
    pub empty_pct: f32,
    pub i2c_errors: u32,
    pub touch_active: bool,
    pub heap_kib: u32,
    pub heap_peak_kib: u32,
    pub heap_limit_kib: u32,
    /// Duração das últimas voltas (ms), da mais antiga para a mais nova.
    pub hist: Vec<f32>,
    /// C22.9: a "Atualização" por parte (ms por volta), da maior para a menor.
    pub update_parts: Vec<(String, f32)>,
    /// C22.9: quadros pedidos por segundo, por quem pediu (da maior para a menor), e quantos foram parciais.
    pub redraw_why: Vec<(String, f32)>,
    pub partial_per_s: f32,
    /// C22.9: processador: frequência agora e nominal (MHz; 0 = não se sabe), ocupação de todos os núcleos (%, de verdade:
    /// tempo fora do `hlt`), de cada núcleo, quantos graus faltam para o limite térmico, se está sendo segurado agora
    /// (temperatura/energia) e o que o kernel pediu ("HWP", "nominal", "nada").
    pub cpu_mhz: u32,
    pub cpu_base_mhz: u32,
    pub cpu_busy_pct: f32,
    pub cpu_cores: Vec<f32>,
    pub cpu_headroom_c: Option<u32>,
    pub cpu_throttled: bool,
    pub cpu_mode: String,
    /// C22.9: a partida dos outros processadores em palavras ("1 de 4 processadores ligados: ..."); `cpu_smp_ok` = todos.
    pub cpu_smp: String,
    pub cpu_smp_ok: bool,
    /// C22.9: ritmo do vídeo tocando (vazio sem vídeo): quadros na tela, cadência, atrasos, cópia, modo.
    pub video_line: String,
    /// C22.10: o Compasso (relógio de quadros): fonte da varredura, cadência, quadros perdidos, esperas do feixe, custo.
    pub frame_line: String,
    /// C22.9: quem gastou o processador na janela ("Processos (% de um núcleo): media-svc 45 · Fer 30 ...").
    pub procs_line: String,
    /// C22.9: ritmo do som tocando (vazio sem música): faltas, estouros do DMA, folga, atraso do serviço.
    pub audio_line: String,
    /// C22.9: repouso dos núcleos (MWAIT/hlt) e residência do pacote nos C-states fundos.
    pub idle_line: String,
    /// C25: energia medida pelo kernel: processador inteiro, núcleos e gráficos (mW, RAPL; 0 = sem o contador), acordadas
    /// dos processadores por segundo e a preferência de energia (EPP) em uso.
    pub pkg_mw: u32,
    pub cores_mw: u32,
    pub gfx_mw: u32,
    pub wakes_per_s: f32,
    pub epp: u32,
    /// C25: o testador da bateria (preenchido pela interface).
    pub bat: super::energia::TestView,
}

/// Região do mapa de memória normalizado entregue pelo GRUB/Multiboot2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootMapRegion { pub base: u64, pub len: u64, pub kind: u32 }

/// Resultado de auditoria estrutural do mapa Multiboot2. Não valida o mapa UEFI
/// bruto nem autoriza reservar/liberar/m mapear memória física.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BootMapAudit {
    pub entries: usize,
    pub zero_length: usize,
    pub address_overflow: usize,
    pub unknown_type: usize,
    pub unsorted: usize,
    pub overlaps: Vec<(usize, usize)>,
    pub ram_bytes: u64,
    /// Bytes de tipo 2 (reservado pelo firmware/bootloader).
    pub reserved_bytes: u64,
    /// Bytes ACPI reclaimable (tipo 3), NVS (tipo 4) e bad RAM (tipo 5), separados.
    pub acpi_reclaim_bytes: u64,
    pub acpi_nvs_bytes: u64,
    pub bad_ram_bytes: u64,
    /// Tipos fora do conjunto Multiboot2 1..=5: nunca presumir que sejam RAM.
    pub unknown_bytes: u64,
    pub unknown_regions: Vec<(usize, u32, u64)>,
}

impl BootMapAudit {
    /// Audita intervalos como faixas semiabertas [base, base+len).
    /// Tipos Multiboot2 conhecidos: 1..=5. Não presume limite físico fixo.
    pub fn analyze(regions: &[BootMapRegion]) -> Self {
        let mut out = Self { entries: regions.len(), ..Self::default() };
        let mut ends: Vec<Option<u64>> = Vec::with_capacity(regions.len());
        let mut previous_base = None;
        for (region_index, r) in regions.iter().enumerate() {
            if r.len == 0 { out.zero_length += 1; }
            let end = r.base.checked_add(r.len);
            if r.len > 0 && end.is_none() { out.address_overflow += 1; }
            ends.push(end);
            if let Some(prev) = previous_base { if r.base < prev { out.unsorted += 1; } }
            previous_base = Some(r.base);
            if !(1..=5).contains(&r.kind) { out.unknown_type += 1; }
            match r.kind {
                1 => out.ram_bytes = out.ram_bytes.saturating_add(r.len),
                2 => out.reserved_bytes = out.reserved_bytes.saturating_add(r.len),
                3 => out.acpi_reclaim_bytes = out.acpi_reclaim_bytes.saturating_add(r.len),
                4 => out.acpi_nvs_bytes = out.acpi_nvs_bytes.saturating_add(r.len),
                5 => out.bad_ram_bytes = out.bad_ram_bytes.saturating_add(r.len),
                _ => {
                    out.unknown_bytes = out.unknown_bytes.saturating_add(r.len);
                    out.unknown_regions.push((region_index, r.kind, r.len));
                }
            }
        }
        for i in 0..regions.len() {
            let a = regions[i];
            let Some(a_end) = ends[i] else { continue };
            if a.len == 0 { continue; }
            for j in (i + 1)..regions.len() {
                let b = regions[j];
                let Some(b_end) = ends[j] else { continue };
                if b.len > 0 && a.base < b_end && b.base < a_end {
                    out.overlaps.push((i, j));
                }
            }
        }
        out
    }

    pub fn is_clean(&self) -> bool {
        self.zero_length == 0 && self.address_overflow == 0 && self.unknown_type == 0
            && self.unsorted == 0 && self.overlaps.is_empty()
    }
}

/// 0 = ok, 1 = atenção, 2 = pesado.
pub type Sev = u8;

/// Onde melhorar, a partir das medições. Puro e testado.
pub fn advise(p: &PerfData) -> Vec<(Sev, String)> {
    let mut v: Vec<(Sev, String)> = Vec::new();
    if p.loops_per_s <= 0.0 { v.push((0, "Aguardando as primeiras medições…".into())); return v; }
    if p.render_ms > 16.0 {
        v.push((2, format!("DESENHO pesado: {:.1} ms por quadro. O desenho é por software (sem GPU); reduzir sombras/desfoque, redesenhar só a parte que muda ou baixar a resolução interna ajuda mais.", p.render_ms)));
    } else if p.render_ms > 8.0 {
        v.push((1, format!("Desenho: {:.1} ms por quadro. Aceitável, mas é o maior custo possível por quadro; só redesenhar a região alterada o reduziria.", p.render_ms)));
    }
    if p.present_ms > 10.0 {
        v.push((2, format!("CÓPIA PARA A TELA pesada: {:.1} ms por quadro (cópia completa do quadro). Copiar só as regiões alteradas reduziria muito.", p.present_ms)));
    } else if p.present_ms > 5.0 {
        v.push((1, format!("Cópia para a tela: {:.1} ms por quadro; copiar só o que mudou diminuiria.", p.present_ms)));
    }
    if p.touch_active && p.i2c_read_ms > 4.0 {
        v.push((1, format!("Cada leitura do toque leva {:.1} ms (I2C a 100 kHz). Subir o barramento para 400 kHz cortaria isso a ~1/4.", p.i2c_read_ms)));
    }
    if p.touch_active && p.empty_pct > 85.0 && p.touch_polls_per_s > 30.0 {
        v.push((0, format!("{:.0}% das leituras do toque vêm vazias: o sistema consulta sem parar porque ainda não usa a interrupção do painel (precisa de ACPI + IRQ).", p.empty_pct)));
    }
    if p.sleep_ms > 0.5 * p.cycle_ms && p.cycle_ms > 15.0 {
        v.push((1, format!("O laço passa {:.0}% da volta dormindo ({:.1} ms). Desde a C3.130 o relógio do kernel é de 1 ms: um sono longo aqui é pedido pela GUI, não arredondamento (amostragem do toque ~{:.0} Hz).", 100.0 * p.sleep_ms / p.cycle_ms.max(0.1), p.sleep_ms, p.loops_per_s)));
    }
    // C22.9: só quando o desenho é o gargalo (quase toda volta desenhou um quadro); parada, a interface desenha pouco
    // porque ninguém pediu, e isso não é lentidão
    if p.fps > 0.0 && p.fps < 30.0 && p.fps >= 0.8 * p.loops_per_s && p.render_ms + p.present_ms > 25.0 {
        v.push((2, format!("Só {:.0} quadros/s: desenho + cópia ({:.0} ms) não cabem em 33 ms.", p.fps, p.render_ms + p.present_ms)));
    }
    if let Some((name, ms)) = p.update_parts.first().filter(|x| x.1 > 8.0) {
        v.push((if *ms > 16.0 { 2 } else { 1 }, format!("ATUALIZAÇÃO: {:.1} ms por volta em \"{}\" (a maior parte de {:.1} ms).", ms, name, p.update_ms)));
    }
    if p.cpu_throttled {
        v.push((2, format!("O processador está sendo SEGURADO agora (temperatura ou limite de energia){}: tudo fica mais lento. Sem ventoinha, ele esquenta mais carregando e com o brilho alto.", p.cpu_headroom_c.map(|c| format!(", {} °C abaixo do limite", c)).unwrap_or_default())));
    } else if p.cpu_base_mhz > 0 && p.cpu_mhz > 0 && p.cpu_mhz * 10 < p.cpu_base_mhz * 7 && p.cpu_busy_pct > 50.0 {
        v.push((1, format!("Processador a {} MHz com {:.0}% de uso (nominal {} MHz).", p.cpu_mhz, p.cpu_busy_pct, p.cpu_base_mhz)));
    }
    if p.cpu_busy_pct > 0.0 && p.cycle_ms > 0.0 && p.loops_per_s > 0.0 {
        // o laço da interface usa ~ volta x voltas/s; o resto da ocupação é de outros processos
        let ui_pct = (p.cycle_ms * p.loops_per_s / 10.0).min(100.0);
        let cores = p.cpu_cores.len().max(1) as f32;
        if p.cpu_busy_pct * cores - ui_pct > 60.0 { v.push((1, format!("Outros processos usam ~{:.0}% de um núcleo além da interface (rede, som, compositor, drivers).", p.cpu_busy_pct * cores - ui_pct))); }
    }
    if !p.cpu_smp.is_empty() && !p.cpu_smp_ok {
        v.push((2, format!("Só parte dos processadores está trabalhando ({}): tudo roda em menos núcleos do que o aparelho tem.", p.cpu_smp)));
    }
    if p.heap_limit_kib > 0 && p.heap_peak_kib * 10 > p.heap_limit_kib * 8 {
        v.push((2, format!("Memória do Fer no limite: pico {} de {} KiB.", p.heap_peak_kib, p.heap_limit_kib)));
    } else if p.heap_limit_kib > 0 && p.heap_peak_kib * 10 > p.heap_limit_kib * 6 {
        v.push((1, format!("Memória do Fer: pico {} de {} KiB (mais de 60%).", p.heap_peak_kib, p.heap_limit_kib)));
    }
    if p.video_ms > 25.0 {
        v.push((1, format!("Vídeo: {:.0} ms por volta decodificando (sem placa de vídeo, num núcleo só). O player já pula os quadros que ninguém usa de referência quando atrasa; vídeo em resolução menor (720p) fica leve.", p.video_ms)));
    }
    if p.i2c_errors > 0 { v.push((1, format!("{} erro(s) de barramento I2C desde o boot.", p.i2c_errors))); }
    if v.iter().all(|x| x.0 == 0) { v.push((0, "Nada pesado nas medições atuais.".into())); }
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v
}

fn sev_color(s: Sev) -> Color { match s { 2 => rgb(0xff, 0x6b, 0x6b), 1 => rgb(0xff, 0xd1, 0x66), _ => rgb(0x5c, 0xd9, 0x8a) } }
fn ms_sev(ms: f32, warn: f32, bad: f32) -> Sev { if ms >= bad { 2 } else if ms >= warn { 1 } else { 0 } }

/// Quebra `s` em linhas de até `n` caracteres, nos espaços.
fn wrap(s: &str, n: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for w in s.split(' ') {
        if !cur.is_empty() && cur.chars().count() + 1 + w.chars().count() > n { out.push(core::mem::take(&mut cur)); }
        if !cur.is_empty() { cur.push(' '); }
        cur.push_str(w);
    }
    if !cur.is_empty() { out.push(cur); }
    out
}

/// C22.9: linhas do processador, da atualização por parte e de quem pede quadros (vazias = sem dado).
pub fn extra_lines(p: &PerfData) -> Vec<(Sev, String)> {
    let mut out = Vec::new();
    let mut cpu = String::from("Processador: ");
    let mut sev = 0;
    if p.cpu_mhz > 0 { cpu.push_str(&format!("{} MHz agora", p.cpu_mhz)); if p.cpu_base_mhz > 0 { cpu.push_str(&format!(" (nominal {})", p.cpu_base_mhz)); } }
    else { cpu.push_str("frequência desconhecida"); }
    if !p.cpu_cores.is_empty() {
        cpu.push_str(&format!(" · ocupado {:.0}%", p.cpu_busy_pct));
        if p.cpu_cores.len() > 1 { cpu.push_str(&format!(" ({})", p.cpu_cores.iter().map(|c| format!("{:.0}", c)).collect::<Vec<_>>().join(" · "))); }
    }
    if let Some(c) = p.cpu_headroom_c { cpu.push_str(&format!(" · {} °C abaixo do limite", c)); if c < 10 { sev = 1; } }
    if p.cpu_throttled { cpu.push_str(" · SEGURADO"); sev = 2; }
    if !p.cpu_mode.is_empty() { cpu.push_str(&format!(" · pedido: {}", p.cpu_mode)); }
    if p.cpu_mhz > 0 || !p.cpu_cores.is_empty() { out.push((sev, cpu)); }
    if !p.cpu_smp.is_empty() { out.push((if p.cpu_smp_ok { 0 } else { 1 }, format!("Núcleos: {}", p.cpu_smp))); }
    if !p.procs_line.is_empty() { out.push((0, p.procs_line.clone())); }
    if !p.idle_line.is_empty() { out.push((0, p.idle_line.clone())); }
    // C25: energia medida pelo próprio processador (RAPL) e quantas vezes os processadores acordam
    if p.pkg_mw > 0 || p.wakes_per_s > 0.0 {
        let mut e = String::from("Energia: ");
        if p.pkg_mw > 0 { e.push_str(&format!("processador e gráficos {} (núcleos {} · gráficos {}) · ", super::energia::watts(p.pkg_mw), super::energia::watts(p.cores_mw), super::energia::watts(p.gfx_mw))); }
        e.push_str(&format!("acordadas {:.0}/s", p.wakes_per_s));
        if p.epp > 0 { e.push_str(&format!(" · EPP {:#x}", p.epp)); }
        out.push((if p.wakes_per_s > 400.0 { 1 } else { 0 }, e));
    }
    if !p.audio_line.is_empty() { out.push((if p.audio_line.contains("faltas da música 0 ms") && p.audio_line.contains("estouros do DMA 0 ") { 0 } else { 1 }, p.audio_line.clone())); }
    if !p.video_line.is_empty() { out.push((if p.video_line.contains("regular 100") || p.video_line.contains("regular 99") { 0 } else { 1 }, p.video_line.clone())); }
    if !p.frame_line.is_empty() { out.push((if p.frame_line.contains("perdidos 0 ") { 0 } else { 1 }, p.frame_line.clone())); }
    if !p.update_parts.is_empty() {
        let parts: Vec<String> = p.update_parts.iter().filter(|x| x.1 >= 0.05).take(5).map(|(n, ms)| format!("{} {:.1}", n, ms)).collect();
        if !parts.is_empty() { out.push((if p.update_ms >= 10.0 { 1 } else { 0 }, format!("Atualização por parte (ms/volta): {}", parts.join(" · ")))); }
    }
    if !p.redraw_why.is_empty() || p.partial_per_s > 0.0 {
        let mut why: Vec<String> = p.redraw_why.iter().filter(|x| x.1 >= 0.2).take(5).map(|(n, k)| format!("{} {:.1}/s", n, k)).collect();
        if p.partial_per_s >= 0.5 { why.push(format!("{:.0}/s só um canto", p.partial_per_s)); }
        if !why.is_empty() { out.push((0, format!("Quadros pedidos por: {}", why.join(" · ")))); }
    }
    out
}

/// C25: o painel do testador da bateria (logo abaixo dos cartões) e o botão dele.
pub(super) fn tester_rect(body: Rect, u: f32) -> Rect { Rect::new(body.x + 20.0 * u, body.y + 144.0 * u, body.w - 40.0 * u, 96.0 * u) }
pub(super) fn tester_button(body: Rect, u: f32) -> Rect { let r = tester_rect(body, u); Rect::new(r.x + r.w - 160.0 * u, r.y + 12.0 * u, 146.0 * u, 38.0 * u) }

/// C25: as linhas do testador (puro, testado).
pub fn tester_lines(t: &super::energia::TestView) -> Vec<(Sev, String)> {
    use super::energia::{hm, watts, wh};
    let mut v = Vec::new();
    if !t.running && t.elapsed_s == 0 {
        v.push((0, "Mede o consumo real enquanto você usa o aparelho e projeta quanto dura uma carga cheia. Tire da tomada antes.".into()));
        return v;
    }
    let mut a = format!("{} {} · carga {}% → {}%", if t.running { "Medindo há" } else { "Mediu" }, hm(t.elapsed_s / 60), t.start_pct, t.now_pct);
    if t.used_mwh > 0 { a.push_str(&format!(" · usou {}", wh(t.used_mwh))); }
    v.push((0, a));
    let mut b = String::new();
    if t.avg_mw > 0 { b.push_str(&format!("Consumo médio {}", watts(t.avg_mw))); } else { b.push_str("Consumo médio: esperando a bateria informar (a primeira medida leva até 1 min)"); }
    if let Some(m) = t.full_runtime_min { b.push_str(&format!(" · carga cheia dura {}", hm(m))); }
    if let Some(m) = t.left_min { b.push_str(&format!(" · o resto dura {}", hm(m))); }
    let sev = match t.avg_mw { 0..=6_500 => 0, 6_501..=9_000 => 1, _ => 2 };
    v.push((sev, b));
    let mut c = String::new();
    if t.pkg_avg_mw > 0 { c.push_str(&format!("Processador {} (RAPL)", watts(t.pkg_avg_mw))); }
    if t.wakes_avg > 0.0 { if !c.is_empty() { c.push_str(" · "); } c.push_str(&format!("acordadas {:.0}/s", t.wakes_avg)); }
    if !t.verdict.is_empty() { if !c.is_empty() { c.push_str(" · "); } c.push_str(&t.verdict); }
    if !c.is_empty() { v.push((0, c)); }
    if !t.note.is_empty() { v.push((1, t.note.clone())); }
    v
}

pub(super) fn draw(cv: &mut Canvas, fonts: &mut Fonts, u: f32, body: Rect, p: &PerfData) {
    cv.rrect(body, 0.0, Paint::Solid(rgb(0x0d, 0x0e, 0x12)), 1.0);
    let x0 = body.x + 20.0 * u;
    let w = body.w - 40.0 * u;
    let mut y = body.y + 14.0 * u;
    cv.text(fonts, Weight::Semi, 22.0 * u, "Monitor do sistema", x0, y, Align::Left, TEXT);
    let up = p.uptime_s;
    cv.text(fonts, Weight::Regular, 13.0 * u, &format!("ligado há {:02}:{:02}:{:02} · medições a cada 0,5 s", up / 3600, up / 60 % 60, up % 60), x0 + w, y + 6.0 * u, Align::Right, DIM);
    y += 40.0 * u;

    // cartões grandes
    let card_w = (w - 20.0 * u) / 3.0;
    let heap_pct = if p.heap_limit_kib > 0 { 100.0 * p.heap_kib as f32 / p.heap_limit_kib as f32 } else { 0.0 };
    let cards = [
        ("quadros por segundo", format!("{:.0}", p.fps), if p.fps >= 45.0 { 0 } else if p.fps >= 25.0 { 1 } else { 2 }),
        ("ms de trabalho por volta (média / máx)", format!("{:.1} / {:.0}", p.cycle_ms, p.cycle_max_ms), ms_sev(p.cycle_ms, 25.0, 40.0)),
        ("memória do Fer", format!("{:.0}%", heap_pct), if heap_pct < 60.0 { 0 } else if heap_pct < 80.0 { 1 } else { 2 }),
    ];
    for (i, (label, val, sev)) in cards.iter().enumerate() {
        let r = Rect::new(x0 + i as f32 * (card_w + 10.0 * u), y, card_w, 74.0 * u);
        cv.rrect(r, 10.0 * u, Paint::Solid(rgb(0x1a, 0x1c, 0x24)), 1.0);
        cv.text(fonts, Weight::Semi, 30.0 * u, val, r.x + 14.0 * u, r.y + 8.0 * u, Align::Left, sev_color(*sev));
        cv.text(fonts, Weight::Regular, 12.0 * u, label, r.x + 14.0 * u, r.y + 48.0 * u, Align::Left, DIM);
    }

    // C25: testador da bateria
    let tr = tester_rect(body, u);
    cv.rrect(tr, 10.0 * u, Paint::Solid(rgb(0x1a, 0x1c, 0x24)), 1.0);
    cv.text(fonts, Weight::Semi, 15.0 * u, "Testador da bateria", tr.x + 14.0 * u, tr.y + 10.0 * u, Align::Left, rgb(0xc4, 0xc4, 0xce));
    let tb = tester_button(body, u);
    cv.rrect(tb, 9.0 * u, Paint::Solid(if p.bat.running { rgb(0xc6, 0x3b, 0x3b) } else { ACCENT }), 1.0);
    cv.text(fonts, Weight::Semi, 14.0 * u, if p.bat.running { "Parar teste" } else { "Iniciar teste" }, tb.cx(), tb.cy() - 9.0 * u, Align::Center, WHITE);
    let mut ty = tr.y + 32.0 * u;
    let tw = tb.x - tr.x - 24.0 * u;
    for (k, (sev, l)) in tester_lines(&p.bat).iter().enumerate() {
        let w_line = if k == 0 { tw } else { tr.w - 28.0 * u };
        let l = fonts.fit(Weight::Regular, 13.0 * u, l, w_line);
        cv.text(fonts, Weight::Regular, 13.0 * u, &l, tr.x + 14.0 * u, ty, Align::Left, if *sev == 0 { rgb(0xd8, 0xd8, 0xe0) } else { sev_color(*sev) });
        ty += 17.0 * u;
        if ty > tr.y + tr.h - 12.0 * u { break; }
    }
    y = tr.y + tr.h + 14.0 * u;

    // onde o tempo vai
    cv.text(fonts, Weight::Semi, 15.0 * u, "Onde o tempo vai (média por volta do laço; escala 0–33 ms)", x0, y, Align::Left, rgb(0xc4, 0xc4, 0xce));
    y += 26.0 * u;
    let rows: [(&str, f32, Sev); 8] = [
        ("Desenho (por quadro)", p.render_ms, ms_sev(p.render_ms, 8.0, 16.0)),
        ("Cópia p/ tela (por quadro)", p.present_ms, ms_sev(p.present_ms, 5.0, 10.0)),
        ("Atualização (rede + animação)", p.update_ms, ms_sev(p.update_ms, 4.0, 10.0)),
        ("Vídeo (decodificar + cores)", p.video_ms, ms_sev(p.video_ms, 33.0, 60.0)),
        ("Leitura do toque (I2C)", p.touch_ms, ms_sev(p.touch_ms, 4.0, 10.0)),
        ("Entrada (teclado/mouse)", p.input_ms, ms_sev(p.input_ms, 2.0, 6.0)),
        ("Espera (laço dormindo)", p.sleep_ms, 0),
        ("Uma leitura I2C do toque", p.i2c_read_ms, ms_sev(p.i2c_read_ms, 4.0, 8.0)),
    ];
    let lab_w = 230.0 * u;
    let bar_w = (w - lab_w - 80.0 * u).max(40.0 * u);
    for (name, ms, sev) in rows {
        cv.text(fonts, Weight::Regular, 13.0 * u, name, x0, y, Align::Left, rgb(0xb8, 0xb8, 0xc4));
        let bx = x0 + lab_w;
        cv.rrect(Rect::new(bx, y + 3.0 * u, bar_w, 12.0 * u), 6.0 * u, Paint::Solid(rgb(0x20, 0x22, 0x2c)), 1.0);
        let fw = (ms / 33.3).clamp(0.0, 1.0) * bar_w;
        if fw > 1.0 { cv.rrect(Rect::new(bx, y + 3.0 * u, fw.max(8.0 * u), 12.0 * u), 6.0 * u, Paint::Solid(sev_color(sev)), 1.0); }
        cv.text(fonts, Weight::Regular, 13.0 * u, &format!("{:.1} ms", ms), bx + bar_w + 10.0 * u, y, Align::Left, TEXT);
        y += 22.0 * u;
    }
    // C22.9: processador, a atualização por parte e quem pediu os quadros
    let lines = extra_lines(p);
    for (sev, l) in &lines {
        let l = fonts.fit(Weight::Regular, 13.0 * u, l, w);
        cv.text(fonts, Weight::Regular, 13.0 * u, &l, x0, y, Align::Left, if *sev == 0 { rgb(0xb8, 0xb8, 0xc4) } else { sev_color(*sev) });
        y += 19.0 * u;
    }
    y += 10.0 * u;

    // gráfico das últimas voltas
    cv.text(fonts, Weight::Semi, 15.0 * u, "Últimas voltas do laço (ms; linhas: 16,7 e 33 ms)", x0, y, Align::Left, rgb(0xc4, 0xc4, 0xce));
    y += 24.0 * u;
    let gh = 64.0 * u;
    cv.rrect(Rect::new(x0, y, w, gh), 6.0 * u, Paint::Solid(rgb(0x14, 0x16, 0x1c)), 1.0);
    let top = 50.0f32;
    for g in [16.7f32, 33.3] {
        let ly = y + gh - (g / top).min(1.0) * gh;
        cv.line(x0, ly, x0 + w, ly, 1.0, argb(60, 255, 255, 255));
    }
    if !p.hist.is_empty() {
        let n = p.hist.len().min(120);
        let bw = w / n as f32;
        for (i, ms) in p.hist[p.hist.len() - n..].iter().enumerate() {
            let hh = (ms / top).clamp(0.0, 1.0) * gh;
            cv.rrect(Rect::new(x0 + i as f32 * bw + 0.5, y + gh - hh, (bw - 1.0).max(1.0), hh.max(1.0)), 0.0, Paint::Solid(sev_color(ms_sev(*ms, 25.0, 40.0))), 1.0);
        }
    }
    y += gh + 18.0 * u;

    // Diagnóstico do mapa de memória entregue pelo bootloader (somente leitura).
    cv.text(fonts, Weight::Semi, 15.0 * u, "Mapa de memória do boot (Multiboot2)", x0, y, Align::Left, rgb(0xc4, 0xc4, 0xce));
    y += 22.0 * u;
    if p.boot_map.is_empty() {
        cv.text(fonts, Weight::Regular, 13.0 * u, "Indisponível: kernel não entregou entradas do mapa.", x0, y, Align::Left, rgb(0xff, 0xd1, 0x66));
        y += 18.0 * u;
    } else {
        let mut ram = 0u64;
        let mut reserved = 0u64;
        let mut nvs = 0u64;
        let mut unknown = 0u64;
        for e in &p.boot_map {
            match e.kind {
                1 => ram = ram.saturating_add(e.len),
                2 => reserved = reserved.saturating_add(e.len),
                4 => nvs = nvs.saturating_add(e.len),
                3 | 5 => {},
                _ => unknown = unknown.saturating_add(e.len),
            }
        }
        cv.text(fonts, Weight::Regular, 13.0 * u, &format!("{} regiões · RAM: {} MiB · reservada: {} MiB · NVS: {} MiB · desconhecida: {} MiB", p.boot_map.len(), ram >> 20, reserved >> 20, nvs >> 20, unknown >> 20), x0, y, Align::Left, rgb(0x8f, 0xdf, 0xa8));
        y += 18.0 * u;
        for e in p.boot_map.iter().take(3) {
            let label = match e.kind { 1 => "RAM", 2 => "reservada", 3 => "ACPI reclaim", 4 => "ACPI NVS", 5 => "ruim", _ => "outro" };
            cv.text(fonts, Weight::Regular, 12.0 * u, &format!("{} · base {:#x} · {} KiB", label, e.base, e.len >> 10), x0, y, Align::Left, DIM);
            y += 16.0 * u;
        }
    }
    y += 8.0 * u;

    // onde melhorar
    cv.text(fonts, Weight::Semi, 15.0 * u, "Onde melhorar", x0, y, Align::Left, rgb(0xc4, 0xc4, 0xce));
    y += 24.0 * u;
    let maxc = ((w - 24.0 * u) / (6.8 * u)).max(24.0) as usize;
    for (sev, text) in advise(p) {
        let lines = wrap(&text, maxc);
        if y + lines.len() as f32 * 17.0 * u > body.y + body.h { break; }
        cv.circle(x0 + 5.0 * u, y + 8.0 * u, 4.0 * u, Paint::Solid(sev_color(sev)), 1.0);
        for l in lines {
            cv.text(fonts, Weight::Regular, 13.0 * u, &l, x0 + 18.0 * u, y, Align::Left, rgb(0xd8, 0xd8, 0xe0));
            y += 17.0 * u;
        }
        y += 6.0 * u;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> PerfData {
        PerfData { loops_per_s: 50.0, fps: 50.0, cycle_ms: 20.0, cycle_max_ms: 30.0, render_ms: 3.0, present_ms: 2.0, sleep_ms: 8.0, heap_limit_kib: 32768, heap_kib: 13000, heap_peak_kib: 15000, ..Default::default() }
    }
    #[test]
    fn no_data_and_healthy_numbers_say_so() {
        assert!(advise(&PerfData::default())[0].1.contains("Aguardando"));
        let a = advise(&base());
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].0, 0);
    }
    #[test]
    fn heavy_stages_are_named_and_sorted_by_severity() {
        let mut p = base();
        p.render_ms = 30.0; p.present_ms = 12.0; p.fps = 20.0;
        let a = advise(&p);
        assert!(a[0].0 == 2 && a.iter().any(|x| x.1.contains("DESENHO")) && a.iter().any(|x| x.1.contains("CÓPIA")));
        assert!(a.windows(2).all(|w| w[0].0 >= w[1].0), "mais graves primeiro");
    }
    #[test]
    fn boot_map_audit_accepts_adjacent_half_open_regions() {
        let map = [
            BootMapRegion { base: 0x1000, len: 0x1000, kind: 1 },
            BootMapRegion { base: 0x2000, len: 0x1000, kind: 2 },
        ];
        let a = BootMapAudit::analyze(&map);
        assert!(a.is_clean());
        assert_eq!(a.ram_bytes, 0x1000);
        assert_eq!(a.reserved_bytes, 0x1000);
    }

    #[test]
    fn boot_map_audit_keeps_unknown_types_separate_and_non_ram() {
        let map = [
            BootMapRegion { base: 0x1000, len: 0x3000, kind: 1 },
            BootMapRegion { base: 0x4000, len: 0x2000, kind: 2 },
            BootMapRegion { base: 0x6000, len: 0x1000, kind: 3 },
            BootMapRegion { base: 0x7000, len: 0x1000, kind: 4 },
            BootMapRegion { base: 0x8000, len: 0x1000, kind: 5 },
            BootMapRegion { base: 0x9000, len: 0x200000, kind: 20 },
        ];
        let a = BootMapAudit::analyze(&map);
        assert_eq!(a.ram_bytes, 0x3000);
        assert_eq!(a.reserved_bytes, 0x2000);
        assert_eq!(a.acpi_reclaim_bytes, 0x1000);
        assert_eq!(a.acpi_nvs_bytes, 0x1000);
        assert_eq!(a.bad_ram_bytes, 0x1000);
        assert_eq!(a.unknown_bytes, 0x200000);
        assert_eq!(a.unknown_regions.as_slice(), &[(5, 20, 0x200000)]);
        assert!(!a.is_clean(), "tipo fora do padrão deve manter ATENÇÃO");
    }

    #[test]
    fn boot_map_audit_detects_overlap_zero_unknown_order_and_overflow() {
        let map = [
            BootMapRegion { base: 0x3000, len: 0x2000, kind: 1 },
            BootMapRegion { base: 0x4000, len: 0x1000, kind: 2 },
            BootMapRegion { base: 0x1000, len: 0, kind: 99 },
            BootMapRegion { base: u64::MAX - 7, len: 16, kind: 1 },
        ];
        let a = BootMapAudit::analyze(&map);
        assert_eq!(a.overlaps.as_slice(), &[(0, 1)]);
        assert_eq!(a.zero_length, 1);
        assert_eq!(a.unknown_type, 1);
        assert_eq!(a.address_overflow, 1);
        assert_eq!(a.unsorted, 1);
        assert!(!a.is_clean());
    }

    #[test]
    fn touch_and_memory_hints_only_when_relevant() {
        let mut p = base();
        p.touch_active = true; p.i2c_read_ms = 6.0; p.empty_pct = 93.0; p.touch_polls_per_s = 55.0; p.heap_peak_kib = 30000; p.i2c_errors = 2;
        let a = advise(&p);
        for k in ["400 kHz", "vazias", "Memória", "erro(s)"] { assert!(a.iter().any(|x| x.1.contains(k)), "{k}: {a:?}"); }
        p.touch_active = false;
        assert!(!advise(&p).iter().any(|x| x.1.contains("400 kHz")));
    }
    #[test]
    fn c229_processador_partes_e_motivos_aparecem_e_aconselham() {
        let mut p = base();
        assert!(extra_lines(&p).is_empty(), "sem dado, sem linha");
        p.update_ms = 22.0;
        p.update_parts = alloc::vec![("rede".into(), 18.0), ("interface".into(), 3.0), ("outros".into(), 1.0)];
        p.redraw_why = alloc::vec![("interface".into(), 20.0), ("instalador".into(), 10.0)];
        p.partial_per_s = 10.0;
        p.cpu_smp = "1 de 4 processadores ligados: o processador de APIC id 2 nao respondeu ao SIPI".into();
        p.cpu_mhz = 800; p.cpu_base_mhz = 1600; p.cpu_busy_pct = 70.0; p.cpu_cores = alloc::vec![90.0, 50.0, 70.0, 70.0]; p.cpu_headroom_c = Some(6); p.cpu_throttled = true; p.cpu_mode = "HWP".into();
        let l = extra_lines(&p);
        assert!(l[0].1.contains("800 MHz") && l[0].1.contains("nominal 1600") && l[0].1.contains("SEGURADO") && l[0].0 == 2, "{l:?}");
        assert!(l.iter().any(|x| x.1.contains("rede 18.0")), "{l:?}");
        assert!(l.iter().any(|x| x.1.contains("instalador 10.0/s") && x.1.contains("canto")), "{l:?}");
        let a = advise(&p);
        assert!(a.iter().any(|x| x.1.contains("\"rede\"")) && a.iter().any(|x| x.1.contains("SEGURADO")), "{a:?}");
        assert!(l.iter().any(|x| x.1.starts_with("Núcleos: 1 de 4") && x.0 == 1) && a.iter().any(|x| x.1.contains("parte dos processadores")), "{l:?} {a:?}");
    }
    #[test]
    fn wrap_breaks_on_spaces_and_never_loses_words() {
        let t = "uma frase bem comprida para quebrar em varias linhas curtas";
        let l = wrap(t, 20);
        assert!(l.len() >= 3 && l.iter().all(|x| x.chars().count() <= 20));
        assert_eq!(l.join(" "), t);
    }
    #[test]
    fn c25_linhas_do_testador_e_da_energia() {
        let mut p = base();
        p.pkg_mw = 1_840; p.cores_mw = 620; p.gfx_mw = 310; p.wakes_per_s = 132.0; p.epp = 0x80;
        let e = extra_lines(&p);
        assert!(e.iter().any(|(_, l)| l.contains("processador e gráficos 1,8 W") && l.contains("acordadas 132/s") && l.contains("EPP 0x80")), "{e:?}");
        assert!(tester_lines(&Default::default())[0].1.contains("Tire da tomada"));
        let t = super::super::energia::TestView { running: true, elapsed_s: 600, start_pct: 80, now_pct: 77, used_mwh: 833, avg_mw: 5_000, full_runtime_min: Some(303), left_min: Some(233), pkg_avg_mw: 1_800, wakes_avg: 140.0, ..Default::default() };
        let l = tester_lines(&t);
        assert!(l[0].1.contains("Medindo há 10 min") && l[0].1.contains("80% → 77%"));
        assert!(l[1].1.contains("Consumo médio 5,0 W") && l[1].1.contains("carga cheia dura 5 h 03 min"));
        assert!(l[2].1.contains("Processador 1,8 W"));
    }

    #[test]
    fn the_monitor_page_draws_inside_the_body_without_panicking() {
        let mut cv = Canvas::new(1024, 768);
        let bg = cv.px[0];
        let mut f = Fonts::new();
        let mut p = base();
        p.hist = (0..200).map(|i| 10.0 + (i % 40) as f32).collect();
        p.touch_active = true; p.i2c_read_ms = 5.5; p.empty_pct = 93.0; p.touch_polls_per_s = 55.0; p.render_ms = 11.0; p.present_ms = 7.0; p.touch_ms = 6.0; p.update_ms = 2.0; p.input_ms = 0.3; p.uptime_s = 3725;
        draw(&mut cv, &mut f, 1.0, Rect::new(0.0, 60.0, 1024.0, 700.0), &p);
        let lit = (0..1024 * 60).filter(|i| cv.px[*i as usize] != bg).count();
        assert_eq!(lit, 0, "nada fora da area do corpo");
        if let Ok(path) = std::env::var("FER_MON_PNG") {
            let mut rgb = Vec::new();
            for p in &cv.px { rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]); }
            let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), 1024, 768);
            enc.set_color(png::ColorType::Rgb); enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        }
        assert!((1024 * 60..1024 * 760).filter(|i| cv.px[*i as usize] != bg).count() > 5000, "o corpo foi desenhado");
    }
}
