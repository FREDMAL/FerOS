//! C22.10 — **Compasso**: o relógio de quadros único da interface (a parte pura, testável no host).
//!
//! Até a C22.9 só o vídeo seguia a varredura do painel (`vpace`). O resto da interface desenhava quando a volta do laço
//! passava por ali: animando, o laço não dormia (`wait = 0`) e desenhava várias vezes por varredura; o passo da animação
//! era o tempo da volta em ms (16, 17, 30…), não o instante em que o quadro aparece; a cópia ou esperava o vblank
//! inteiro (`vsync=1`) ou escrevia na hora e rasgava. O Compasso troca isso por UMA lógica, com um só modelo de tempo:
//!
//! 1. **Âncora da varredura.** O vblank é previsto pela linha do feixe (PIPEDSL, exata numa leitura), pelo contador de
//!    quadros lido sem girar (o instante da borda fica entre duas leituras; o colchete mais estreito vence) ou, sem
//!    hardware, por uma grade de 60 Hz pelo relógio.
//! 2. **Custo por área.** Duas retas com esquecimento: desenho ≈ a·passadas + b·Mpx e cópia ≈ c + d·Mpx, mais uma folga
//!    de dois desvios-padrão do resíduo. Um quadro grande depois de muitos pequenos é previsto grande (o Mutter usa o
//!    pior tempo recente sem olhar o tamanho, e o próprio comentário dele pede um "o próximo quadro vai ser pesado").
//! 3. **Prazo pela origem do quadro.** Um quadro por varredura, e o laço dorme entre eles. O quadro começa a tempo de
//!    ficar pronto no vblank alvo, com uma reserva para picos: pequena quando segue o dedo (lê o dedo perto da tela, como
//!    o prazo dinâmico do Mutter) e de até meia varredura na animação solta, que é calculada para o instante do alvo de
//!    qualquer jeito (começar antes não muda a imagem, e um pico de desenho cabe em vez de perder o vblank). Um
//!    compositor do Linux ou do Windows não sabe o que o cliente desenha; aqui a interface sabe.
//! 4. **Tempo do alvo.** A animação anda até o instante do vblank em que o quadro aparece: os passos são múltiplos
//!    exatos da varredura, sem o ruído do relógio de 1 ms nem do acordar. A entrada (rastro do dedo) fica no tempo real.
//! 5. **Cadência estável.** Se o quadro comum não cabe numa varredura, a cadência cai para 1 a cada 2 (ou 3, 4) com
//!    histerese, pelo custo típico e não por um pico, em vez de alternar 16/33 ms (a trepidação clássica); volta sozinha
//!    quando sobra folga e zera depois de meio segundo parada (não fica presa a 30 q/s).
//! 6. **Regra do feixe.** O framebuffer é um só (como no BeOS): escrever uma faixa enquanto o feixe passa por ela rasga.
//!    A faixa pode ser escrita AGORA se o feixe está acima dela e a escrita anda à frente dele, ou abaixo dela e a escrita
//!    acaba antes de ele voltar; senão espera só o feixe sair da faixa (não o vblank inteiro). E nunca aparece antes da
//!    varredura para a qual foi calculada.
//! 7. **Dano planejado pelo mesmo custo.** Retângulos de dano viram passadas de desenho; dois só se juntam quando o
//!    desenho junto custa menos que as duas passadas (custo fixo da passada contra custo por pixel, ambos aprendidos).
use alloc::string::String;
use alloc::vec::Vec;
#[allow(unused_imports)] // no host o f32 do std já tem `sqrt`
use crate::fmath::F32Ext;

/// Folga fixa somada à previsão (µs). A folga aprendida (dois desvios-padrão) cobre o resto (o Mutter soma 2 ms fixos).
pub const FOLGA_US: u64 = 600;
/// No máximo 1 quadro a cada tantas varreduras.
pub const MAX_DIVISOR: u32 = 4;
/// No máximo tantas passadas de desenho por quadro (o resto se junta).
pub const MAX_PASSADAS: usize = 4;
/// Parada mais que isto (µs) sem animação contínua: a cadência volta a 1 (não fica presa a 30 q/s).
const ZERA_CADENCIA_US: u64 = 500_000;

/// De onde vem a âncora da varredura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fonte {
    /// Sem hardware: grade pelo relógio do sistema (QEMU, contador parado).
    Relogio,
    /// Contador de quadros lido sem girar (colchete entre duas leituras).
    Contador,
    /// Linha do feixe (PIPEDSL): a fase exata numa leitura.
    Feixe,
}

impl Fonte {
    pub fn nome(self) -> &'static str { match self { Fonte::Relogio => "grade pelo relógio", Fonte::Contador => "contador de quadros", Fonte::Feixe => "linha do feixe" } }
}

/// Reta de custo y ≈ a·x1 + b·x2 (µs) por mínimos quadrados com esquecimento e um prior fraco, mais uma folga de dois
/// desvios-padrão do resíduo recente (~97% dos quadros cabem; um pico raro perde UM quadro em vez de a folga inteira
/// crescer até o pico e derrubar a cadência de todos os outros).
#[derive(Clone, Copy, Debug)]
pub struct Custo {
    s11: f32, s12: f32, s22: f32, s1y: f32, s2y: f32,
    a0: f32, b0: f32,
    a: f32, b: f32,
    /// Média e variância do resíduo recente (µs, µs²) e a folga que sai delas: cobre o que a reta não explica.
    r_med: f32,
    r_var: f32,
    pub excesso: f32,
    pub n: u32,
}

const ESQUECE: f32 = 0.94;
const PRIOR: f32 = 0.3;

