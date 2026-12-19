//! Decodificador VP9 por hardware (HCP do VDBox), perfil 0 (8 bits, 4:2:0) e, C27.6, perfil 2 de 10 bits (superfícies P010) — o mesmo caminho do `gen9_hcpd_vp9_*`
//! do driver VA-API da Intel:
//!
//! * os 4 **contextos de probabilidade** ficam na CPU (2048 bytes cada, no layout que o HCP lê); antes de cada quadro o
//!   contexto escolhido vai para o buffer de probabilidades da GPU, e depois de um quadro com `refresh_frame_context` o
//!   que a GPU adaptou volta para o contexto (o HCP lê o cabeçalho comprimido e adapta sozinho);
//! * buffer de **ids de segmento** zerado em quadro-chave/intra/resiliente/mudança de tamanho;
//! * **vetores temporais**: dois buffers que trocam de papel a cada quadro não-chave;
//! * 8 espaços de referência; LAST/GOLDEN/ALTREF escolhidos pelo cabeçalho (com reescala quando o tamanho muda).
use super::cmd::mi_flush;
use super::hcp::{self, BufAddrs, Vp9Prev};
use super::{HwError, Platform, Vcs, BATCH_SLOTS};
use crate::surface::{Pool, SurfDesc};
use crate::vp9;
use crate::vp9_tables::*;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError { Hw(HwError), Stream(vp9::Error), NoSurface, TooBig }

/// Endereços (GGTT) dos buffers de trabalho do HCP para VP9.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vp9Bufs {
    pub deblock_line: u64, pub deblock_tile_line: u64, pub deblock_tile_col: u64,
    pub meta_line: u64, pub meta_tile_line: u64, pub meta_tile_col: u64,
    pub hvd_line: u64, pub hvd_tile: u64, pub prob: u64, pub seg_id: u64, pub mv: [u64; 2],
}

/// Tamanhos (bytes) na ordem dos campos de [`Vp9Bufs`], para um quadro de até `w`×`h` (fórmulas do i965, perfil 0).
pub fn buf_sizes(w: u32, h: u32) -> [u32; 12] {
    let (wc, hc) = (w.div_ceil(64), h.div_ceil(64));
    [wc * 18 * 64, wc * 18 * 64, hc * 17 * 64, wc * 5 * 64, wc * 5 * 64, hc * 5 * 64, wc * 64, wc * 64, 2048, wc * hc * 64, wc * hc * 9 * 64, wc * hc * 9 * 64]
}

/// C27.6: com 10 bits os três buffers do filtro de bordas dobram.
pub fn buf_sizes_bits(w: u32, h: u32, alto: bool) -> [u32; 12] { let mut z = buf_sizes(w, h); if alto { for x in &mut z[..3] { *x *= 2; } } z }

/// Quadro enviado (ou mostrado de novo, sem decodificar).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vp9Out { pub surface: usize, pub fence: u32, pub show: bool, pub key: bool }

pub struct HwVp9 {
    pub st: vp9::State,
    pub pool: Pool,
    surf: Vec<u64>,
    held: Vec<bool>,
    bufs: Vp9Bufs,
    bitstream: [(u64, usize); BATCH_SLOTS],
    ctx: [[u8; 2048]; 4],
    prev: Vp9Prev,
    /// O quadro anterior pediu para guardar o contexto adaptado: (índice, era intra, cerca).
    save: Option<(usize, bool, u32)>,
    mv_cur: usize,
    /// C27.6: 10 bits: superfícies P010 (a saída converte), `tam` = a maior imagem que cabe.
    pub alto: bool,
    tam: (u32, u32),
    pub timeout_ms: u64,
    pub frames: u32,
}

impl HwVp9 {
    /// `desc` = superfícies Tile-Y do maior quadro (alinhadas a 64); `surf[i]` = endereço GGTT da superfície `i`.
    pub fn new(desc: SurfDesc, surf: Vec<u64>, bufs: Vp9Bufs, bitstream: [(u64, usize); BATCH_SLOTS]) -> HwVp9 {
        let n = surf.len();
        HwVp9 { st: vp9::State::default(), pool: Pool::new(n, desc), surf, held: alloc::vec![false; n], bufs, bitstream, ctx: [FC_INTER_DEFAULT; 4], prev: Vp9Prev::default(), save: None, mv_cur: 0, alto: false, tam: (desc.width, desc.height), timeout_ms: 500, frames: 0 }
    }

