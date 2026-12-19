//! C27.6: o lado de **controle** do HEVC por hardware: lê SPS/PPS e os cabeçalhos de fatia de uma unidade de acesso, calcula
//! a ordem (POC), o conjunto de referências e as listas, e entrega um [`Plano`] que o `gen9::hevc` transforma em comandos
//! do HCP. A leitura dos cabeçalhos e o DPB são os do decodificador por software (`filmcraft-hevc`), que os testes conferem
//! quadro a quadro com o ffmpeg: os dois caminhos não têm como discordar sobre quem é referência de quem.
//!
//! Aqui um quadro é o número da superfície. Um quadro que falta (arquivo estragado) vira o vizinho mais próximo, nunca uma
//! superfície que ninguém escreveu.
use alloc::sync::Arc;
use alloc::vec::Vec;
use filmcraft_hevc::dpb::{build_ref_lists, Dpb, Marking, OutputMeta, PocState, Ref};
use filmcraft_hevc::params::{Pps, Sps};
use filmcraft_hevc::slice::{nal_type, NalHeader, SliceHeader};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error { Bitstream, Unsupported(&'static str) }
fn erro(e: filmcraft_hevc::Error) -> Error {
    match e { filmcraft_hevc::Error::Unsupported(_) => Error::Unsupported("HEVC com ferramentas que a GPU deste aparelho não decodifica"), _ => Error::Bitstream }
}

/// Uma fatia: cabeçalho, listas de referência (superfície, POC, longo prazo) e onde a NAL está no bitstream do plano.
pub struct Fatia { pub sh: SliceHeader, pub listas: [Vec<Ref<usize>>; 2], pub pos: u32, pub tam: u32 }

pub struct Plano {
    pub sps: Arc<Sps>, pub pps: Arc<Pps>, pub poc: i32, pub irap: bool,
    /// Aparece na tela (`pic_output_flag`).
    pub mostra: bool,
    pub fatias: Vec<Fatia>,
    /// As referências da imagem, sem repetir (no máximo 8): a posição é o número que o HCP usa.
    pub refs: Vec<Ref<usize>>,
    /// As NALs das fatias, como vieram (com o cabeçalho e os bytes de escape), cada uma alinhada a 64 bytes.
    pub bitstream: Vec<u8>,
    /// Referências que faltavam e foram trocadas pela vizinha.
    pub faltavam: u32,
}

pub struct Sessao { sps: Vec<Option<Arc<Sps>>>, pps: Vec<Option<Arc<Pps>>>, dpb: Dpb<usize>, poc: PocState, primeira: bool, fim_seq: bool, pula_rasl: bool }
impl Default for Sessao { fn default() -> Self { Sessao { sps: alloc::vec![None; 16], pps: alloc::vec![None; 64], dpb: Dpb::default(), poc: PocState::default(), primeira: true, fim_seq: false, pula_rasl: false } } }

const FALTA: usize = usize::MAX;

/// Tira os bytes de escape (00 00 03).
fn limpa(d: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(d.len());
    let mut z = 0;
    for &b in d { if z >= 2 && b == 3 { z = 0; continue; } z = if b == 0 { z + 1 } else { 0 }; v.push(b); }
    v
}
/// As NALs de parâmetros do `hvcC` e o tamanho do prefixo das amostras.
pub fn hvcc(c: &[u8]) -> Option<(Vec<&[u8]>, usize)> {
    if c.len() < 23 || c[0] != 1 { return None; }
    let (mut v, mut o) = (Vec::new(), 23);
    for _ in 0..c[22] {
        let n = u16::from_be_bytes([*c.get(o + 1)?, *c.get(o + 2)?]);
        o += 3;
        for _ in 0..n { let l = u16::from_be_bytes([*c.get(o)?, *c.get(o + 1)?]) as usize; o += 2; v.push(c.get(o..o + l)?); o += l; }
    }
    Some((v, (c[21] & 3) as usize + 1))
}
/// Nenhum quadro usa este como referência? (a fila atrasada o pula). Só vale com uma subcamada temporal.
pub fn nonref(nals: &[&[u8]]) -> bool {
    let mut t = nals.iter().filter_map(|n| n.first().map(|b| (b >> 1) & 63)).filter(|&t| t < 32).peekable();
    t.peek().is_some() && t.all(|t| t <= nal_type::RSV_VCL_N14 && t % 2 == 0)
}

impl Sessao {
    pub fn novo() -> Sessao { Sessao::default() }
    /// O primeiro SPS recebido (tamanho, profundidade, DPB).
    pub fn sps(&self) -> Option<&Arc<Sps>> { self.sps.iter().flatten().next() }
    /// Salto: esquece as referências (os parâmetros ficam).
    pub fn zera(&mut self) { self.dpb.clear(); self.poc = PocState::default(); self.primeira = true; self.fim_seq = false; self.pula_rasl = false; }
    /// A superfície está presa como referência?
    pub fn usa(&self, s: usize) -> bool { self.dpb.entries.iter().any(|e| e.frame == s && e.marking != Marking::Unused) }
    /// SPS ou PPS do contêiner (ou no meio do fluxo).
    pub fn param(&mut self, nal: &[u8]) -> Result<(), Error> {
        let h = NalHeader::parse(nal).map_err(erro)?;
        match h.nal_type {
            nal_type::SPS => { let s = Sps::parse(&limpa(&nal[2..])).map_err(erro)?; let i = s.id as usize; self.sps[i] = Some(Arc::new(s)); }
            nal_type::PPS => { let p = Pps::parse(&limpa(&nal[2..])).map_err(erro)?; let i = p.id as usize; self.pps[i] = Some(Arc::new(p)); }
            _ => {}
        }
        Ok(())
    }

    /// Uma unidade de acesso (uma imagem), que vai ser escrita na superfície `alvo`. `Ok(None)` = nada a decodificar (só
    /// parâmetros, ou um quadro que dependia do trecho antes do ponto de salto).
    pub fn imagem(&mut self, nals: &[&[u8]], alvo: usize) -> Result<Option<Plano>, Error> {
        let mut pl: Option<Plano> = None;
        let mut rps = Default::default();
        let mut anterior: Option<SliceHeader> = None;
        for nal in nals {
            if nal.len() < 3 { continue; }
            let h = NalHeader::parse(nal).map_err(erro)?;
            if h.layer_id != 0 { continue; }
            match h.nal_type {
                nal_type::SPS | nal_type::PPS => { self.param(nal)?; continue; }
                nal_type::EOS | nal_type::EOB => { self.fim_seq = true; continue; }
                0..=9 | 16..=21 => {}
                _ => continue,
            }
            if h.is_rasl() && (self.pula_rasl || self.primeira) && pl.is_none() { continue; }
            // o cabeçalho cabe no começo da NAL: não precisa limpar os escapes do quadro inteiro
            let rbsp = limpa(&nal[2..nal.len().min(8192)]);
            let (spss, ppss) = (&self.sps, &self.pps);
            let (sh, pps, sps) = SliceHeader::parse(&rbsp, h, |id| {
                let falta = || filmcraft_hevc::Error::MissingParameterSet(Default::default());
                let pps = ppss[id as usize].as_ref().ok_or_else(falta)?;
                Ok((pps.clone(), spss[pps.sps_id as usize].as_ref().ok_or_else(falta)?.clone()))
            }, anterior.as_ref()).map_err(erro)?;
            sps.check_supported().map_err(erro)?;
            pps.check_supported().map_err(erro)?;
            if sh.first_slice_segment_in_pic {
                if pl.is_some() { return Err(Error::Bitstream); } // duas imagens numa amostra
                let sem_rasl = h.is_irap() && (h.is_idr() || h.is_bla() || self.primeira || self.fim_seq);
                if h.is_irap() { self.pula_rasl = sem_rasl; }
                let lsb = sps.max_poc_lsb();
                let poc = self.poc.compute(&sh, lsb, sem_rasl);
                self.dpb.max_dec_pic_buffering = sps.max_dec_pic_buffering as usize;
                self.dpb.max_num_reorder = 16; // a ordem de exibição é do serviço (tempo do contêiner), não daqui
                let antes: Vec<(usize, i32)> = self.dpb.entries.iter().filter(|e| e.marking != Marking::Unused).map(|e| (e.frame, e.poc)).collect();
                let mut r = self.dpb.apply_rps(&sh, poc, lsb, sem_rasl, &mut |_| FALTA).map_err(erro)?;
                let mut faltavam = 0;
                for x in r.st_curr_before.iter_mut().chain(r.st_curr_after.iter_mut()).chain(r.lt_curr.iter_mut()) {
                    if x.frame == FALTA {
                        x.frame = antes.iter().min_by_key(|a| (a.1 - x.poc).unsigned_abs()).ok_or(Error::Bitstream)?.0;
                        faltavam += 1;
                    }
                }
                self.dpb.bump_before_decode(&mut Vec::new()); // tira as que ninguém mais usa
                let mut refs: Vec<Ref<usize>> = Vec::new();
                for x in r.st_curr_before.iter().chain(&r.st_curr_after).chain(&r.lt_curr) { if !refs.iter().any(|y| y.frame == x.frame && y.poc == x.poc) { refs.push(x.clone()); } }
                if refs.len() > 8 { return Err(Error::Unsupported("HEVC com mais de 8 referências numa imagem")); }
                pl = Some(Plano { mostra: sh.pic_output && !(h.is_rasl() && self.pula_rasl), irap: h.is_irap(), sps: sps.clone(), pps: pps.clone(), poc, fatias: Vec::new(), refs, bitstream: Vec::new(), faltavam });
                rps = r;
                self.primeira = false;
                self.fim_seq = false;
                self.poc.update(&sh, poc);
            }
            let Some(p) = pl.as_mut() else { return Err(Error::Bitstream) };
            if !Arc::ptr_eq(&p.pps, &pps) { return Err(Error::Bitstream); }
            let listas = build_ref_lists(&sh, &rps).map_err(erro)?;
            let pos = p.bitstream.len().div_ceil(64) * 64;
            p.bitstream.resize(pos, 0);
            p.bitstream.extend_from_slice(nal);
            if !sh.dependent { anterior = Some(sh.clone()); }
            p.fatias.push(Fatia { sh, listas, pos: pos as u32, tam: nal.len() as u32 });
        }
        if let Some(p) = &pl {
            let meta = OutputMeta { pts: 0, key: p.irap, crop: (0, 0, 0, 0), full_range: false, colour_primaries: 2, transfer_characteristics: 2, matrix_coefficients: 2, sar: (0, 0), bit_depth: p.sps.bit_depth_luma, draft: false };
            self.dpb.insert(alvo, p.poc, false, Arc::new(meta), &mut Vec::new());
        }
        Ok(pl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::string::String;

    /// As superfícies e os POCs que o plano escolhe, com um DPB de mentira: toda referência já foi decodificada, e a
    /// ordem de exibição sai igual à do contêiner.
    #[test]
    fn o_plano_so_usa_superficies_ja_escritas_e_segue_a_ordem_do_arquivo() {
        for nome in ["vid_hevc.mp4", "vid_hevc10.mp4", "vid_hevcopen.mp4"] {
            let d = std::fs::read(std::format!("{}/../mp3core/testdata/{nome}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let t = mp3core::mp4::open_video(&mut mp3core::Mem(&d)).unwrap();
            let (pars, nl) = hvcc(&t.hevc).unwrap();
            let mut s = Sessao::novo();
            for p in pars { s.param(p).unwrap(); }
            let mut dono: Vec<Option<i32>> = std::vec![None; 12]; // POC escrito em cada superfície
            let mut ordem: Vec<(i64, i32, usize)> = Vec::new();
            let (mut p_, mut b_, mut gop) = (0, 0, 0usize);
            for a in &t.samples {
                let au = &d[a.off as usize..a.off as usize + a.len as usize];
                let nals = crate::h264::split_length_prefixed(au, nl);
                let livre = (0..12).find(|&i| !s.usa(i)).expect("superficie livre");
                let Some(p) = s.imagem(&nals, livre).unwrap_or_else(|e| panic!("{nome}: {e:?}")) else { continue };
                assert_eq!(p.faltavam, 0, "{nome}");
                for f in &p.fatias {
                    for r in f.listas.iter().flatten() { assert_eq!(dono[r.frame], Some(r.poc), "{nome}: referência a uma superfície com outro quadro"); assert!(r.frame != livre); }
                    match f.sh.slice_type { filmcraft_hevc::slice::SliceType::P => p_ += 1, filmcraft_hevc::slice::SliceType::B => b_ += 1, _ => {} }
                    assert_eq!(&p.bitstream[f.pos as usize..(f.pos + f.tam) as usize], nals.iter().copied().filter(|n| (n[0] >> 1) & 63 < 32).nth(p.fatias.iter().position(|g| g.pos == f.pos).unwrap()).unwrap());
                }
                dono[livre] = Some(p.poc);
                if p.irap && p.poc == 0 { gop += 1; }
                ordem.push((a.pts, p.poc, gop));
            }
            assert!(p_ + b_ > 20 && b_ > 0, "{nome}: {p_} P, {b_} B");
            let mut por_tempo = ordem.clone();
            por_tempo.sort();
            let mut por_poc = ordem.clone();
            por_poc.sort_by_key(|x| (x.2, x.1));
            assert_eq!(por_tempo, por_poc, "{nome}: a ordem do POC é a do contêiner");
        }
    }

    #[test]
    fn saltar_para_um_cra_descarta_os_quadros_que_dependem_do_trecho_anterior() {
        let d = std::fs::read(std::format!("{}/../mp3core/testdata/vid_hevcopen.mp4", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let t = mp3core::mp4::open_video(&mut mp3core::Mem(&d)).unwrap();
        let (pars, nl) = hvcc(&t.hevc).unwrap();
        let mut s = Sessao::novo();
        for p in pars { s.param(p).unwrap(); }
        let k = t.samples.iter().enumerate().filter(|(i, a)| *i > 0 && a.key).map(|(i, _)| i).next().expect("segundo quadro-chave");
        let mut mostrados = Vec::new();
        for (n, a) in t.samples[k..].iter().enumerate() {
            let nals = crate::h264::split_length_prefixed(&d[a.off as usize..a.off as usize + a.len as usize], nl);
            let livre = (0..12).find(|&i| !s.usa(i)).unwrap();
            match s.imagem(&nals, livre) { Ok(Some(p)) => { assert_eq!(p.faltavam, 0, "quadro {n}"); mostrados.push(a.pts); } Ok(None) => assert!(a.pts < t.samples[k].pts, "só os que aparecem antes do CRA somem"), Err(e) => panic!("{e:?}") }
        }
        assert!(mostrados.iter().all(|&p| p >= t.samples[k].pts));
        let _ = String::new();
    }

    #[test]
    fn arquivo_estragado_da_erro_e_nao_panico() {
        let d = std::fs::read(std::format!("{}/../mp3core/testdata/vid_hevc10.mp4", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let t = mp3core::mp4::open_video(&mut mp3core::Mem(&d)).unwrap();
        let (pars, nl) = hvcc(&t.hevc).unwrap();
        let mut x = 0x9E37_79B9u32;
        let mut r = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x };
        for volta in 0..300 {
            let mut s = Sessao::novo();
            for p in &pars { let mut p = p.to_vec(); if volta % 3 == 0 { let i = r() as usize % p.len(); p[i] ^= 1 << (r() % 8); } let _ = s.param(&p); }
            for a in &t.samples {
                if r() % 7 == 0 { continue; } // quadro perdido
                let mut au = d[a.off as usize..a.off as usize + a.len as usize].to_vec();
                if r() % 3 == 0 { let i = r() as usize % au.len().min(60); au[i] ^= 1 << (r() % 8); }
                let Some(livre) = (0..20).find(|&i| !s.usa(i)) else { panic!("o DPB não solta superfícies") };
                if let Ok(Some(p)) = s.imagem(&crate::h264::split_length_prefixed(&au, nl), livre) { for f in &p.fatias { for q in f.listas.iter().flatten() { assert!(q.frame < 20); } } }
            }
        }
    }
}