impl Custo {
    pub const fn new(a0: f32, b0: f32) -> Custo { Custo { s11: 0.0, s12: 0.0, s22: 0.0, s1y: 0.0, s2y: 0.0, a0, b0, a: a0, b: b0, r_med: 0.0, r_var: 0.0, excesso: 0.0, n: 0 } }
    /// Previsão sem o excesso.
    pub fn reta(&self, x1: f32, x2: f32) -> f32 { (self.a * x1 + self.b * x2).max(0.0) }
    /// Previsão com o excesso (o que se usa para prazos).
    pub fn prever(&self, x1: f32, x2: f32) -> f32 { self.reta(x1, x2) + self.excesso.max(0.0) }
    pub fn coef(&self) -> (f32, f32) { (self.a, self.b) }
    pub fn observar(&mut self, x1: f32, x2: f32, y: f32) {
        if !(y.is_finite() && x1.is_finite() && x2.is_finite()) || y < 0.0 { return; }
        if self.n > 0 {
            let r = y - self.reta(x1, x2);
            const AL: f32 = 0.06;
            let d = r - self.r_med;
            self.r_med += AL * d;
            self.r_var = (1.0 - AL) * (self.r_var + AL * d * d);
            self.excesso = (self.r_med + 2.0 * self.r_var.max(0.0).sqrt()).max(0.0);
        }
        self.s11 = self.s11 * ESQUECE + x1 * x1;
        self.s12 = self.s12 * ESQUECE + x1 * x2;
        self.s22 = self.s22 * ESQUECE + x2 * x2;
        self.s1y = self.s1y * ESQUECE + x1 * y;
        self.s2y = self.s2y * ESQUECE + x2 * y;
        self.n = self.n.saturating_add(1);
        // (s11+k) a + s12 b = s1y + k a0 ; s12 a + (s22+k) b = s2y + k b0
        let (m11, m12, m22) = (self.s11 + PRIOR, self.s12, self.s22 + PRIOR);
        let (r1, r2) = (self.s1y + PRIOR * self.a0, self.s2y + PRIOR * self.b0);
        let det = m11 * m22 - m12 * m12;
        if det > 1e-6 {
            self.a = ((r1 * m22 - m12 * r2) / det).max(0.0);
            self.b = ((m11 * r2 - m12 * r1) / det).max(0.0);
        }
    }
}

/// Geometria vertical da varredura: linhas visíveis e total (com o vblank). Sem ela, 3% de vblank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Varredura { pub ativas: u32, pub total: u32 }

/// O que o próximo quadro vai desenhar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pedido {
    /// Megapixels a desenhar (soma das passadas) e quantas passadas.
    pub mpx: f32,
    pub passadas: u32,
    /// Toque/tecla sem animação correndo: começa já (a resposta vale mais que o compasso).
    pub imediato: bool,
    /// Animação contínua (a cadência estável vale para ela).
    pub continuo: bool,
    /// O conteúdo segue a entrada ao vivo (dedo arrastando): o quadro começa o mais TARDE possível, para ler o dedo
    /// perto da tela. Sem isso (animação solta, que é calculada para o instante do alvo de qualquer jeito), o quadro
    /// começa CEDO: o laço está livre, e um pico de desenho cabe na varredura inteira em vez de perder o vblank.
    pub entrada: bool,
}

/// A agenda de um quadro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plano {
    /// Quando começar a desenhar (µs do sistema).
    pub inicio: u64,
    /// O vblank em que o quadro aparece: o instante para o qual a animação é calculada.
    pub alvo: u64,
    /// Custo previsto (desenho + cópia + folgas), µs.
    pub previsto: u64,
    pub imediato: bool,
    pub continuo: bool,
}

/// Resposta da regra do feixe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feixe {
    /// Pode escrever já: o feixe não cruza a faixa durante a escrita.
    Agora,
    /// Esperar tantos µs (o feixe ainda vai passar pela faixa, ou a escrita não acabaria a tempo).
    Esperar(u64),
}

/// O que aconteceu com um quadro (para aprender e medir).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Medida {
    /// Começo real do desenho, fim do desenho, fim da cópia (µs do sistema).
    pub inicio: u64,
    pub fim_desenho: u64,
    pub fim_copia: u64,
    pub mpx: f32,
    pub passadas: u32,
    /// Megapixels escritos na tela e quanto se esperou pelo feixe (µs, fora do custo da cópia).
    pub mpx_copiados: f32,
    pub espera_feixe: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Contas {
    pub quadros: u32,
    /// Quadros que acabaram depois do vblank alvo (apareceram uma varredura depois).
    pub perdidos: u32,
    /// Quadros desenhados para a mesma varredura de outro (desperdício; o Compasso não deixa: deve ficar 0).
    pub repetidos: u32,
    pub passadas: u32,
    /// Esperas pela regra do feixe (quantas, µs somados) e cópias liberadas na hora.
    pub esperas_feixe: u32,
    pub espera_feixe_us: u64,
    pub livres_feixe: u32,
    /// Erro da previsão (real − previsto, µs): soma e pior.
    pub erro_soma: i64,
    pub erro_pior: i64,
    /// Acordar atrasado em relação ao início planejado (µs): pior.
    pub acordar_pior: u64,
}

impl Contas {
    pub fn somar(&mut self, o: &Contas) {
        self.quadros += o.quadros; self.perdidos += o.perdidos; self.repetidos += o.repetidos; self.passadas += o.passadas;
        self.esperas_feixe += o.esperas_feixe; self.espera_feixe_us += o.espera_feixe_us; self.livres_feixe += o.livres_feixe;
        self.erro_soma += o.erro_soma; self.erro_pior = self.erro_pior.max(o.erro_pior); self.acordar_pior = self.acordar_pior.max(o.acordar_pior);
    }
}

#[derive(Clone, Debug)]
pub struct Compasso {
    pub periodo_us: u64,
    pub fonte: Fonte,
    /// Um começo de vblank (µs) e a incerteza dele.
    ancora: u64,
    ancora_erro: u64,
    ancora_em: u64,
    /// Contador de quadros na âncora (para afinar o período por base longa).
    ancora_conta: Option<u32>,
    ultima_leitura: Option<(u32, u64)>,
    geo: Varredura,
    pub desenho: Custo,
    pub copia: Custo,
    /// Pior atraso recente do acordar em relação ao início planejado (µs, decaindo).
    acordar: f32,
    divisor: u32,
    acima: u32,
    abaixo: u32,
    alvo_ant: Option<u64>,
    /// O quadro agendado e ainda não desenhado: o alvo fica preso a ele (acordar 1 ms atrasado não empurra o quadro para
    /// a varredura seguinte, o que viraria uma perseguição sem fim).
    pendente: Option<Plano>,
    continuo_ate: u64,
    /// Relógio da animação (µs): monotônico, vai até o alvo do quadro que se desenha.
    anim: u64,
    pub janela: Contas,
    pub total: Contas,
}

