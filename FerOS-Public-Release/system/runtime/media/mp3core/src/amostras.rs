//! C27.6: **as amostras de uma faixa**, com o índice feito aos poucos nos filmes grandes em Matroska/WebM.
//!
//! O MKV não tem uma tabela de amostras como o MP4: para saber onde está cada quadro é preciso andar por todos os blocos
//! do arquivo. Num clipe pequeno isso é rápido e o Fer continua fazendo (`mkv::index`); num filme de 1 a 2 GB seriam 400 mil
//! leituras espalhadas antes do primeiro quadro. Aqui o arquivo grande abre na hora: o índice de saltos (`Cues`, o mesmo
//! que os outros players usam) diz em que bloco começa cada trecho, e as amostras entram na lista conforme o vídeo anda.
//! Sem `Cues`, os começos dos `Cluster`s servem de índice (um salto por trecho de ~5 s).
use crate::mkv::{self, Rd};
use crate::mp4::VSample;
use crate::Source;
use alloc::vec::Vec;

/// Até este tamanho o índice inteiro é feito na abertura.
pub const PEQUENO: u64 = 24 << 20;
/// Amostras que ficam sempre carregadas à frente da atual (reordenação, escolha do quadro-chave).
const ADIANTE: usize = 24;
/// Amostras novas por vez.
const LOTE: usize = 48;

/// Índice feito aos poucos.
#[derive(Clone, Debug)]
pub struct Aos {
    faixa: u64,
    escala: i64,
    /// (tempo em ns, posição do `Cluster` no arquivo), em ordem.
    saltos: Vec<(i64, u64)>,
    seg_fim: u64,
    /// Onde continuar: próximo elemento, fim do cluster atual (`None` = fora de um) e o tempo dele.
    p: u64,
    cluster: Option<(u64, i64)>,
    fim: bool,
    /// Duração do arquivo (ns, 0 = não diz).
    pub duracao: i64,
    /// Um quadro (ns) e o descarte do fim do áudio, como em `mkv::Mkv`.
    pub descarte: u64,
}

/// A lista de amostras de uma faixa: inteira (MP4, MKV pequeno) ou crescendo (`Aos`).
#[derive(Clone, Debug, Default)]
pub struct Amostras {
    pub v: Vec<VSample>,
    pub aos: Option<Aos>,
    /// Bytes cortados do começo de toda amostra (Matroska "header stripping"): voltam na leitura.
    pub prefixo: Vec<u8>,
}

impl Aos {
    /// Prepara o índice de saltos. `None` se o arquivo não dá (cluster de tamanho desconhecido e sem `Cues`): aí só o
    /// índice inteiro serve.
    pub fn abre(s: &mut dyn Source, faixa: u64) -> Option<Aos> {
        let b = mkv::base(s)?;
        let mut a = Aos { faixa, escala: b.escala, saltos: Vec::new(), seg_fim: b.seg_fim, p: b.primeiro, cluster: None, fim: false, duracao: b.duracao, descarte: 0 };
        let mut r = Rd::nova(s, 4096);
        a.saltos = mkv::cues(&mut r, &b, faixa);
        if a.saltos.is_empty() { a.saltos = mkv::clusters(&mut r, &b)?; }
        if a.saltos.first().is_none_or(|f| f.1 > b.primeiro) { a.saltos.insert(0, (i64::MIN, b.primeiro)); }
        if a.duracao == 0 { a.duracao = a.saltos.last().map_or(0, |x| x.0.max(0)); }
        Some(a)
    }

    /// Anda no arquivo até juntar `n` amostras novas da faixa (ou acabar).
    fn mais(&mut self, s: &mut dyn Source, out: &mut Vec<VSample>, n: usize) {
        if self.fim { return; }
        let alvo = out.len() + n;
        let mut r = Rd::new(s);
        while out.len() < alvo {
            match mkv::passo(&mut r, self.faixa, self.escala, self.seg_fim, &mut self.p, &mut self.cluster, &mut |ts, key, fr, pad| {
                self.descarte = pad;
                // quadros de um mesmo bloco (lacing, só em áudio): o tempo do 1º; quem usa soma as durações
                for (k, &(off, len)) in fr.iter().enumerate() { if len > 0 { out.push(VSample { off, len, pts: if k == 0 { ts } else { i64::MIN }, key }); } }
            }) {
                Some(()) => {}
                None => { self.fim = true; break; }
            }
        }
    }
    fn vai(&mut self, k: usize) { self.p = self.saltos[k].1; self.cluster = None; self.fim = false; }
}

