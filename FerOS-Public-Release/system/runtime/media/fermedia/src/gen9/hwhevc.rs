//! C27.6: decodificador **HEVC** por hardware (HCP do VDBox, Main e Main 10): junta o controle ([`crate::h265::Sessao`]), o
//! pool de superfícies Tile-Y (NV12 em 8 bits, P010 em 10), os vetores de cada superfície, os buffers de trabalho e o anel.
//! Mesma vida de uma imagem do H.264 ([`super::hwavc`]).
use super::hevc::{self, HevcBufs, HevcSurf};
use super::hwavc::Submitted;
use super::{HwError, Platform, Vcs, BATCH_BYTES, BATCH_SLOTS};
use crate::h265::{Error, Sessao};
use crate::surface::{Pool, SurfDesc};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError { Hw(HwError), Stream(Error), NoSurface, TooBig }

/// Superfícies de decodificação (Tile-Y), alinhadas ao maior bloco (64). P010 tem 2 bytes por amostra.
pub fn surf_desc(w: u32, h: u32, alto: bool) -> SurfDesc { SurfDesc::nv12_tiley(w.div_ceil(64) * 64 * if alto { 2 } else { 1 }, h.div_ceil(64) * 64) }
/// Quantas: o DPB do fluxo + a atual + as em trânsito (menos folga em 4K: a janela da GPU é de 256 MiB).
pub fn pool_size(dpb: u32, w: u32, h: u32) -> usize { (dpb as usize + if w * h > 2_500_000 { 2 } else { 4 }).clamp(4, 20) }

pub struct HwHevc {
    pub sessao: Sessao,
    pub pool: Pool,
    /// Tamanho codificado e se tem mais de 8 bits (a saída converte P010).
    pub tam: (u32, u32),
    pub alto: bool,
    surf: Vec<HevcSurf>,
    presa: Vec<bool>,
    bufs: HevcBufs,
    bitstream: [(u64, usize); BATCH_SLOTS],
    pub timeout_ms: u64,
    pub frames: u32,
}

impl HwHevc {
    pub fn new(sessao: Sessao, tam: (u32, u32), alto: bool, surf: Vec<HevcSurf>, bufs: HevcBufs, bitstream: [(u64, usize); BATCH_SLOTS]) -> HwHevc {
        let n = surf.len();
        HwHevc { sessao, pool: Pool::new(n, surf_desc(tam.0, tam.1, alto)), tam, alto, surf, presa: alloc::vec![false; n], bufs, bitstream, timeout_ms: 500, frames: 0 }
    }
    /// As superfícies presas no pool = as que o DPB ainda usa.
    fn acerta(&mut self) {
        for i in 0..self.presa.len() {
            let usa = self.sessao.usa(i);
            if usa && !self.presa[i] { self.pool.add_ref(i); }
            if !usa && self.presa[i] { self.pool.drop_ref(i); }
            self.presa[i] = usa;
        }
    }

    /// Uma unidade de acesso. `Ok(None)` = nada a decodificar.
    pub fn decode<P: Platform + ?Sized>(&mut self, p: &mut P, vcs: &mut Vcs, nals: &[&[u8]]) -> Result<Option<(Submitted, bool)>, DecodeError> {
        let slot = match vcs.try_prepare_slot(p, self.timeout_ms).map_err(DecodeError::Hw)? { super::SlotPoll::Ready(slot) => slot, super::SlotPoll::Pending { .. } => return Err(DecodeError::NoSurface) };
        let Some((s, _)) = self.pool.acquire() else { return Err(DecodeError::NoSurface) };
        let r = self.sessao.imagem(nals, s);
        self.acerta();
        let r = r.map_err(DecodeError::Stream).and_then(|pl| {
            let Some(pl) = pl else { return Ok(None) };
            let t = (pl.sps.width, pl.sps.height);
            if t != self.tam || (pl.sps.bit_depth_luma > 8 || pl.sps.bit_depth_chroma > 8) != self.alto { return Err(DecodeError::Stream(Error::Unsupported("o tamanho ou a profundidade da imagem mudou no meio do video"))); }
            let (bs, cap) = self.bitstream[slot];
            if pl.bitstream.len() + 64 > cap { return Err(DecodeError::TooBig); }
            let mut b = Vec::with_capacity(2048);
            let surf = &self.surf;
            hevc::build(&pl, &self.pool.desc, surf[s], &|i| surf[i], &self.bufs, bs, &mut b).map_err(|w| DecodeError::Stream(Error::Unsupported(w)))?;
            if (b.len() + 64) * 4 > BATCH_BYTES { return Err(DecodeError::Stream(Error::Unsupported("HEVC com fatias demais numa imagem"))); }
            p.bits_write(slot, &pl.bitstream);
            let fence = vcs.submit_prepared(p, slot, &b).map_err(DecodeError::Hw)?;
            Ok(Some((Submitted { surface: s, fence, poc: pl.poc, idr: pl.irap }, pl.mostra)))
        });
        match r {
            Ok(Some(x)) => { self.pool.set_fence(s, x.0.fence); self.frames += 1; Ok(Some(x)) }
            // não foi para a GPU: se o DPB já a contava, ela fica com o que tinha (preto ou um quadro antigo), nunca livre
            // e presa ao mesmo tempo
            outro => { self.pool.done(s); outro }
        }
    }
    pub fn output_done(&mut self, surface: usize) { self.pool.done(surface); }
    /// Salto: o próximo quadro precisa ser chave.
    pub fn flush(&mut self) {
        self.sessao.zera();
        self.acerta();
        self.pool.drop_all_refs();
        self.presa.fill(false);
    }
}

