//! Decodificador H.264 por hardware: junta o lado de controle ([`crate::h264::Session`]), o pool de superfícies
//! Tile-Y com as referências do codec, os buffers de trabalho do MFX e o anel do VCS.
//!
//! Uma imagem: pega uma superfície livre → monta o plano (listas, POC, marcação) → copia as NALs para o buffer de
//! bitstream do espaço de lote → monta o lote MFX → envia com cerca. Quem chama espera a cerca, converte a superfície
//! para a saída (Video Processing) e a devolve ([`HwAvc::output_done`]); se for referência, ela continua presa no pool
//! até o codec soltar.
use super::avc::{self, RowStores, SurfGpu};
use super::{HwError, Platform, Vcs, BATCH_SLOTS};
use crate::h264::{Error as H264Error, Session};
use crate::surface::{Pool, SurfDesc};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Hw(HwError),
    Stream(H264Error),
    /// Nenhuma superfície livre (a saída não devolveu): tente de novo depois.
    NoSurface,
    /// Imagem maior que o buffer de bitstream.
    TooBig,
}

/// Imagem enviada à GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Submitted { pub surface: usize, pub fence: u32, pub poc: i32, pub idr: bool }

/// Superfícies do pool para um SPS: referências + a atual + 2 em trânsito (GPU/conversão), até 20.
pub fn pool_size(max_num_ref_frames: u8) -> usize { (max_num_ref_frames as usize + 3).clamp(4, 20) }

pub struct HwAvc {
    pub session: Session,
    pub pool: Pool,
    surf: Vec<SurfGpu>,
    rows: RowStores,
    bitstream: [(u64, usize); BATCH_SLOTS],
    pub timeout_ms: u64,
    pub frames: u32,
}

impl HwAvc {
    /// `desc` = superfícies Tile-Y do tamanho codificado; `surf[i]` = endereços GGTT da superfície `i` e do MV direto dela.
    pub fn new(desc: SurfDesc, surf: Vec<SurfGpu>, rows: RowStores, bitstream: [(u64, usize); BATCH_SLOTS]) -> HwAvc {
        HwAvc { session: Session::new(), pool: Pool::new(surf.len(), desc), surf, rows, bitstream, timeout_ms: 500, frames: 0 }
    }

    /// Recebe SPS/PPS do contêiner (`avcC`).
    pub fn put_param(&mut self, nal: &[u8]) -> Result<(), H264Error> { self.session.put_param(nal) }

    /// Decodifica uma unidade de acesso. `Ok(None)` = só parâmetros/SEI.
    pub fn decode<P: Platform + ?Sized>(&mut self, p: &mut P, vcs: &mut Vcs, nals: &[&[u8]]) -> Result<Option<Submitted>, DecodeError> {
        // C3.198: não altera a sessão H.264 enquanto o slot de bitstream/lote estiver ocupado.
        let slot = match vcs.try_prepare_slot(p, self.timeout_ms).map_err(DecodeError::Hw)? { super::SlotPoll::Ready(slot) => slot, super::SlotPoll::Pending { .. } => return Err(DecodeError::NoSurface) };
        let Some((surface, _)) = self.pool.acquire() else { return Err(DecodeError::NoSurface) };
        let r = match self.session.decode_au(nals, surface) {
            Ok(Some(r)) => r,
            Ok(None) => { self.pool.done(surface); return Ok(None); }
            Err(e) => { self.pool.done(surface); return Err(DecodeError::Stream(e)); }
        };
        for u in &r.unref { self.pool.drop_ref(*u); }
        // C27.5: filme emendado de pedaços com tamanhos diferentes: as superfícies são do primeiro, e a GPU escreveria (e
        // leria) fora delas. Continua por software, que aceita a troca
        if r.plan.sps.coded_size() != (self.pool.desc.width, self.pool.desc.height) {
            self.pool.done(surface);
            return Err(DecodeError::Stream(H264Error::Unsupported("o tamanho da imagem mudou no meio do video")));
        }
        if r.plan.reference { self.pool.add_ref(surface); }
        let (bs_gpu, bs_cap) = self.bitstream[slot];
        if r.plan.bitstream.len() > bs_cap {
            if r.plan.reference { self.pool.drop_ref(surface); }
            self.pool.done(surface);
            return Err(DecodeError::TooBig);
        }
        p.bits_write(slot, &r.plan.bitstream);
        let mut b = Vec::with_capacity(2048);
        let surf = &self.surf;
        avc::build(&r.plan, &self.pool.desc, &|i| surf[i], &self.rows, bs_gpu, &mut b);
        let fence = match vcs.submit_prepared(p, slot, &b) {
            Ok(fence) => fence,
            Err(e) => {
                if r.plan.reference { self.pool.drop_ref(surface); }
                self.pool.done(surface);
                return Err(DecodeError::Hw(e));
            }
        };
        self.pool.set_fence(surface, fence);
        self.frames += 1;
        Ok(Some(Submitted { surface, fence, poc: r.plan.poc(), idr: r.plan.idr }))
    }