impl Compasso {
    /// `periodo_us` nominal; `geo` = linhas ativas/total do modo (se o driver souber).
    pub fn new(periodo_us: u64, geo: Option<Varredura>) -> Compasso {
        let p = periodo_us.clamp(4_000, 50_000);
        let geo = geo.filter(|g| g.ativas > 0 && g.total > g.ativas).unwrap_or(Varredura { ativas: 1000, total: 1030 });
        Compasso {
            periodo_us: p, fonte: Fonte::Relogio, ancora: 0, ancora_erro: u64::MAX, ancora_em: 0, ancora_conta: None, ultima_leitura: None, geo,
            // priors: desenho ~0,8 ms por passada + 6 ms/Mpx; cópia 0,2 ms + 2 ms/Mpx (Surface Go, C22.9)
            desenho: Custo::new(800.0, 6_000.0), copia: Custo::new(200.0, 2_000.0),
            acordar: 0.0, divisor: 1, acima: 0, abaixo: 0, alvo_ant: None, pendente: None, continuo_ate: 0, anim: 0,
            janela: Contas::default(), total: Contas::default(),
        }
    }
    pub fn geometria(&self) -> Varredura { self.geo }
    pub fn set_geometria(&mut self, g: Varredura) { if g.ativas > 0 && g.total > g.ativas { self.geo = g; } }
    pub fn divisor(&self) -> u32 { self.divisor }
    pub fn ancora_erro_us(&self) -> u64 { if self.ancora == 0 { u64::MAX } else { self.ancora_erro } }
    /// Duração de uma linha da varredura em ns.
    fn linha_ns(&self) -> u64 { (self.periodo_us * 1000 / self.geo.total as u64).max(1) }

    // ───────────────────────── âncora ─────────────────────────

    /// Sem âncora ainda: a grade começa agora (sem hardware, qualquer fase serve).
    fn garantir_ancora(&mut self, now: u64) {
        if self.ancora == 0 { self.ancora = now.max(1); self.ancora_em = now; self.ancora_erro = self.periodo_us / 2; }
    }
    /// Incerteza da âncora agora: o erro de quando ela foi tomada mais a deriva possível (200 ppm do tempo passado).
    fn erro_agora(&self, now: u64) -> u64 {
        if self.ancora == 0 { return u64::MAX; }
        self.ancora_erro.saturating_add(now.saturating_sub(self.ancora_em) / 5_000)
    }
    fn reancorar(&mut self, borda: u64, erro: u64, now: u64, conta: Option<u32>, fonte: Fonte) {
        // período por base longa: mesma origem (contador), pelo menos 60 varreduras entre as duas âncoras
        if let (Some(c0), Some(c1)) = (self.ancora_conta, conta) {
            let n = c1.wrapping_sub(c0) as u64;
            if n >= 60 && n < 100_000 && borda > self.ancora && erro + self.ancora_erro < 400 {
                let p = (borda - self.ancora + n / 2) / n;
                if p * 50 > self.periodo_us * 49 && p * 50 < self.periodo_us * 51 { self.periodo_us = (self.periodo_us * 3 + p) / 4; }
            }
        }
        self.ancora = borda.max(1);
        self.ancora_erro = erro;
        self.ancora_em = now;
        if conta.is_some() || self.ancora_conta.is_none() { self.ancora_conta = conta; }
        self.fonte = fonte;
    }
    /// Uma leitura da linha do feixe `linha` no instante `now` (PIPEDSL: 0..ativas visível, ativas..total vblank).
    /// Dá o começo do vblank mais recente com o erro de uma linha. `conta` = contador lido junto (opcional).
    pub fn ver_feixe(&mut self, now: u64, linha: u32, conta: Option<u32>) {
        let t = self.geo.total;
        if linha >= t { return; }
        let desde = ((linha + t - self.geo.ativas) % t) as u64 * self.linha_ns() / 1000;
        let borda = now.saturating_sub(desde);
        self.reancorar(borda, 30, now, conta, Fonte::Feixe);
    }
    /// Uma leitura do contador de quadros (sem girar). Quando ele anda exatamente 1 entre duas leituras, a borda ficou
    /// entre elas: o meio do colchete vira âncora se for mais preciso que a atual.
    pub fn ver_contador(&mut self, now: u64, conta: u32) {
        let ant = self.ultima_leitura.replace((conta, now));
        let Some((c0, t0)) = ant else { return };
        if conta.wrapping_sub(c0) != 1 || now <= t0 { return; }
        let meio = (now - t0) / 2;
        let (borda, erro) = (t0 + meio, meio.max(1));
        if self.fonte == Fonte::Feixe && self.erro_agora(now) < 200 { return; }
        if erro < self.erro_agora(now) { self.reancorar(borda, erro, now, Some(conta), Fonte::Contador); }
    }
    /// Uma borda vista girando (a volta do vídeo da C22.9): o instante exato.
    pub fn ver_borda(&mut self, at: u64, conta: Option<u32>) {
        if self.fonte == Fonte::Feixe && self.erro_agora(at) < 200 { return; }
        self.reancorar(at, 40, at, conta, if conta.is_some() { Fonte::Contador } else { self.fonte });
    }

