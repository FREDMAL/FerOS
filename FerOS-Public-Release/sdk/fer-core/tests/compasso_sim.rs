//! C22.10: o laço da C22.9 contra o Compasso, no mesmo painel simulado (60 Hz, 1200 de 1235 linhas, feixe de verdade),
//! com o mesmo custo de desenho (ruído e picos) e o mesmo acordar atrasado. Mede o que a pessoa vê:
//! - **trepidação**: a cada troca de quadro na tela (linha do meio), quanto o conteúdo andou contra quanto tempo passou
//!   desde a troca anterior; o desvio-padrão disso (0 = movimento perfeito na cadência que for, 60 ou 30 q/s; um
//!   quadro que fica 1 varredura e o seguinte 2, ou que mostra um passo de 17 ms depois de 33 ms, é trepidação);
//! - **atraso**: em média, quanto o que está na tela fica atrás do instante em que é lido pelo feixe;
//! - **rasgos**: varreduras em que linhas da mesma tela mostram quadros diferentes;
//! - **desperdício**: quadros desenhados que nenhuma varredura mostrou;
//! - **toque → tela**: do toque até o feixe passar pela área já desenhada;
//! - **processador**: fração do tempo desenhando, copiando ou girando.
//!
//!   cargo test --release -p fer-core --test compasso_sim -- --nocapture
use fer_core::compasso::{Compasso, Feixe, Medida, Pedido, Varredura};

const P: u64 = 16_667;
const ATIVAS: u64 = 1200;
const TOTAL: u64 = 1235;
const T0: u64 = 1_000_000;
const DURA: u64 = 10_000_000; // 10 s
const COPIA_INTEIRA: u64 = 2_500; // µs para escrever a tela inteira

fn lns() -> u64 { P * 1000 / TOTAL }
/// A varredura k começa (vblank) em T0 + k·P; a linha y é lida em T0 + k·P + (35 + y)·linha.
fn leitura(k: u64, y: u64) -> u64 { T0 + k * P + (TOTAL - ATIVAS + y) * lns() / 1000 }
fn linha_real(t: u64) -> u32 { (((t - T0) % P) * 1000 / lns()) as u32 } // 0..35 vblank, depois as ativas
fn pipedsl(t: u64) -> u32 { let l = linha_real(t) as u64; ((l + ATIVAS) % TOTAL) as u32 } // como o hardware: vblank = ativas..total
fn conta(t: u64) -> u32 { ((t - T0) / P) as u32 }

struct Rng(u64);
impl Rng {
    fn n(&mut self) -> u64 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); self.0 >> 33 }
    fn ate(&mut self, m: u64) -> u64 { self.n() % m.max(1) }
}

/// Uma escrita na tela: quadro, valor da animação (s), linhas, começo e fim.
#[derive(Clone, Copy)]
struct Escrita { id: u32, anim: f64, y0: u64, y1: u64, ws: u64, we: u64 }

/// Custo de desenho: `base` ± 20%, com 3% de picos de +8 ms.
fn custo(r: &mut Rng, base: u64) -> u64 { let b = base * 8 / 10 + r.ate(base * 4 / 10 + 1); if r.ate(100) < 3 { b + 8_000 } else { b } }
/// O acordar de um sono atrasa 0..1,2 ms (relógio do kernel de 1 ms).
fn acordar(r: &mut Rng) -> u64 { r.ate(1_200) }

#[derive(Debug, Default)]
struct Resultado { quadros: u32, mostrados: u32, rasgos: u32, varreduras: u32, trepidacao_ms: f64, atraso_ms: f64, ocupado_pct: f64 }