#[cfg(test)]
mod tests {
    use super::super::cmd::walk;
    use super::super::fake::FakeVdbox;
    use super::super::*;
    use super::super::hcp::*;
    use super::*;

    fn abre(f: &mut FakeVdbox, t: &mp3core::mp4::VideoTrack) -> (Vcs, HwHevc, usize) {
        let mut win = GgttWindow::claim(f, 8 << 20, 32768).unwrap();
        let mut phys = 0x3_0000_0000u64;
        let mut take = |win: &mut GgttWindow, f: &mut FakeVdbox, bytes: usize| -> u64 { let pages = bytes.div_ceil(4096); let g = win.map(f, phys, pages).unwrap(); phys += pages as u64 * 4096; g };
        let (ring, hws, b0, b1) = (take(&mut win, f, RING_BYTES), take(&mut win, f, 4096), take(&mut win, f, BATCH_BYTES), take(&mut win, f, BATCH_BYTES));
        f.batch_gpu = [b0, b1];
        forcewake_media(f, true).unwrap();
        let vcs = Vcs::start(f, ring, hws, [b0, b1]).unwrap();
        let (pars, nl) = crate::h265::hvcc(&t.hevc).unwrap();
        let mut s = Sessao::novo();
        for p in pars { s.param(p).unwrap(); }
        let sps = s.sps().unwrap().clone();
        let alto = sps.bit_depth_luma > 8;
        let (w, h, ctb) = (sps.width, sps.height, sps.ctb_size());
        let g: Vec<u64> = hevc::buf_sizes(w, h, ctb, alto).iter().map(|&z| take(&mut win, f, z as usize)).collect();
        let d = surf_desc(w, h, alto);
        let surf = (0..pool_size(sps.max_dec_pic_buffering, w, h)).map(|_| HevcSurf { addr: take(&mut win, f, d.size as usize), mv: take(&mut win, f, hevc::mv_size(w, h, ctb) as usize) }).collect();
        let bits = [(take(&mut win, f, 128 << 10), 128 << 10), (take(&mut win, f, 128 << 10), 128 << 10)];
        (vcs, HwHevc::new(s, (w, h), alto, surf, HevcBufs::de(&g), bits), nl)
    }