    /// Índice da varredura (relativo à âncora) cujo começo de vblank fica mais perto de `t`.
    fn idx(&self, t: u64) -> i64 {
        let p = self.periodo_us as i64;
        let d = t as i64 - self.ancora as i64;
        (d + p / 2).div_euclid(p)
    }
    fn vblank_de(&self, i: i64) -> u64 { (self.ancora as i64 + i * self.periodo_us as i64).max(0) as u64 }
    /// Primeiro começo de vblank em `t` ou depois.
    pub fn proximo_vblank(&self, t: u64) -> u64 {
        if self.ancora == 0 { return t; }
        let p = self.periodo_us as i64;
        let d = t as i64 - self.ancora as i64;
        self.vblank_de((d + p - 1).div_euclid(p))
    }
    /// Linha do feixe prevista em `t` (0..total; `ativas..total` = vblank).
    pub fn linha(&self, t: u64) -> u32 {
        if self.ancora == 0 { return 0; }
        let p = self.periodo_us as i64;
        let fase = (t as i64 - self.ancora as i64).rem_euclid(p) as u64;
        ((self.geo.ativas as u64 + fase * 1000 / self.linha_ns()) % self.geo.total as u64) as u32
    }

    // ───────────────────────── custo e prazo ─────────────────────────

    /// Quanto antes do vblank alvo o quadro precisa começar (µs): desenho + atraso do acordar + folga. A cópia não entra:
    /// ela começa no vblank (ou antes, onde o feixe não está) e corre à frente do feixe, que leva a varredura inteira
    /// para descer a tela; a regra do feixe garante.
    pub fn prever(&self, mpx: f32, passadas: u32) -> u64 {
        self.desenho.prever(passadas.max(1) as f32, mpx) as u64 + self.acordar.max(0.0) as u64 + FOLGA_US
    }
    /// Tempo previsto para escrever `mpx` na tela (µs).
    pub fn prever_copia(&self, mpx: f32) -> u64 { self.copia.prever(1.0, mpx) as u64 }
    /// Duração do vblank (µs).
    pub fn vblank_us(&self) -> u64 { (self.geo.total - self.geo.ativas) as u64 * self.linha_ns() / 1000 }
    /// Custos aprendidos para o planejador de dano: (µs por passada, µs por Mpx desenhado + copiado).
    pub fn custos_dano(&self) -> (f32, f32) {
        let (a, b) = self.desenho.coef();
        let (_, d) = self.copia.coef();
        (a, b + d)
    }

    /// Agenda o próximo quadro.
    pub fn planejar(&mut self, now: u64, p: Pedido) -> Plano {
        self.garantir_ancora(now);
        if p.continuo { self.continuo_ate = now + ZERA_CADENCIA_US; } else if now > self.continuo_ate && self.divisor > 1 { self.divisor = 1; self.acima = 0; self.abaixo = 0; }
        let previsto = self.prever(p.mpx, p.passadas);
        if p.imediato && !p.continuo {
            self.pendente = None;
            return Plano { inicio: now, alvo: self.proximo_vblank(now + previsto), previsto, imediato: true, continuo: false };
        }
        // já há um quadro agendado para um vblank ainda no futuro: o alvo fica; o início só pode vir mais cedo (trabalho
        // maior que o previsto), e se o laço acordou atrasado o quadro sai já, para o mesmo alvo
        if let Some(pd) = self.pendente.filter(|pd| now < pd.alvo && pd.continuo == p.continuo) {
            let inicio = pd.inicio.min(pd.alvo.saturating_sub(previsto)).max(now.min(pd.inicio));
            let pl = Plano { inicio, previsto: previsto.max(pd.previsto), ..pd };
            self.pendente = Some(pl);
            return pl;
        }
        let mut i = self.idx(self.proximo_vblank(now + previsto));
        if let Some(a) = self.alvo_ant {
            let ia = self.idx(a);
            if i <= ia { i = ia + 1; }
            // cadência estável: só nas varreduras múltiplas do divisor, contadas do alvo anterior
            let d = self.divisor as i64;
            if p.continuo && d > 1 { let k = (i - ia).rem_euclid(d); if k != 0 { i += d - k; } }
        }
        let alvo = self.vblank_de(i);
        // reserva para picos, do que sobra da varredura depois do desenho e da cópia: até meia varredura na animação solta
        // (a imagem não muda por começar antes) e até 1/4 com o dedo (cada ms a mais é atraso do dedo; medido no
        // `compasso_sim`: com 1/4 o dedo chega como no vsync=1 e trepida menos). O que sobrar vira espera curta na
        // regra do feixe, que não deixa o quadro aparecer antes do alvo
        let reserva = if !p.continuo { 0 } else { self.periodo_us.saturating_sub(previsto + self.prever_copia(p.mpx) + 1_000).min(if p.entrada { self.periodo_us / 4 } else { self.periodo_us / 2 }) };
        let mut inicio = alvo.saturating_sub(previsto + reserva).max(now);
        // com reserva, um sono curto não vale o atraso do acordar: começa já
        if reserva > 0 && inicio < now + 2_000 { inicio = now; }
        let pl = Plano { inicio, alvo, previsto, imediato: false, continuo: p.continuo };
        self.pendente = Some(pl);
        pl
    }

    /// Avança o relógio da animação e devolve o passo (s). `alvo` = o vblank do quadro que esta volta desenha; sem
    /// quadro, o relógio vai até agora (nunca volta: depois de um quadro ele espera o tempo real alcançar o alvo).
    pub fn passo_animacao(&mut self, now: u64, alvo: Option<u64>) -> f32 {
        let quer = alvo.map_or(now, |a| a.max(now));
        if self.anim == 0 { self.anim = quer; return 0.0; }
        let dt = quer.saturating_sub(self.anim);
        self.anim = self.anim.max(quer);
        dt as f32 / 1e6
    }
    /// Quanto o relógio da animação está à frente do tempo real (s): a entrada usa o tempo real.
    pub fn adiantamento(&self, now: u64) -> f32 { self.anim.saturating_sub(now) as f32 / 1e6 }