/// O que cada varredura mostrou nas linhas amostradas.
fn avaliar(esc: &[Escrita], ocupado: u64) -> Resultado {
    let amostras = [0u64, 300, 600, 900, 1199];
    let mut r = Resultado { quadros: esc.len() as u32, ..Default::default() };
    let mut vistos = std::collections::HashSet::new();
    let mut erros = Vec::new();
    let mut saltos = Vec::new();
    let mut troca: Option<(f64, u64)> = None; // (valor, instante da leitura) na última troca de quadro
    for k in 2..(DURA / P - 2) {
        let mut ids = Vec::new();
        let mut meio: Option<f64> = None;
        for &y in &amostras {
            let t = leitura(k, y);
            // o quadro mais novo cuja escrita da linha y acabou antes da leitura
            let mut best: Option<&Escrita> = None;
            for e in esc.iter().filter(|e| y >= e.y0 && y < e.y1) {
                let wy = e.ws + (e.we - e.ws) * (y - e.y0) / (e.y1 - e.y0).max(1);
                if wy <= t && best.is_none_or(|b| e.id > b.id) { best = Some(e); }
            }
            if let Some(b) = best { ids.push(b.id); if y == 600 { meio = Some(b.anim); vistos.insert(b.id); } }
        }
        r.varreduras += 1;
        if ids.windows(2).any(|w| w[0] != w[1]) { r.rasgos += 1; }
        if let Some(a) = meio {
            let tl = leitura(k, 600);
            erros.push(a - (tl - T0) as f64 / 1e6);
            match troca {
                Some((v0, t0)) if a != v0 => { saltos.push((a - v0) - (tl - t0) as f64 / 1e6); troca = Some((a, tl)); }
                None => troca = Some((a, tl)),
                _ => {}
            }
        }
    }
    r.mostrados = vistos.len() as u32;
    let n = erros.len() as f64;
    let media = erros.iter().sum::<f64>() / n;
    r.atraso_ms = -media * 1e3;
    let ns = saltos.len() as f64;
    let ms = saltos.iter().sum::<f64>() / ns;
    r.trepidacao_ms = (saltos.iter().map(|e| (e - ms) * (e - ms)).sum::<f64>() / ns).sqrt() * 1e3;
    r.ocupado_pct = ocupado as f64 * 100.0 / DURA as f64;
    r
}

/// Laço da C22.9 com animação: não dorme; passo = tempo da volta em ms; copia na hora (ou no vblank com `vsync=1`).
/// `dedo`: o conteúdo segue o dedo (a posição é a do dedo lida quando o desenho começa); senão é uma animação solta
/// (a posição é o relógio da animação).
fn antigo(base: u64, vsync: bool, dedo: bool, seed: u64) -> Resultado {
    let mut rng = Rng(seed);
    let (mut t, mut last_ms, mut anim) = (T0, T0 / 1000, 0.0f64);
    let mut esc = Vec::new();
    let mut ocupado = 0u64;
    while t < T0 + DURA {
        let misc = 300 + rng.ate(400);
        t += misc;
        let now_ms = t / 1000;
        anim += (now_ms - last_ms) as f64 / 1000.0;
        last_ms = now_ms;
        let valor = if dedo { (t - T0) as f64 / 1e6 } else { anim };
        let c = custo(&mut rng, base);
        t += c;
        ocupado += misc + c;
        if vsync {
            // `wait_vsync`: dorme até 1,5 ms antes e gira no contador até a borda
            let prox = T0 + ((t - T0) / P + 1) * P;
            ocupado += 1_500.min(prox - t);
            t = prox;
        }
        esc.push(Escrita { id: esc.len() as u32, anim: valor, y0: 0, y1: ATIVAS, ws: t, we: t + COPIA_INTEIRA });
        t += COPIA_INTEIRA;
        ocupado += COPIA_INTEIRA;
    }
    avaliar(&esc, ocupado)
}