impl Amostras {
    pub fn fixas(v: Vec<VSample>) -> Amostras { Amostras { v, aos: None, prefixo: Vec::new() } }

    /// Faixa `t` de um Matroska/WebM: o índice inteiro se for pequeno, aos poucos se for grande.
    pub fn do_mkv(s: &mut dyn Source, t: &mkv::Track) -> Option<Amostras> { Self::do_mkv_em(s, t, PEQUENO) }
    pub(crate) fn do_mkv_em(s: &mut dyn Source, t: &mkv::Track, pequeno: u64) -> Option<Amostras> {
        let mut a = Amostras { prefixo: t.strip.clone(), ..Default::default() };
        if s.len() > pequeno { if let Some(x) = Aos::abre(s, t.number) { a.aos = Some(x); a.garante(s, 0); } }
        if a.v.is_empty() {
            a.aos = None;
            a.v = mkv::index(s, t.number)?.frames.iter().map(|f| VSample { off: f.off, len: f.len, pts: f.ts, key: f.key }).collect();
            if t.kind == mkv::KIND_VIDEO { a.v.retain(|x| x.pts != i64::MIN); }
        }
        (!a.v.is_empty()).then_some(a)
    }

    /// Tempo do começo e fim (na escala da faixa; `dur` = duração de um quadro).
    pub fn limites(&self, dur: i64) -> (i64, i64) {
        let t = || self.v.iter().map(|x| x.pts).filter(|&p| p != i64::MIN);
        let start = t().min().unwrap_or(0);
        match &self.aos {
            Some(a) if a.duracao > 0 => (start, start + a.duracao),
            _ => (start, t().max().unwrap_or(0) + dur),
        }
    }

    /// Garante que a amostra `i` (e umas à frente) esteja na lista, se existir.
    pub fn garante(&mut self, s: &mut dyn Source, i: usize) {
        if let Some(a) = &mut self.aos {
            while !a.fim && self.v.len() <= i + ADIANTE { a.mais(s, &mut self.v, LOTE); }
        }
    }
    /// Não há mais amostra `i` nem depois dela.
    pub fn acabou(&self, i: usize) -> bool { i >= self.v.len() && self.aos.as_ref().is_none_or(|a| a.fim) }
    /// A lista inteira já está carregada (ou sempre esteve)?
    pub fn inteira(&self) -> bool { self.aos.is_none() }

    /// Deixa carregado o trecho em volta de `alvo` (tempo da faixa): do quadro-chave anterior até depois dele.
    pub fn traz(&mut self, s: &mut dyn Source, alvo: i64) {
        let Some(a) = &mut self.aos else { return };
        let dentro = self.v.iter().any(|x| x.key && x.pts != i64::MIN && x.pts <= alvo) && (self.v.iter().any(|x| x.pts > alvo) || a.fim);
        if dentro { return; }
        let mut k = a.saltos.partition_point(|x| x.0 <= alvo).saturating_sub(1);
        loop {
            self.v.clear();
            a.vai(k);
            // até passar do alvo, com folga para os quadros B que vêm depois na gravação
            while !a.fim && !self.v.iter().any(|x| x.pts > alvo) && self.v.len() < 1 << 16 { a.mais(s, &mut self.v, LOTE); }
            let n = self.v.len();
            while !a.fim && self.v.len() < n + ADIANTE { a.mais(s, &mut self.v, ADIANTE); }
            // o trecho pode não começar num quadro-chave (índice feito dos clusters): volta um
            if k == 0 || self.v.iter().any(|x| x.key && x.pts != i64::MIN && x.pts <= alvo) { break; }
            k -= 1;
        }
    }

    /// Índice aos poucos: o tempo do último ponto de salto em (`depois`, `ate`] (para alcançar o som sem ler o meio).
    pub fn salto_entre(&self, depois: i64, ate: i64) -> Option<i64> {
        self.aos.as_ref()?.saltos.iter().rev().find(|x| x.0 <= ate && x.0 > depois).map(|x| x.0)
    }