    /// Fim de um quadro: aprende os custos, mede e ajusta a cadência.
    pub fn quadro_feito(&mut self, plano: &Plano, m: &Medida) {
        self.pendente = None;
        let mut c = Contas { quadros: 1, passadas: m.passadas, ..Contas::default() };
        if !plano.imediato {
            let late = m.inicio.saturating_sub(plano.inicio);
            self.acordar = (self.acordar * 0.95).max(late.min(self.periodo_us) as f32);
            c.acordar_pior = late;
        }
        let desenho = m.fim_desenho.saturating_sub(m.inicio) as f32;
        let copia = m.fim_copia.saturating_sub(m.fim_desenho).saturating_sub(m.espera_feixe) as f32;
        self.desenho.observar(m.passadas.max(1) as f32, m.mpx, desenho);
        if m.mpx_copiados > 0.0 || copia > 0.0 { self.copia.observar(1.0, m.mpx_copiados, copia); }
        let err = m.fim_desenho.saturating_sub(m.inicio) as i64 + self.acordar as i64 - plano.previsto as i64 + FOLGA_US as i64;
        c.erro_soma = err;
        c.erro_pior = err;
        if m.espera_feixe > 0 { c.esperas_feixe = 1; c.espera_feixe_us = m.espera_feixe; } else { c.livres_feixe = 1; }
        // perdido: a cópia só começou depois do vblank do alvo (o feixe já descia a tela): o quadro sai uma varredura depois
        let inicio_copia = m.fim_desenho + m.espera_feixe;
        let perdido = !plano.imediato && inicio_copia > plano.alvo + self.vblank_us();
        if perdido { c.perdidos = 1; }
        if let Some(a) = self.alvo_ant { if !plano.imediato && self.idx(plano.alvo) <= self.idx(a) { c.repetidos = 1; } }
        // cadência: só a animação contínua, e pelo custo TÍPICO (a reta), não por um pico: um quadro lento de vez em quando
        // perde só ele; a cadência cai quando o quadro comum não cabe mais (3 seguidos) e volta quando sobra folga (12)
        if plano.continuo {
            let tipico = self.desenho.reta(m.passadas.max(1) as f32, m.mpx) + self.copia.reta(1.0, m.mpx_copiados) + self.acordar + FOLGA_US as f32;
            let d = self.divisor as f32;
            let p = self.periodo_us as f32;
            if tipico > d * p * 0.92 {
                self.abaixo = 0;
                self.acima += 1;
                if self.acima >= 3 && self.divisor < MAX_DIVISOR { self.divisor += 1; self.acima = 0; }
            } else {
                self.acima = 0;
                if self.divisor > 1 && tipico < (d - 1.0) * p * 0.75 {
                    self.abaixo += 1;
                    if self.abaixo >= 12 { self.divisor -= 1; self.abaixo = 0; }
                } else { self.abaixo = 0; }
            }
        }
        // o próximo alvo vem depois do vblank em que este quadro de fato apareceu
        // (a cópia que começa dentro do vblank ainda aparece naquela varredura: corre à frente do feixe)
        self.alvo_ant = Some(if perdido { self.proximo_vblank(inicio_copia.saturating_sub(self.vblank_us())) } else { plano.alvo });
        self.janela.somar(&c);
        self.total.somar(&c);
    }

    /// Um quadro agendado que não precisou desenhar nada (a animação andou sem mudar pixels): o próximo vai para o vblank
    /// seguinte (sem isso o laço giraria até o alvo passar).
    pub fn quadro_vazio(&mut self, plano: &Plano) {
        self.pendente = None;
        if !plano.imediato && self.alvo_ant.is_none_or(|a| self.idx(plano.alvo) > self.idx(a)) { self.alvo_ant = Some(plano.alvo); }
    }

    // ───────────────────────── regra do feixe ─────────────────────────

    /// Pode escrever as linhas `[y0, y1)` (da tela física) agora, levando `escrita_us`, sem rasgar e sem aparecer antes
    /// da varredura `alvo` (o quadro foi calculado para ela; `None` = o quanto antes, como a resposta a um toque)?
    /// O feixe é medido em linhas da varredura: `-V..0` é o vblank (acima da linha 0), `0..H` as linhas visíveis.
    /// Sem hardware (grade pelo relógio), ou com a fase incerta demais, não há feixe a respeitar: só o alvo.
    pub fn feixe(&self, now: u64, y0: u32, y1: u32, escrita_us: u64, alvo: Option<u64>) -> Feixe {
        if self.ancora == 0 || y1 <= y0 { return Feixe::Agora; }
        let p = self.periodo_us as i64;
        // a varredura que está sendo lida agora começou (vblank) em `v_cur`
        let i_cur = (now as i64 - self.ancora as i64).div_euclid(p);
        let alvo_i = alvo.map(|a| self.idx(a));
        // mais de uma varredura antes do alvo: espera até a varredura de antes dele
        if let Some(ai) = alvo_i { if ai > i_cur + 1 { return Feixe::Esperar(self.vblank_de(ai - 1).saturating_sub(now).max(1)); } }
        if self.fonte == Fonte::Relogio || self.erro_agora(now) > 300 {
            return match alvo_i { Some(ai) if ai > i_cur => Feixe::Esperar(self.vblank_de(ai).saturating_sub(now).max(1)), _ => Feixe::Agora };
        }
        let lns = self.linha_ns() as i64;
        let (hh, vv) = (self.geo.ativas as i64, (self.geo.total - self.geo.ativas) as i64);
        let (y0, y1) = (y0 as i64, (y1 as i64).min(hh));
        // margem: a incerteza da fase + 3 linhas do PIPEDSL + 3 do tempo entre a decisão e a primeira escrita
        let m = 6 + (self.erro_agora(now) as i64 * 1000) / lns;
        let w = escrita_us as i64 * 1000 / lns; // linhas que o feixe anda durante a escrita
        let l = self.linha(now) as i64;
        let b = if l >= hh { l - (hh + vv) } else { l };
        // em que varredura a faixa aparece: feixe acima = nesta (i_cur); feixe abaixo = na seguinte
        let cedo = |vis: i64| alvo_i.is_some_and(|ai| vis < ai);
        // feixe ACIMA da faixa: a escrita começa à frente dele e chega ao fim da faixa antes dele
        if b < y0 - m && b + w + m < y1 && !cedo(i_cur) { return Feixe::Agora; }
        // feixe ABAIXO da faixa: a escrita acaba antes de ele dar a volta e chegar de novo à faixa
        if b >= y1 + m && !cedo(i_cur + 1) {
            let volta = (hh - b) + (y0 - m + vv).max(0);
            if w < volta { return Feixe::Agora; }
        }
        // espera o feixe sair da faixa por baixo (a faixa aparece na seguinte); se a faixa vai até o fim da tela, ou se
        // aparecer na seguinte ainda é cedo, espera a volta (o vblank)
        let alvo_l = if y1 + m < hh && !cedo(i_cur + 1) && b < y1 + m { y1 + m } else { hh };
        let d = (alvo_l - b).rem_euclid(hh + vv).max(1);
        Feixe::Esperar((d * lns / 1000) as u64)
    }