/// O Compasso, chamado como no `main.rs`.
fn compasso(base: u64, dedo: bool, seed: u64) -> (Resultado, Compasso) {
    let mut rng = Rng(seed);
    let mut c = Compasso::new(P, Some(Varredura { ativas: ATIVAS as u32, total: TOTAL as u32 }));
    let mut t = T0 + 3_333;
    let mut anim = 0.0f64;
    let _ = c.passo_animacao(T0, None); // o relógio da animação nasce no mesmo zero da rolagem
    let mut esc = Vec::new();
    let mut ocupado = 0u64;
    while t < T0 + DURA {
        c.ver_feixe(t, pipedsl(t), Some(conta(t)));
        let misc = 300 + rng.ate(400);
        t += misc;
        ocupado += misc;
        let pl = c.planejar(t, Pedido { mpx: 2.16, passadas: 1, imediato: false, continuo: true, entrada: dedo });
        if t + 300 < pl.inicio {
            let w = pl.inicio - t;
            t += w + acordar(&mut rng);
            continue;
        }
        let em = t;
        anim += c.passo_animacao(t, Some(pl.alvo)) as f64;
        let valor = if dedo { (t - T0) as f64 / 1e6 } else { anim };
        let k = custo(&mut rng, base);
        t += k;
        ocupado += k;
        let desenhado = t;
        let t_gate = t;
        loop {
            c.ver_feixe(t, pipedsl(t), Some(conta(t)));
            match c.feixe(t, 0, ATIVAS as u32, c.prever_copia(2.16), Some(pl.alvo)) {
                Feixe::Agora => break,
                // como o `esperar_feixe` do main.rs: dorme até 1,3 ms antes (acordando com atraso) e gira o resto
                Feixe::Esperar(us) => {
                    let ate = t + us;
                    if us > 2_000 { t += us - 1_300 + acordar(&mut rng); }
                    if t < ate { ocupado += ate - t; t = ate; }
                }
            }
        }
        let espera = t - t_gate;
        esc.push(Escrita { id: esc.len() as u32, anim: valor, y0: 0, y1: ATIVAS, ws: t, we: t + COPIA_INTEIRA });
        t += COPIA_INTEIRA;
        ocupado += COPIA_INTEIRA;
        if std::env::var("SIMDBG").is_ok() && esc.len() < 60 { eprintln!("q{} alvo {:>6} inicio {:>6} em {:>6} desenho {:>5} espera {:>5} copia_fim {:>6} previsto {}", esc.len(), (pl.alvo - T0) % 1_000_000, (pl.inicio - T0) % 1_000_000, (em - T0) % 1_000_000, desenhado - em, espera, (t - T0) % 1_000_000, pl.previsto); }
        c.quadro_feito(&pl, &Medida { inicio: em, fim_desenho: desenhado, fim_copia: t, mpx: 2.16, passadas: 1, mpx_copiados: 2.16, espera_feixe: espera });
    }
    (avaliar(&esc, ocupado), c)
}

/// Toques soltos (sem animação): um botão acende numa faixa de 100 linhas em lugar aleatório. Do toque até o feixe ler
/// a faixa já pintada; e rasgos dentro da faixa.
/// `modo`: 0 = C22.9 (copia na hora), 1 = C22.9 com vsync=1 (copia no vblank), 2 = Compasso.
fn toques(modo: u8, seed: u64) -> (f64, f64, u32) {
    let novo = modo == 2;
    let mut rng = Rng(seed);
    let mut c = Compasso::new(P, Some(Varredura { ativas: ATIVAS as u32, total: TOTAL as u32 }));
    let (mut soma, mut pior, mut rasgos) = (0.0f64, 0.0f64, 0u32);
    let n = 400;
    for i in 0..n {
        let toque = T0 + 50_000 + i * 97_331 + rng.ate(20_000);
        let y0 = rng.ate(ATIVAS - 100);
        let y1 = y0 + 100;
        // a campainha do toque acorda a interface (C27: pela volta dela; antes a porta "gui-acorda") (0..1,2 ms)
        let mut t = toque + acordar(&mut rng) + 300;
        let k = 1_500 + rng.ate(1_500); // desenho parcial
        if novo {
            c.ver_feixe(t, pipedsl(t), Some(conta(t)));
            let pl = c.planejar(t, Pedido { mpx: 0.18, passadas: 1, imediato: true, continuo: false, entrada: true });
            assert!(pl.imediato && pl.inicio == t);
            t += k;
            loop {
                c.ver_feixe(t, pipedsl(t), Some(conta(t)));
                match c.feixe(t, y0 as u32, y1 as u32, 250, None) { Feixe::Agora => break, Feixe::Esperar(us) => t += us }
            }
        } else {
            t += k;
            if modo == 1 { t = T0 + ((t - T0) / P + 1) * P; }
        }
        let (ws, we) = (t, t + 250);
        // rasgo: o feixe dentro da faixa À FRENTE do escritor (lê linhas velhas da faixa depois de ler novas, ou o contrário)
        let a_frente = |j: u64| {
            let l = linha_real(ws + (we - ws) * j / 20) as i64 - (TOTAL - ATIVAS) as i64;
            let wr = y0 as i64 + (y1 - y0) as i64 * j as i64 / 20;
            l >= wr && l < y1 as i64
        };
        if (0..20).any(a_frente) { rasgos += 1; }
        // primeira leitura da última linha da faixa depois de escrita
        let fim_linha = we;
        let mut kk = (fim_linha - T0) / P;
        while leitura(kk, y1 - 1) < fim_linha { kk += 1; }
        let ms = (leitura(kk, y1 - 1) - toque) as f64 / 1000.0;
        soma += ms;
        pior = pior.max(ms);
    }
    (soma / n as f64, pior, rasgos)
}