    #[test]
    fn filmes_hevc_passam_pelo_hcp_com_comandos_e_enderecos_validos() {
        for nome in ["vid_hevc.mp4", "vid_hevc10.mp4", "vid_hevcopen.mp4"] {
            let d = std::fs::read(std::format!("{}/../mp3core/testdata/{nome}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let t = mp3core::mp4::open_video(&mut mp3core::Mem(&d)).unwrap();
            let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
            let (mut vcs, mut dec, nl) = abre(&mut f, &t);
            let mut n = 0;
            for a in &t.samples {
                let nals = crate::h264::split_length_prefixed(&d[a.off as usize..a.off as usize + a.len as usize], nl);
                let fatias = nals.iter().filter(|x| (x[0] >> 1) & 63 < 32).count();
                let (o, mostra) = dec.decode(&mut f, &mut vcs, &nals).unwrap_or_else(|e| panic!("{nome}: {e:?}")).unwrap();
                vcs.wait(&mut f, o.fence, 100).unwrap();
                dec.output_done(o.surface);
                assert!(mostra);
                n += 1;
                // a ordem e o número dos comandos
                let b = f.executed.last().unwrap().clone();
                let cmds: Vec<(u32, usize)> = walk(&b).unwrap();
                let conta = |k: u32| cmds.iter().filter(|c| c.0 == k).count();
                assert_eq!((conta(HCP_PIPE_MODE_SELECT), conta(HCP_SURFACE_STATE), conta(HCP_PIPE_BUF_ADDR_STATE), conta(HCP_QM_STATE), conta(HCP_PIC_STATE)), (1, 1, 1, 20, 1));
                assert_eq!((conta(HCP_SLICE_STATE), conta(HCP_BSD_OBJECT)), (fatias, fatias), "{nome}");
                let alvo = |k: u32| { let mut i = 0; for c in &cmds { if c.0 == k { return &b[i..i + c.1]; } i += c.1; } panic!() };
                assert_eq!(alvo(HCP_SURFACE_STATE)[2] >> 28, if dec.alto { SURFACE_FORMAT_P010 } else { SURFACE_FORMAT_PLANAR_420_8 });
                assert_eq!(alvo(HCP_PIC_STATE)[5] >> 27, if dec.alto { 2 } else { 0 });
                // a última fatia diz que é a última, e só ela
                let mut i = 0;
                let ult: Vec<bool> = cmds.iter().filter_map(|c| { let x = (c.0 == HCP_SLICE_STATE).then(|| b[i + 3] & 4 != 0); i += c.1; x }).collect();
                assert_eq!(ult.iter().filter(|&&x| x).count(), 1);
                assert!(*ult.last().unwrap());
            }
            assert!(f.errors.is_empty(), "{nome}: {:?}", &f.errors[..f.errors.len().min(4)]);
            assert_eq!(n, t.samples.len());
            // salto: as superfícies voltam todas
            dec.flush();
            assert_eq!(dec.pool.free_count(), dec.pool.len());
        }
    }

    /// Campo a campo contra o que o `gen9_mfd.c` escreveria, numa imagem B conhecida do arquivo.
    #[test]
    fn os_campos_da_fatia_batem_com_o_cabecalho() {
        let d = std::fs::read(std::format!("{}/../mp3core/testdata/vid_hevc10.mp4", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let t = mp3core::mp4::open_video(&mut mp3core::Mem(&d)).unwrap();
        let mut f = FakeVdbox::new(1 << 20, 0x7FF0_0000);
        let (mut vcs, mut dec, nl) = abre(&mut f, &t);
        let (mut viu_b, mut viu_peso) = (false, false);
        for a in &t.samples {
            let nals = crate::h264::split_length_prefixed(&d[a.off as usize..a.off as usize + a.len as usize], nl);
            let (o, _) = dec.decode(&mut f, &mut vcs, &nals).unwrap().unwrap();
            vcs.wait(&mut f, o.fence, 100).unwrap();
            dec.output_done(o.surface);
            let b = f.executed.last().unwrap().clone();
            let mut i = 0;
            let (mut tipo, mut idx, mut bsd) = (9, 0, 0);
            for (k, n) in walk(&b).unwrap() {
                let c = &b[i..i + n];
                match k {
                    HCP_SLICE_STATE => { tipo = c[3] & 3; idx = 0; assert!(c[5] > 2 && c[5] < 200, "começo dos dados da fatia: {}", c[5]); assert!((c[3] >> 6) & 0x3f <= 51); }
                    HCP_REF_IDX_STATE => {
                        idx += 1;
                        assert!(tipo < 2, "fatia I não tem lista");
                        let n = (c[1] >> 1 & 15) as usize + 1;
                        for (j, r) in c[2..18].iter().enumerate() {
                            if j < n { assert!(r >> 15 & 1 == 1 && (r & 0xff) != 0, "a referência tem outro POC"); } else { assert_eq!(*r, 0); }
                        }
                        // em B, a lista 0 começa no passado e a 1 no futuro
                        if tipo == 0 && n > 0 { viu_b = true; let dif = (c[2] & 0xff) as u8 as i8; if c[1] & 1 == 0 { assert!(dif > 0); } }
                    }
                    HCP_WEIGHTOFFSET => viu_peso = true,
                    HCP_BSD_OBJECT => { bsd += 1; assert_eq!(c[2] % 64, 0); if tipo == 0 { assert_eq!(idx, 2); } if tipo == 1 { assert_eq!(idx, 1); } }
                    _ => {}
                }
                i += n;
            }
            assert!(bsd >= 1);
        }
        assert!(viu_b, "o arquivo tem fatias B");
        assert!(viu_peso, "o arquivo tem predição ponderada");
        assert!(f.errors.is_empty());
    }

    #[test]
    fn tamanhos_dos_buffers_iguais_aos_do_driver() {
        // 1920x1080, bloco de 64, 8 bits (conta feita à mão com as fórmulas do gen9_mfd.c; 1088 = múltiplo de 8 codificado)
        assert_eq!(hevc::buf_sizes(1920, 1088, 64, false), [15360, 15360, 9728, 2944, 2688, 1792, 8448, 9216, 5248]);
        assert_eq!(hevc::mv_size(1920, 1088, 64), 60 * 34 * 64);
        assert_eq!(hevc::mv_size(1920, 1088, 16), 30 * 68 * 64);
        let a = hevc::buf_sizes(1920, 1088, 64, true);
        assert_eq!(a[0], 2 * 15360, "10 bits: o dobro");
    }
}