    // ───────────────────────── dano ─────────────────────────

    /// Linha para o Monitor (e o `desempenho-agora.txt`) com a janela desde a última leitura.
    pub fn linha_monitor(&mut self, segundos: f32) -> String {
        let j = core::mem::take(&mut self.janela);
        let s = segundos.max(0.001);
        let (a, b) = self.desenho.coef();
        let (_, d) = self.copia.coef();
        let erro = if self.ancora == 0 { String::from("sem âncora") } else if self.ancora_erro < 1000 { alloc::format!("±{} µs", self.ancora_erro) } else { alloc::format!("±{:.1} ms", self.ancora_erro as f32 / 1000.0) };
        alloc::format!(
            "Compasso: {} ({}, {:.2} Hz) · {:.0} q/s, 1 a cada {} varredura(s) · perdidos {} · repetidos {} · passadas {} · feixe: {} livres, {} esperas ({:.1} ms) · previsão {:+.1} ms (pior {:+.1}) · acordar pior {:.1} ms · custo {:.1} ms/passada + {:.1} ms/Mpx",
            self.fonte.nome(), erro, 1e6 / self.periodo_us as f32, j.quadros as f32 / s, self.divisor, j.perdidos, j.repetidos, j.passadas,
            j.livres_feixe, j.esperas_feixe, j.espera_feixe_us as f32 / 1000.0,
            if j.quadros > 0 { j.erro_soma as f32 / j.quadros as f32 / 1000.0 } else { 0.0 }, j.erro_pior as f32 / 1000.0,
            j.acordar_pior as f32 / 1000.0, a / 1000.0, (b + d) / 1000.0)
    }
}

/// Retângulo de dano `(x0, y0, x1, y1)` em pixels (meio aberto).
pub type Ret = (i32, i32, i32, i32);

fn area(r: Ret) -> f32 { ((r.2 - r.0).max(0) as f32) * ((r.3 - r.1).max(0) as f32) }
fn uniao(a: Ret, b: Ret) -> Ret { (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)) }

/// Planeja as passadas de desenho: junta dois retângulos quando desenhar a união custa menos que desenhá-los separados
/// (`passada_us` por passada, `mpx_us` por Mpx), e junta à força até sobrarem `MAX_PASSADAS`. Retângulos vazios somem.
pub fn planejar_dano(rets: &[Ret], passada_us: f32, mpx_us: f32, out: &mut Vec<Ret>) {
    out.clear();
    out.extend(rets.iter().copied().filter(|r| r.2 > r.0 && r.3 > r.1));
    let k = mpx_us.max(1.0) / 1e6;
    let a = passada_us.max(1.0);
    loop {
        if out.len() < 2 { return; }
        // o par cuja união mais economiza (ou menos piora)
        let mut best: Option<(usize, usize, f32)> = None;
        for i in 0..out.len() {
            for j in i + 1..out.len() {
                let (ri, rj) = (out[i], out[j]);
                let ganho = (2.0 * a + k * (area(ri) + area(rj))) - (a + k * area(uniao(ri, rj)));
                if best.is_none_or(|b| ganho > b.2) { best = Some((i, j, ganho)); }
            }
        }
        let (i, j, ganho) = best.unwrap();
        if ganho < 0.0 && out.len() <= MAX_PASSADAS { return; }
        let u = uniao(out[i], out[j]);
        out.swap_remove(j);
        out[i] = u;
    }
}