    /// C27.6: `desc` veio de `hwhevc::surf_desc(.., true)`: P010, 2 bytes por amostra na largura.
    pub fn de_10_bits(mut self) -> HwVp9 { self.alto = true; self.tam.0 /= 2; self }

    /// Pulo: decodificador limpo (o próximo quadro precisa ser chave).
    pub fn flush(&mut self) {
        for s in self.st.reset() { self.pool.drop_ref(s); }
        for h in self.held.iter_mut() { *h = false; }
        self.pool.drop_all_refs();
        self.prev = Vp9Prev::default();
        self.save = None;
    }

    /// Mantém `held`/referências do pool iguais a "está em algum espaço".
    fn sync_refs(&mut self) {
        for i in 0..self.held.len() {
            let now = self.st.uses(i) > 0;
            if now && !self.held[i] { self.pool.add_ref(i); }
            if !now && self.held[i] { self.pool.drop_ref(i); }
            self.held[i] = now;
        }
    }

    /// A conversão para a saída terminou.
    pub fn output_done(&mut self, surface: usize) { self.pool.done(surface); }

    /// Um quadro (já separado do superquadro).
    pub fn decode<P: Platform + ?Sized>(&mut self, p: &mut P, vcs: &mut Vcs, frame: &[u8]) -> Result<Vp9Out, DecodeError> {
        let mut st = self.st.clone();
        let mut h = vp9::parse_header(frame, &mut st).map_err(DecodeError::Stream)?;
        if h.show_existing_frame {
            let s = st.slots[h.frame_to_show as usize].surface.ok_or(DecodeError::Stream(vp9::Error::Bitstream))?;
            // a referência vai para a saída outra vez (cerca 0: já está pronta desde que foi decodificada)
            if self.pool.take(s).is_none() { return Err(DecodeError::NoSurface); }
            self.st = st;
            return Ok(Vp9Out { surface: s, fence: 0, show: true, key: false });
        }
        // C27.6: só o quadro-chave diz a profundidade; os outros são da mesma
        if h.profile == 2 && !h.key() && self.alto { h.bit_depth = 10; }
        if !matches!((h.profile, h.bit_depth, self.alto), (0, 8, false) | (2, 10, true)) { return Err(DecodeError::Stream(vp9::Error::Unsupported("VP9 de um perfil que a GPU não decodifica (só 4:2:0 de 8 ou 10 bits)"))); }
        let d = self.pool.desc;
        if h.width > self.tam.0 || h.height > self.tam.1 { return Err(DecodeError::Stream(vp9::Error::Unsupported("VP9 que cresce de resolução no meio do vídeo"))); }
        if !h.intra() && (0..3).any(|i| st.slots[h.ref_frame_idx[i] as usize].surface.is_none()) {
            return Err(DecodeError::Stream(vp9::Error::Bitstream)); // começou num quadro que depende do anterior
        }
        // C3.198: o parser trabalha numa cópia; se o slot estiver ocupado, podemos tentar de novo sem
        // comprometer o estado VP9 nem adquirir superfície.
        let slot = match vcs.try_prepare_slot(p, self.timeout_ms).map_err(DecodeError::Hw)? { super::SlotPoll::Ready(slot) => slot, super::SlotPoll::Pending { .. } => return Err(DecodeError::NoSurface) };
        let Some((surface, _)) = self.pool.acquire() else { return Err(DecodeError::NoSurface) };
        let (bs_gpu, bs_cap) = self.bitstream[slot];
        if frame.len() + 64 > bs_cap { self.pool.done(surface); return Err(DecodeError::TooBig); }

        // ── probabilidades (vp9_update_probabilities do i965) ──
        if let Some((idx, intra, fence)) = self.save {
            // O quadro anterior ainda pode estar atualizando o buffer de probabilidades.
            // Não bloqueia: devolve NoSurface e preserva `save` para a próxima passagem.
            if !vcs.done(p, fence) { self.pool.done(surface); return Err(DecodeError::NoSurface); }
            self.save = None;
            let mut adapted = [0u8; 2048];
            p.mem_read(self.bufs.prob, &mut adapted);
            let n = if intra { KEY_INTER_OFF } else { OFF_SEG_TREE };
            self.ctx[idx][..n].copy_from_slice(&adapted[..n]);
        }
        if h.intra() || h.error_resilient {
            if h.key() || h.reset_frame_context == 3 || h.error_resilient {
                for c in self.ctx.iter_mut() { c[..OFF_SEG_TREE].copy_from_slice(&FC_INTER_DEFAULT[..OFF_SEG_TREE]); c[OFF_SEG_TREE..OFF_SEG_PRED + 3].copy_from_slice(&FC_INTER_DEFAULT[OFF_SEG_TREE..OFF_SEG_PRED + 3]); }
            } else if h.reset_frame_context == 2 && h.intra_only {
                let i = h.frame_context_idx as usize;
                self.ctx[i][..OFF_SEG_TREE].copy_from_slice(&FC_INTER_DEFAULT[..OFF_SEG_TREE]);
            }
            h.frame_context_idx = 0;
        }
        let ci = h.frame_context_idx as usize;
        if st.seg.enabled && st.seg.update_map {
            self.ctx[ci][OFF_SEG_TREE..OFF_SEG_TREE + 7].copy_from_slice(&st.seg.tree_probs);
            self.ctx[ci][OFF_SEG_PRED..OFF_SEG_PRED + 3].copy_from_slice(&st.seg.pred_probs);
        }
        let mut prob = self.ctx[ci];
        if h.intra() { prob[KEY_INTER_OFF..KEY_INTER_OFF + KEY_INTER_SIZE].copy_from_slice(&FC_KEY_DEFAULT[KEY_INTER_OFF..KEY_INTER_OFF + KEY_INTER_SIZE]); }
        p.mem_write(self.bufs.prob, &prob);
        // ids de segmento do zero quando nada anterior vale
        let resized = self.prev.valid && (h.width != self.prev.width || h.height != self.prev.height);
        if h.key() || h.error_resilient || h.intra_only || resized || !self.prev.valid {
            let n = buf_sizes(self.tam.0, self.tam.1)[9] as usize;
            p.mem_write(self.bufs.seg_id, &alloc::vec![0u8; n]);
        }
        p.bits_write(slot, frame);

        // ── lote ──
        let refs: [Option<usize>; 3] = if h.intra() { [None; 3] } else { core::array::from_fn(|i| st.slots[h.ref_frame_idx[i] as usize].surface) };
        let ref_sizes: [Option<(u32, u32)>; 3] = if h.intra() { [None; 3] } else { core::array::from_fn(|i| { let s = st.slots[h.ref_frame_idx[i] as usize]; s.surface.map(|_| (s.width, s.height)) }) };
        let mut b = Vec::with_capacity(512);
        mi_flush(&mut b);
        hcp::pipe_mode_select(&mut b, hcp::HCP_CODEC_VP9);
        let ycb = d.y_cb_offset_rows();
        let fmt = if self.alto { hcp::SURFACE_FORMAT_P010 } else { hcp::SURFACE_FORMAT_PLANAR_420_8 };
        hcp::surface_state_fmt(&mut b, 0, d.pitch, ycb, fmt);
        for i in 0..3 { hcp::surface_state_fmt(&mut b, i + 2, d.pitch, ycb, fmt); }
        let last = refs[0].map(|s| self.surf[s]);
        let mut ra = [None; 8];
        for i in 0..3 { ra[i] = refs[i].map(|s| self.surf[s]).or(last); }
        let mut mvr = [None; 8];
        if !h.intra() { mvr[0] = Some(self.bufs.mv[1 - self.mv_cur]); }
        hcp::pipe_buf_addr_state(&mut b, &BufAddrs {
            dst: self.surf[surface], deblock_line: self.bufs.deblock_line, deblock_tile_line: self.bufs.deblock_tile_line, deblock_tile_col: self.bufs.deblock_tile_col,
            meta_line: self.bufs.meta_line, meta_tile_line: self.bufs.meta_tile_line, meta_tile_col: self.bufs.meta_tile_col, sao_line: None, sao_tile_line: None, sao_tile_col: None,
            mv_cur: self.bufs.mv[self.mv_cur], refs: ra, mv_refs: mvr, vp9_prob: Some(self.bufs.prob), vp9_seg_id: Some(self.bufs.seg_id),
            hvd_line: Some(self.bufs.hvd_line), hvd_tile: Some(self.bufs.hvd_tile),
        });
        hcp::ind_obj_base_addr_state(&mut b, bs_gpu, bs_cap as u32);
        for (k, s) in vp9::segment_params(&h, &st).iter().enumerate() { hcp::vp9_segment_state(&mut b, k as u32, s); }
        hcp::vp9_pic_state(&mut b, &h, &st.seg, &self.prev, ref_sizes);
        hcp::bsd_object(&mut b, frame.len() as u32 - h.uncompressed_bytes, h.uncompressed_bytes);
        let fence = match vcs.submit_prepared(p, slot, &b) { Ok(f) => f, Err(e) => { self.pool.done(surface); return Err(DecodeError::Hw(e)); } };
        self.pool.set_fence(surface, fence);

        // ── estado para o próximo quadro ──
        let _gone = st.refresh(&h, surface);
        self.st = st;
        self.sync_refs();
        if h.refresh_frame_context && !h.error_resilient { self.save = Some((ci, h.intra(), fence)); }
        if !h.key() { self.mv_cur = 1 - self.mv_cur; }
        self.prev = Vp9Prev { frame_type: h.frame_type, width: h.width, height: h.height, show_frame: h.show_frame, intra_only: h.intra_only, valid: true };
        self.frames += 1;
        Ok(Vp9Out { surface, fence, show: h.show_frame, key: h.key() })
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::FakeVdbox;
    use super::super::*;
    use super::*;

    fn setup(f: &mut FakeVdbox, w: u32, h: u32, n: usize) -> (Vcs, HwVp9) {
        let mut win = GgttWindow::claim(f, 8 << 20, 32768).unwrap();
        let mut phys = 0x2_0000_0000u64;
        let mut take = |win: &mut GgttWindow, f: &mut FakeVdbox, bytes: usize| -> u64 { let pages = bytes.div_ceil(4096); let g = win.map(f, phys, pages).unwrap(); phys += pages as u64 * 4096; g };
        let (ring, hws, b0, b1) = (take(&mut win, f, RING_BYTES), take(&mut win, f, 4096), take(&mut win, f, BATCH_BYTES), take(&mut win, f, BATCH_BYTES));
        f.batch_gpu = [b0, b1];
        forcewake_media(f, true).unwrap();
        let vcs = Vcs::start(f, ring, hws, [b0, b1]).unwrap();
        let alto = n == 11; // 11 superfícies = o teste de 10 bits
        let desc = super::super::hwhevc::surf_desc(w, h, alto);
        let z = buf_sizes_bits(w, h, alto);
        let mut g = [0u64; 12];
        for (k, s) in z.iter().enumerate() { g[k] = take(&mut win, f, *s as usize); }
        let bufs = Vp9Bufs { deblock_line: g[0], deblock_tile_line: g[1], deblock_tile_col: g[2], meta_line: g[3], meta_tile_line: g[4], meta_tile_col: g[5], hvd_line: g[6], hvd_tile: g[7], prob: g[8], seg_id: g[9], mv: [g[10], g[11]] };
        let surf = (0..n).map(|_| take(&mut win, f, desc.size as usize)).collect();
        let bits = [(take(&mut win, f, 128 << 10), 128 << 10), (take(&mut win, f, 128 << 10), 128 << 10)];
        let d = HwVp9::new(desc, surf, bufs, bits);
        (vcs, if alto { d.de_10_bits() } else { d })
    }

    /// Os WebM VP9 do player (com superquadros e alt-ref escondido) pelo caminho de GPU: comandos e endereços válidos,
    /// probabilidades do contexto certo e um quadro mostrado por pacote.
    #[test]
    fn webm_vp9_files_go_through_the_hcp_path() {
        for name in ["vid_vp9", "vid_vp9odd", "vid_vp9_10"] {
            let data = std::fs::read(std::format!("{}/../mp3core/testdata/{name}.webm", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let mut src = mp3core::Mem(&data);
            let m = mp3core::mkv::probe(&mut src).unwrap();
            let t = m.video().unwrap().clone();
            let idx = mp3core::mkv::index(&mut src, t.number).unwrap();
            let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
            let (mut vcs, mut dec) = setup(&mut f, t.width, t.height, if name == "vid_vp9_10" { 11 } else { 10 });
            let mut shown = 0;
            for fr in &idx.frames {
                let pkt = &data[fr.off as usize..fr.off as usize + fr.len as usize];
                let mut shown_here = 0;
                for frame in crate::vp9::split_superframe(pkt) {
                    let o = dec.decode(&mut f, &mut vcs, frame).unwrap_or_else(|e| panic!("{name}: {e:?}"));
                    if o.fence != 0 { vcs.wait(&mut f, o.fence, 100).unwrap(); }
                    dec.output_done(o.surface);
                    if o.show { shown_here += 1; }
                    assert!(dec.pool.free_count() >= 1, "{name}: o pool nunca seca");
                }
                assert_eq!(shown_here, 1, "{name}: um quadro mostrado por pacote");
                shown += 1;
            }
            assert!(f.errors.is_empty(), "{name}: {:?}", &f.errors[..f.errors.len().min(4)]);
            assert_eq!(shown, idx.frames.len());
            assert_eq!(dec.st.slots.iter().filter(|s| s.surface.is_some()).count(), 8, "{name}: os 8 espaços preenchidos");
        }
    }

    #[test]
    fn probability_buffer_follows_the_driver_rules() {
        let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
        let (mut vcs, mut dec) = setup(&mut f, 320, 240, 10);
        let data = std::fs::read(std::format!("{}/../mp3core/testdata/vid_vp9.webm", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut src = mp3core::Mem(&data);
        let m = mp3core::mkv::probe(&mut src).unwrap();
        let t = m.video().unwrap().clone();
        let idx = mp3core::mkv::index(&mut src, t.number).unwrap();
        let pkt = &data[idx.frames[0].off as usize..(idx.frames[0].off + idx.frames[0].len as u64) as usize];
        let o = dec.decode(&mut f, &mut vcs, pkt).unwrap();
        vcs.wait(&mut f, o.fence, 100).unwrap();
        let mut prob = [0u8; 2048];
        f.mem_read(dec.bufs.prob, &mut prob);
        assert_eq!(&prob[..KEY_INTER_OFF], &FC_INTER_DEFAULT[..KEY_INTER_OFF], "quadro-chave: contexto padrão");
        assert_eq!(&prob[KEY_INTER_OFF..KEY_INTER_OFF + KEY_INTER_SIZE], &FC_KEY_DEFAULT[KEY_INTER_OFF..KEY_INTER_OFF + KEY_INTER_SIZE], "parte de quadro-chave");
        // "a GPU adaptou": muda o buffer e confere que o próximo quadro herda (refresh_frame_context = 1 no 1º quadro)
        let mut adapted = prob;
        adapted[100] ^= 0x55;
        f.mem_write(dec.bufs.prob, &adapted);
        let pkt2 = &data[idx.frames[1].off as usize..(idx.frames[1].off + idx.frames[1].len as u64) as usize];
        let o2 = dec.decode(&mut f, &mut vcs, crate::vp9::split_superframe(pkt2)[0]).unwrap();
        vcs.wait(&mut f, o2.fence, 100).unwrap();
        f.mem_read(dec.bufs.prob, &mut prob);
        assert_eq!(prob[100], adapted[100], "o contexto adaptado pela GPU volta no quadro seguinte");
    }
}