    /// A conversão para a saída terminou: a superfície volta (ou fica presa como referência).
    pub fn output_done(&mut self, surface: usize) { self.pool.done(surface); }

    /// Pulo: decodificador limpo (próximo quadro precisa ser chave).
    pub fn flush(&mut self) {
        for s in self.session.flush() { self.pool.drop_ref(s); }
        self.pool.drop_all_refs();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::fake::FakeVdbox;
    use super::super::*;
    use super::*;
    use crate::h264::split_annexb;

    /// Monta a memória como o `media-svc` faria: tudo mapeado numa janela da GGTT.
    pub(crate) fn setup(f: &mut FakeVdbox, w_mbs: u32, h_mbs: u32, n: usize) -> (Vcs, HwAvc, GgttWindow) {
        let mut win = GgttWindow::claim(f, 8 << 20, 32768).expect("janela livre");
        let mut phys = 0x1_0000_0000u64; // memória "física" de mentira acima de 4 GiB (confere os 64 bits)
        let mut take = |win: &mut GgttWindow, f: &mut FakeVdbox, bytes: usize| -> u64 { let pages = bytes.div_ceil(4096); let g = win.map(f, phys, pages).unwrap(); phys += pages as u64 * 4096; g };
        let ring = take(&mut win, f, RING_BYTES);
        let hws = take(&mut win, f, 4096);
        let b0 = take(&mut win, f, BATCH_BYTES);
        let b1 = take(&mut win, f, BATCH_BYTES);
        f.batch_gpu = [b0, b1];
        forcewake_media(f, true).unwrap();
        let vcs = Vcs::start(f, ring, hws, [b0, b1]).expect("anel liga");
        let desc = SurfDesc::nv12_tiley(w_mbs * 16, h_mbs * 16);
        let sizes = RowStores::sizes(w_mbs);
        let rows = RowStores { intra: take(&mut win, f, sizes[0] as usize), deblock: take(&mut win, f, sizes[1] as usize), bsd_mpc: take(&mut win, f, sizes[2] as usize), mpr: take(&mut win, f, sizes[3] as usize) };
        let surf: Vec<SurfGpu> = (0..n).map(|_| SurfGpu { addr: take(&mut win, f, desc.size as usize), dmv: take(&mut win, f, avc::dmv_size(w_mbs, h_mbs) as usize) }).collect();
        let bits = [(take(&mut win, f, 256 << 10), 256 << 10), (take(&mut win, f, 256 << 10), 256 << 10)];
        (vcs, HwAvc::new(desc, surf, rows, bits), win)
    }

    /// Unidades de acesso de um Annex-B: SPS/PPS/SEI vão junto do próximo slice; nova imagem quando um slice tem
    /// `first_mb_in_slice == 0`.
    pub(crate) fn access_units(d: &[u8]) -> Vec<Vec<&[u8]>> {
        let mut out: Vec<Vec<&[u8]>> = Vec::new();
        let mut cur: Vec<&[u8]> = Vec::new();
        let mut has_slice = false;
        for n in split_annexb(d) {
            let t = n[0] & 31;
            let first_mb_zero = matches!(t, 1 | 5) && n.get(1).is_some_and(|b| b & 0x80 != 0);
            if (first_mb_zero || matches!(t, 7 | 8 | 9)) && has_slice { out.push(core::mem::take(&mut cur)); has_slice = false; }
            if matches!(t, 1 | 5) { has_slice = true; }
            cur.push(n);
        }
        if !cur.is_empty() { out.push(cur); }
        out
    }

    #[test]
    fn whole_streams_go_through_the_simulated_vdbox_with_valid_commands_and_addresses() {
        for name in ["base", "main", "high", "nodbk"] {
            let data = std::fs::read(std::format!("{}/testdata/{name}.h264", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let aus = access_units(&data);
            let sps = crate::h264::parse_sps(&crate::bits::unescape(aus[0].iter().find(|n| n[0] & 31 == 7).unwrap())).unwrap();
            let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
            let n = pool_size(sps.max_num_ref_frames);
            let (mut vcs, mut dec, mut win) = setup(&mut f, sps.width_mbs as u32, sps.height_mbs() as u32, n);
            let mut shown = 0;
            for au in &aus {
                let s = dec.decode(&mut f, &mut vcs, au).unwrap_or_else(|e| panic!("{name}: {e:?}")).expect("imagem");
                vcs.wait(&mut f, s.fence, 100).expect("cerca chegou");
                dec.output_done(s.surface); // "convertida para a saída"
                shown += 1;
                assert!(dec.pool.free_count() >= 1, "{name}: o pool nunca seca (referências + trânsito)");
            }
            assert_eq!(shown, aus.len());
            assert!(f.errors.is_empty(), "{name}: {:?}", &f.errors[..f.errors.len().min(5)]);
            assert_eq!(f.executed.len(), aus.len(), "{name}: um lote por imagem");
            vcs.stop(&mut f);
            win.release(&mut f);
            assert!(f.gtt.iter().filter(|(i, _)| **i >= (1 << 20) / 2).all(|(_, &e)| e == pte(0x7FF0_0000)), "{name}: GGTT devolvida");
        }
    }

    #[test]
    fn c3130_each_picture_rings_the_user_interrupt_and_the_ack_clears_it() {
        let data = std::fs::read(std::format!("{}/testdata/base.h264", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let aus = access_units(&data);
        let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
        let (mut vcs, mut dec, _w) = setup(&mut f, 7, 4, 6);
        let before = f.user_irqs;
        // sem ligar: o motor executa MI_USER_INTERRUPT, mas o IIR fica apagado (mascarado)
        let s = dec.decode(&mut f, &mut vcs, &aus[0]).unwrap().unwrap();
        vcs.wait(&mut f, s.fence, 50).unwrap();
        assert!(f.user_irqs > before, "cada cerca do anel pede a interrupcao");
        assert_eq!(f.rd(GEN8_GT_IIR1) & GT_USER_INTERRUPT, 0, "mascarada: nada pendente");
        // ligada: a proxima imagem acende o IIR; o ack apaga e religa a chave geral
        let mut io = |o: usize, v: Option<u32>| match v { Some(v) => { f.wr(o, v); 0 } None => f.rd(o) };
        user_irq_enable(&mut io);
        assert_eq!(f.rd(GEN8_MASTER_IRQ), GEN8_MASTER_IRQ_CONTROL);
        let s = dec.decode(&mut f, &mut vcs, &aus[1]).unwrap().unwrap();
        vcs.wait(&mut f, s.fence, 50).unwrap();
        assert_ne!(f.rd(GEN8_GT_IIR1) & GT_USER_INTERRUPT, 0, "a interrupcao de usuario do VCS1 chegou ao GT1");
        let mut io = |o: usize, v: Option<u32>| match v { Some(v) => { f.wr(o, v); 0 } None => f.rd(o) };
        assert_ne!(user_irq_ack(&mut io) & GT_USER_INTERRUPT, 0);
        assert_eq!(f.rd(GEN8_GT_IIR1), 0, "reconhecida");
        assert_eq!(f.rd(GEN8_MASTER_IRQ), GEN8_MASTER_IRQ_CONTROL, "chave geral religada");
        let mut io = |o: usize, v: Option<u32>| match v { Some(v) => { f.wr(o, v); 0 } None => f.rd(o) };
        user_irq_disable(&mut io);
        let s = dec.decode(&mut f, &mut vcs, &aus[2]).unwrap().unwrap();
        vcs.wait(&mut f, s.fence, 50).unwrap();
        assert_eq!(f.rd(GEN8_GT_IIR1), 0, "desligada de novo");
        assert!(f.errors.is_empty(), "{:?}", f.errors);
    }

    #[test]
    fn a_hang_is_detected_the_vdbox_is_reset_and_nothing_waits_forever() {
        let data = std::fs::read(std::format!("{}/testdata/base.h264", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let aus = access_units(&data);
        let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
        let (mut vcs, mut dec, _w) = setup(&mut f, 7, 4, 6);
        f.hang = true;
        let s = dec.decode(&mut f, &mut vcs, &aus[0]).unwrap().unwrap();
        let e = vcs.wait(&mut f, s.fence, 50).unwrap_err();
        assert!(matches!(e, HwError::Hang { .. }));
        assert!(e.text().contains("travou"));
        vcs.stop(&mut f);
        assert!(reset_media(&mut f));
        assert_eq!(f.resets, 1);
    }

    #[test]
    fn the_engine_refuses_a_ggtt_window_someone_is_using_and_a_dead_ring() {
        let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
        // alguém mapeou um buffer de verdade (paginas fisicas contiguas) no meio da janela
        for k in 0..32 { f.gtt.insert((1 << 20) / 2 + 100 + k, pte(0x1234_5000 + k as u64 * 4096)); }
        assert_eq!(GgttWindow::claim(&mut f, 8 << 20, 32768), Err(HwError::GgttBusy));
        // C3.180: lixo da RAM que o firmware deixou (entradas aleatorias, validas ou nao) nao e "em uso"
        let mut junk = FakeVdbox::new(1 << 20, 0x7FF0_0000);
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        for k in 0..32768 { x ^= x << 13; x ^= x >> 7; x ^= x << 17; junk.gtt.insert((1 << 20) / 2 + k, x); }
        assert!(GgttWindow::claim(&mut junk, 8 << 20, 32768).is_ok(), "lixo aleatorio na GGTT: a janela e nossa");
        let mut g = FakeVdbox::new(1 << 20, 0x7FF0_0000);
        g.dead_ring = true;
        let mut win = GgttWindow::claim(&mut g, 8 << 20, 1024).unwrap();
        let ring = win.map(&mut g, 0x1000_0000, 4).unwrap();
        let hws = win.map(&mut g, 0x1001_0000, 1).unwrap();
        forcewake_media(&mut g, true).unwrap();
        assert!(matches!(Vcs::start(&mut g, ring, hws, [0, 0]), Err(HwError::RingInit(_))));
        assert_eq!(ggtt_table_bytes(3 << 6), 8 << 20);
        assert_eq!(ggtt_table_bytes(1 << 6), 2 << 20);
    }
}

#[cfg(test)]
mod mp4_tests {
    use super::super::fake::FakeVdbox;
    use super::tests::setup;
    use super::*;
    use crate::h264::split_length_prefixed;

    /// O caminho exato do `media-svc`: demux MP4 (mp3core) → NALs com prefixo → VDBox. A ordem de exibição tirada dos
    /// POCs tem de ser a do contêiner (tempos de composição), inclusive no MP4 fragmentado.
    #[test]
    fn mp4_files_from_the_player_go_through_the_gpu_path_in_container_order() {
        for name in ["vid_base", "vid_main", "vid_high", "vid_frag"] {
            let data = std::fs::read(std::format!("{}/../mp3core/testdata/{name}.mp4", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let tr = mp3core::mp4::open_video(&mut mp3core::Mem(&data)).expect("faixa H.264");
            let sps = crate::h264::parse_sps(&crate::bits::unescape(&tr.sps[0])).unwrap();
            let info = crate::probe::h264(&tr.sps[0], tr.width, tr.height);
            assert_eq!(crate::caps::route(&info, crate::caps::hw_caps(0x591E).as_ref(), crate::caps::HwState::Ready, crate::caps::BACKEND_C3126).engine, Some(crate::caps::Engine::Gpu), "{name}");
            let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
            let (mut vcs, mut dec, _w) = setup(&mut f, sps.width_mbs as u32, sps.height_mbs() as u32, pool_size(sps.max_num_ref_frames));
            for p in tr.sps.iter().chain(tr.pps.iter()) { dec.put_param(p).unwrap(); }
            let mut by_poc = std::vec::Vec::new();
            let mut gop = 0;
            for (i, smp) in tr.samples.iter().enumerate() {
                let au = &data[smp.off as usize..smp.off as usize + smp.len as usize];
                let nals = split_length_prefixed(au, tr.nal_len);
                let s = dec.decode(&mut f, &mut vcs, &nals).unwrap_or_else(|e| panic!("{name} #{i}: {e:?}")).expect("imagem");
                vcs.wait(&mut f, s.fence, 100).unwrap();
                dec.output_done(s.surface);
                if s.idr { gop += 1; }
                by_poc.push(((gop, s.poc), smp.pts));
            }
            assert!(f.errors.is_empty(), "{name}: {:?}", f.errors);
            by_poc.sort();
            let pts: std::vec::Vec<i64> = by_poc.iter().map(|x| x.1).collect();
            let mut sorted = pts.clone();
            sorted.sort();
            assert_eq!(pts, sorted, "{name}: POC e tempo de composição do MP4 contam a mesma ordem");
        }
    }

    /// C27.7: uma imagem de referência não chegou (a leitura falhou e o `media-svc` desistiu dela). A próxima que
    /// depende dela é recusada (lacuna em `frame_num`), em vez de ir para a GPU sobre uma referência que não existe;
    /// depois do `flush`, só um quadro-chave recomeça, e dali em diante tudo decodifica.
    #[test]
    fn referencia_perdida_nao_vai_para_a_gpu() {
        for name in ["vid_main", "vid_high", "vid_base"] {
            let data = std::fs::read(std::format!("{}/../mp3core/testdata/{name}.mp4", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let tr = mp3core::mp4::open_video(&mut mp3core::Mem(&data)).expect("faixa H.264");
            let sps = crate::h264::parse_sps(&crate::bits::unescape(&tr.sps[0])).unwrap();
            let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
            let (mut vcs, mut dec, _w) = setup(&mut f, sps.width_mbs as u32, sps.height_mbs() as u32, pool_size(sps.max_num_ref_frames));
            for p in tr.sps.iter().chain(tr.pps.iter()) { dec.put_param(p).unwrap(); }
            let nals_of = |i: usize| { let smp = &tr.samples[i]; split_length_prefixed(&data[smp.off as usize..smp.off as usize + smp.len as usize], tr.nal_len) };
            let perdida = (4..tr.samples.len()).find(|&i| !tr.samples[i].key && nals_of(i).iter().any(|n| n[0] & 0x60 != 0 && matches!(n[0] & 31, 1 | 5))).expect("uma referência");
            let chave = (perdida..tr.samples.len()).find(|&i| tr.samples[i].key).expect("outro quadro-chave");
            let mut recusada = None;
            for i in 0..chave {
                if i == perdida { continue; }
                match dec.decode(&mut f, &mut vcs, &nals_of(i)) {
                    Ok(Some(s)) => { vcs.wait(&mut f, s.fence, 100).unwrap(); dec.output_done(s.surface); }
                    Ok(None) => {}
                    Err(DecodeError::Stream(_)) if i > perdida => { recusada = Some(i); break; }
                    Err(e) => panic!("{name} #{i}: {e:?}"),
                }
            }
            let r = recusada.unwrap_or_else(|| panic!("{name}: depois da perda ({perdida}) tudo foi para a GPU"));
            assert!(r <= perdida + 3, "{name}: recusou so em {r} (perda em {perdida})");
            dec.flush();
            for i in chave..tr.samples.len() {
                let s = dec.decode(&mut f, &mut vcs, &nals_of(i)).unwrap_or_else(|e| panic!("{name} #{i} depois do recomeco: {e:?}")).expect("imagem");
                vcs.wait(&mut f, s.fence, 100).unwrap();
                dec.output_done(s.surface);
            }
            assert!(f.errors.is_empty(), "{name}: {:?}", f.errors);
        }
    }
}