#[test]
fn compasso_contra_o_laco_antigo() {
    println!("\n{:<44} {:>7} {:>7} {:>7} {:>8} {:>9} {:>8} {:>8}", "cenário (10 s de rolagem, 60 Hz)", "quadros", "vistos", "rasgos", "trepid.", "atraso", "ocupado", "q/s vis");
    let linha = |nome: &str, r: &Resultado| println!("{:<44} {:>7} {:>7} {:>7} {:>6.2}ms {:>7.1}ms {:>7.0}% {:>8.1}", nome, r.quadros, r.mostrados, r.rasgos, r.trepidacao_ms, r.atraso_ms, r.ocupado_pct, r.mostrados as f64 / (DURA as f64 / 1e6));
    for dedo in [false, true] {
        for (base, rotulo) in [(5_000u64, "leve ~5 ms"), (16_500, "pesado ~16,5 ms")] {
            let rotulo = format!("{}, {}", if dedo { "arrasto" } else { "animação" }, rotulo);
            let a = antigo(base, false, dedo, 42);
            let v = antigo(base, true, dedo, 42);
            let (n, c) = compasso(base, dedo, 42);
            linha(&format!("C22.9, {rotulo}"), &a);
            linha(&format!("C22.9 vsync=1, {rotulo}"), &v);
            linha(&format!("Compasso, {rotulo}"), &n);
            println!("   {}", c.clone().linha_monitor(10.0));
            assert_eq!(n.rasgos, 0, "{rotulo}: o Compasso nunca rasga");
            assert!(n.trepidacao_ms < a.trepidacao_ms.min(v.trepidacao_ms), "{rotulo}: trepidação {:.2} contra {:.2}/{:.2}", n.trepidacao_ms, a.trepidacao_ms, v.trepidacao_ms);
            assert!(n.quadros <= n.mostrados + n.quadros / 50, "{rotulo}: quase nenhum quadro desperdiçado ({} de {})", n.quadros - n.mostrados, n.quadros);
            assert!(n.ocupado_pct < a.ocupado_pct, "{rotulo}: menos processador");
            assert!(c.total.repetidos == 0);
            if dedo { assert!(n.atraso_ms < v.atraso_ms, "{rotulo}: o dedo chega antes que no vsync=1"); }
        }
    }
    let (am, ap, ar) = toques(0, 7);
    let (vm, vp, vr) = toques(1, 7);
    let (nm, np, nr) = toques(2, 7);
    println!("{:<44} média {:>5.1} ms, pior {:>5.1} ms, rasgos {} de 400", "toque → tela, C22.9 (copia na hora)", am, ap, ar);
    println!("{:<44} média {:>5.1} ms, pior {:>5.1} ms, rasgos {} de 400", "toque → tela, C22.9 vsync=1", vm, vp, vr);
    println!("{:<44} média {:>5.1} ms, pior {:>5.1} ms, rasgos {} de 400", "toque → tela, Compasso (regra do feixe)", nm, np, nr);
    assert_eq!(nr, 0);
    assert!(nm < vm && np <= vp, "a regra do feixe responde antes que o vsync: {nm:.1} contra {vm:.1} ms");
    assert!(nm <= am + 2.5, "e quase como a cópia na hora (que rasga): {nm:.1} contra {am:.1} ms");
}