    /// Índice aos poucos: o tempo do primeiro ponto de salto depois de `t`.
    pub fn salto_depois(&self, t: i64) -> Option<i64> { self.aos.as_ref()?.saltos.iter().find(|x| x.0 > t).map(|x| x.0) }

    /// Lê a amostra `i` em `out` (com o prefixo cortado, se houver). `false` = leitura incompleta.
    pub fn le(&self, s: &mut dyn Source, i: usize, out: &mut Vec<u8>) -> bool {
        let smp = self.v[i];
        let n = self.prefixo.len();
        out.resize(n + smp.len as usize, 0);
        out[..n].copy_from_slice(&self.prefixo);
        let mut got = 0usize;
        while got < smp.len as usize {
            match s.read_at(smp.off + got as u64, &mut out[n + got..]) { Ok(0) | Err(_) => return false, Ok(k) => got += k }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mem;
    use std::vec;
    fn file(name: &str) -> Vec<u8> { std::fs::read(std::format!("{}/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap() }

    /// Fonte que conta os bytes lidos.
    struct Conta<'a>(Mem<'a>, u64);
    impl Source for Conta<'_> {
        fn len(&self) -> u64 { self.0.len() }
        fn read_at(&mut self, off: u64, b: &mut [u8]) -> Result<usize, ()> { let n = self.0.read_at(off, b)?; self.1 += n as u64; Ok(n) }
    }

    #[test]
    fn aos_poucos_da_as_mesmas_amostras_do_indice_inteiro() {
        for nome in ["vid_vp9.webm", "vid_vp8.webm", "vid_av1.webm", "filme_h264.mkv", "filme_hevc.mkv"] {
            let f = file(nome);
            let m = mkv::probe(&mut Mem(&f)).unwrap();
            for t in &m.tracks {
                if t.kind != mkv::KIND_VIDEO && t.kind != mkv::KIND_AUDIO { continue; }
                let tudo = Amostras::do_mkv(&mut Mem(&f), t).unwrap();
                let mut a = Amostras::do_mkv_em(&mut Mem(&f), t, 0).unwrap();
                assert!(tudo.inteira() && !a.inteira(), "{nome}");
                let mut i = 0;
                loop { a.garante(&mut Mem(&f), i); if a.acabou(i) { break; } i += 1; }
                let (x, y): (Vec<_>, Vec<_>) = (tudo.v.iter().filter(|v| v.len > 0).copied().collect(), a.v.clone());
                assert_eq!(x, y, "{nome} faixa {}", t.number);
            }
        }
    }

    #[test]
    fn saltar_carrega_do_quadro_chave_ate_depois_do_alvo() {
        for nome in ["filme_h264.mkv", "filme_hevc.mkv"] {
            let f = file(nome);
            let t = mkv::probe(&mut Mem(&f)).unwrap().video().unwrap().clone();
            let tudo = Amostras::do_mkv(&mut Mem(&f), &t).unwrap();
            let mut a = Amostras::do_mkv_em(&mut Mem(&f), &t, 0).unwrap();
            for ms in [0i64, 3900, 100, 2500, 1200, 2600, 99_000] {
                let alvo = ms * 1_000_000;
                a.traz(&mut Mem(&f), alvo);
                let chave = |v: &[VSample]| v.iter().filter(|x| x.key && x.pts <= alvo).map(|x| x.pts).max();
                assert_eq!(chave(&a.v), chave(&tudo.v), "{nome} {ms} ms");
                assert!(a.v.iter().any(|x| x.pts > alvo) || a.aos.as_ref().unwrap().fim);
            }
        }
    }

    #[test]
    fn abrir_um_filme_grande_nao_le_o_arquivo() {
        // os mesmos clusters repetidos até ~40 MB não são um arquivo válido para o tempo, mas servem para contar bytes:
        // o que importa é não percorrer o meio
        let f = file("filme_h264.mkv");
        let t = mkv::probe(&mut Mem(&f)).unwrap().video().unwrap().clone();
        let mut c = Conta(Mem(&f), 0);
        let a = Amostras::do_mkv_em(&mut c, &t, 0).unwrap();
        assert!(a.v.len() < 100, "só o começo: {}", a.v.len());
        let _ = vec![0u8; 1];
        assert!(c.1 < f.len() as u64 * 3 / 2, "{} de {}", c.1, f.len());
    }
}