/// Faixas de linhas `[y0, y1)` cobertas pelos retângulos, ordenadas e sem sobreposição.
pub fn faixas(rets: &[Ret], out: &mut Vec<(usize, usize)>) {
    out.clear();
    let mut v: Vec<(usize, usize)> = rets.iter().filter(|r| r.3 > r.1).map(|r| (r.1.max(0) as usize, r.3.max(0) as usize)).collect();
    v.sort_unstable();
    for (a, z) in v {
        match out.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(z),
            _ => out.push((a, z)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const P: u64 = 16_667;
    const GEO: Varredura = Varredura { ativas: 1200, total: 1235 };

    fn rng(s: &mut u64) -> u64 { *s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); *s >> 33 }

    #[test]
    fn a_linha_do_feixe_da_a_fase_exata_e_preve_a_varredura() {
        let mut c = Compasso::new(P, Some(GEO));
        // vblank real começa em 1_000_000; linha 600 é metade das ativas
        let lns = P * 1000 / 1235;
        let t = 1_000_000 + (35 + 600) * lns / 1000;
        c.ver_feixe(t, 600, None);
        assert_eq!(c.fonte, Fonte::Feixe);
        let v = c.proximo_vblank(t);
        assert!((v as i64 - (1_000_000 + P) as i64).abs() <= 20, "próximo vblank {v}");
        assert!((599..=601).contains(&c.linha(t)), "linha {}", c.linha(t));
        assert!(c.linha(1_000_000 + 10) >= 1200, "logo depois do começo do vblank o feixe está no vblank");
    }

    #[test]
    fn o_contador_lido_sem_girar_aperta_a_ancora_pelo_colchete_mais_estreito() {
        let mut c = Compasso::new(P, Some(GEO));
        let borda0 = 500_000u64;
        let mut st = 7u64;
        let mut t = 400_000u64;
        // laço acordando em instantes irregulares (1..9 ms): lê o contador a cada volta
        while t < 3_000_000 {
            let n = if t < borda0 { 0 } else { ((t - borda0) / P + 1) as u32 };
            c.ver_contador(t, n);
            t += 1_000 + rng(&mut st) % 8_000;
        }
        assert_eq!(c.fonte, Fonte::Contador);
        // a borda prevista fica perto de uma borda real
        let v = c.proximo_vblank(3_000_000);
        let fase = (v - borda0) % P;
        let fase = fase.min(P - fase);
        assert!(fase < 1_200, "erro de fase {fase} µs (âncora ±{})", c.ancora_erro_us());
    }

    #[test]
    fn custo_aprende_pela_area_e_preve_o_quadro_grande_depois_de_muitos_pequenos() {
        let mut k = Custo::new(800.0, 6000.0);
        // máquina real: 1,2 ms por passada + 4 ms/Mpx
        for i in 0..40 { let mpx = if i % 10 == 0 { 2.16 } else { 0.03 }; k.observar(1.0, mpx, 1200.0 + 4000.0 * mpx); }
        for _ in 0..30 { k.observar(1.0, 0.03, 1200.0 + 4000.0 * 0.03); }
        let (a, b) = k.coef();
        assert!((a - 1200.0).abs() < 150.0 && (b - 4000.0).abs() < 600.0, "a {a} b {b}");
        let grande = k.prever(1.0, 2.16);
        assert!(grande > 9000.0, "o quadro inteiro continua previsto grande depois de 30 pequenos: {grande}");
    }

    #[test]
    fn o_prazo_comeca_o_mais_tarde_possivel_e_um_quadro_por_varredura() {
        let mut c = Compasso::new(P, Some(GEO));
        c.ver_feixe(1_000_000 + 35 * P / 1235, 0, None); // vblank em 1_000_000
        let mut alvos = Vec::new();
        let mut now = 1_001_000u64;
        for _ in 0..20 {
            let pl = c.planejar(now, Pedido { mpx: 0.5, passadas: 1, imediato: false, continuo: true, entrada: true });
            assert!(pl.inicio >= now && pl.inicio + pl.previsto <= pl.alvo + 1);
            assert!(pl.alvo - pl.inicio < P, "não começa uma varredura inteira antes");
            let m = Medida { inicio: pl.inicio, fim_desenho: pl.inicio + 3_000, fim_copia: pl.inicio + 4_000, mpx: 0.5, passadas: 1, mpx_copiados: 0.5, espera_feixe: 0 };
            c.quadro_feito(&pl, &m);
            alvos.push(pl.alvo);
            now = m.fim_copia + 300; // o laço volta logo: não pode gerar outro quadro para o mesmo vblank
        }
        assert!(alvos.windows(2).all(|w| w[1] - w[0] == P || w[1] - w[0] == P + 1 || w[1] - w[0] == P - 1), "{alvos:?}");
        assert_eq!(c.total.repetidos, 0);
        assert_eq!(c.total.perdidos, 0);
    }

    #[test]
    fn quadro_pesado_vira_cadencia_estavel_e_volta_quando_sobra_folga() {
        let mut c = Compasso::new(P, Some(GEO));
        c.ver_feixe(1_000_000 + 35 * P / 1235, 0, None);
        let mut now = 1_001_000u64;
        let mut passos = Vec::new();
        let mut ant: Option<u64> = None;
        // custo oscilando em volta de uma varredura (15..19 ms): sem a regra, alternaria 1 e 2 varreduras
        let mut st = 3u64;
        for i in 0..200 {
            let custo = if i < 120 { 15_000 + rng(&mut st) % 4_000 } else { 4_000 };
            let pl = c.planejar(now, Pedido { mpx: 2.16, passadas: 1, imediato: false, continuo: true, entrada: true });
            let fim = pl.inicio.max(now) + custo;
            let m = Medida { inicio: pl.inicio.max(now), fim_desenho: fim - 2_000, fim_copia: fim, mpx: 2.16, passadas: 1, mpx_copiados: 2.16, espera_feixe: 0 };
            c.quadro_feito(&pl, &m);
            if let Some(a) = ant { if i > 20 { passos.push(((pl.alvo - a + P / 2) / P) as u32); } }
            ant = Some(pl.alvo);
            now = fim + 200;
        }
        let pesado = &passos[10..95];
        // nunca alterna com 1 varredura (a trepidação); um quadro perdido de vez em quando aparece como 3
        assert!(pesado.iter().all(|&k| k >= 2), "cadência estável: {pesado:?}");
        assert!(pesado.iter().filter(|&&k| k == 2).count() * 100 >= pesado.len() * 95, "{pesado:?}");
        assert!(passos[passos.len() - 20..].iter().all(|&k| k == 1), "voltou a 60 q/s: {:?}", &passos[passos.len() - 20..]);
    }

    #[test]
    fn a_animacao_anda_ate_o_alvo_e_a_entrada_fica_no_tempo_real() {
        let mut c = Compasso::new(P, None);
        assert_eq!(c.passo_animacao(1_000, None), 0.0);
        let dt = c.passo_animacao(5_000, Some(1_000 + P));
        assert!((dt - P as f32 / 1e6).abs() < 1e-6);
        assert!((c.adiantamento(5_000) - (P as f32 - 4_000.0) / 1e6).abs() < 1e-6);
        assert_eq!(c.passo_animacao(9_000, None), 0.0, "volta sem quadro antes do alvo: o relógio não anda para trás");
        let dt = c.passo_animacao(20_000, Some(1_000 + 2 * P));
        assert!((dt - P as f32 / 1e6).abs() < 1e-6, "o passo seguinte é uma varredura exata: {dt}");
    }

    /// Simula o feixe de verdade e confere que nunca se escreve uma faixa enquanto ele passa por ela.
    #[test]
    fn regra_do_feixe_nunca_deixa_o_feixe_cruzar_a_escrita() {
        let mut c = Compasso::new(P, Some(GEO));
        let base = 2_000_000u64;
        let lns = P * 1000 / 1235;
        c.ver_feixe(base + 35 * lns / 1000, 0, None); // vblank em base
        let real_linha = |t: u64| -> i64 { (((t - base) % P) * 1000 / lns) as i64 }; // 0..1235 a partir do vblank
        let mut st = 11u64;
        let mut livres = 0;
        for _ in 0..4000 {
            let y0 = (rng(&mut st) % 1200) as u32;
            let y1 = (y0 + 1 + (rng(&mut st) % 400) as u32).min(1200);
            let w = 100 + rng(&mut st) % 3_000; // µs de escrita
            let t = base + P * 3 + rng(&mut st) % (P * 5);
            let mut now = t;
            let mut n = 0;
            loop {
                match c.feixe(now, y0, y1, w, None) { Feixe::Agora => break, Feixe::Esperar(us) => { now += us; n += 1; assert!(n < 4, "espera sem fim"); } }
            }
            if now == t { livres += 1; }
            // escritor: linha y0 + (y1-y0)·τ/w; feixe real (linhas ativas = fase - 35)
            for k in 0..=20u64 {
                let tau = w * k / 20;
                let wr = y0 as i64 + (y1 - y0) as i64 * k as i64 / 20;
                let b = real_linha(now + tau) - 35; // <0 = vblank
                // com a faixa pela metade, o feixe nunca pode estar DENTRO dela à frente do escritor (leria linhas
                // velhas depois de ter lido novas, ou o contrário: o rasgo)
                if k > 0 && k < 20 { assert!(!(b >= wr && b < y1 as i64), "rasgo: faixa {y0}..{y1}, escrita {w} µs, feixe {b}, escritor {wr}"); }
                // e, se começou com o feixe dentro da faixa, também é rasgo
                if k == 0 { assert!(!(b >= y0 as i64 && b < y1 as i64), "feixe dentro da faixa {y0}..{y1} no começo: {b}"); }
            }
            // e a faixa toda aparece numa varredura só: se o feixe estava abaixo, ele não volta à faixa antes do fim
            let b0 = real_linha(now) - 35;
            if b0 >= y1 as i64 {
                let volta = (P - (now - base) % P) + (y0 as u64) * lns / 1000 + 35 * lns / 1000;
                assert!(w < volta, "a escrita acabaria depois de o feixe voltar à faixa");
            }
        }
        assert!(livres > 2000, "a maioria das faixas pequenas sai sem esperar: {livres}");
        // tela inteira: só no vblank
        let meio = base + P * 10 + P / 2;
        assert!(matches!(c.feixe(meio, 0, 1200, 3_000, None), Feixe::Esperar(_)));
        assert_eq!(c.feixe(base + P * 10 + 100, 0, 1200, 3_000, None), Feixe::Agora, "no vblank a cópia inteira corre à frente do feixe");
        // com alvo: nunca aparece antes dele
        let alvo = base + P * 12;
        let mut now = base + P * 10 + 100;
        let mut passos = 0;
        while let Feixe::Esperar(us) = c.feixe(now, 0, 1200, 3_000, Some(alvo)) { now += us; passos += 1; assert!(passos < 6); }
        assert!(now >= alvo && now < alvo + 400, "a cópia inteira sai no vblank do alvo: {}", now as i64 - alvo as i64);
        // faixa pequena no alto: pode sair na varredura de antes, com o feixe já abaixo dela (aparece no alvo)
        let mut now = base + P * 11 + P / 2;
        while let Feixe::Esperar(us) = c.feixe(now, 10, 40, 200, Some(alvo)) { now += us; }
        assert!(now < alvo, "faixa do alto escrita antes do vblank do alvo, atrás do feixe");
    }

    #[test]
    fn sem_hardware_o_feixe_nao_segura_nada() {
        let mut c = Compasso::new(P, None);
        c.planejar(1_000, Pedido { mpx: 1.0, passadas: 1, imediato: false, continuo: false, entrada: false });
        assert_eq!(c.feixe(5_000, 0, 768, 5_000, None), Feixe::Agora);
    }

    #[test]
    fn dano_junta_o_que_esta_perto_e_separa_o_que_esta_longe() {
        let mut out = Vec::new();
        // canto da bateria em cima e barra do vídeo embaixo, em 1800x1200; 1 ms por passada, 6 ms/Mpx
        planejar_dano(&[(900, 0, 1800, 32), (0, 1100, 1800, 1140)], 1000.0, 6000.0, &mut out);
        assert_eq!(out.len(), 2, "longe: duas passadas pequenas {out:?}");
        // dois retângulos colados: uma passada
        planejar_dano(&[(900, 0, 1800, 32), (0, 0, 900, 32)], 1000.0, 6000.0, &mut out);
        assert_eq!(out, vec![(0, 0, 1800, 32)]);
        // passada cara: junta mesmo longe
        planejar_dano(&[(0, 0, 10, 10), (100, 100, 110, 110)], 50_000.0, 6000.0, &mut out);
        assert_eq!(out.len(), 1);
        // nunca mais que MAX_PASSADAS
        let muitos: Vec<Ret> = (0..12).map(|i| (i * 150, i * 100, i * 150 + 5, i * 100 + 5)).collect();
        planejar_dano(&muitos, 1.0, 6000.0, &mut out);
        assert!(out.len() <= MAX_PASSADAS);
        for r in &muitos { assert!(out.iter().any(|o| o.0 <= r.0 && o.1 <= r.1 && o.2 >= r.2 && o.3 >= r.3), "{r:?} coberto"); }
        let mut f = Vec::new();
        faixas(&[(0, 50, 10, 60), (0, 0, 10, 10), (5, 55, 9, 70)], &mut f);
        assert_eq!(f, vec![(0, 10), (50, 70)]);
    }
}
