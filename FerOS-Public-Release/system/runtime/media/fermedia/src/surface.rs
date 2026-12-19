//! Gerenciador de superfícies: pools de **tamanho fixo**, alocados uma vez ao abrir o vídeo e reaproveitados até o fim.
//!
//! Dois pools por vídeo:
//! * **decodificação** (interno ao `media-svc`): NV12 **Tile-Y**, o que o MFX escreve; são também as referências do
//!   codec (DPB). Uma superfície só volta a ser livre quando nenhum quadro a usa como referência **e** a GPU já passou
//!   da cerca dela (número de sequência que o anel escreve na página de status ao terminar).
//! * **saída** (compartilhado com a GUI): NV12 ou I420 **linear**, o que o presenter lê sem esforço. A posse anda por
//!   mensagem: motor preenche → `Queued` (avisado ao cliente com índice + geração) → `Client` → o cliente devolve.
//!   A geração impede que uma devolução atrasada (de antes de um seek) libere uma superfície já reaproveitada.
//!
//! Nada aloca por quadro; o teto de memória do vídeo é `n × size` de cada pool, conhecido na abertura.
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

/// C3.201: gerações globais evitam colisão de K_RELEASE entre pools de sessões diferentes.
static NEXT_SURFACE_GEN: AtomicU32 = AtomicU32::new(1);

pub const MAX_SURFACES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Layout {
    /// NV12 em Tile-Y (saída do MFX/HCP).
    Nv12TileY = 1,
    /// NV12 linear (Y, depois UV intercalado).
    Nv12Linear = 2,
    /// I420 linear (Y, U, V) — o que os decodificadores por software entregam.
    I420Linear = 3,
}

impl Layout {
    pub fn from_u8(v: u8) -> Option<Layout> { match v { 1 => Some(Layout::Nv12TileY), 2 => Some(Layout::Nv12Linear), 3 => Some(Layout::I420Linear), _ => None } }
}

const fn align(v: u32, a: u32) -> u32 { (v + a - 1) / a * a }

/// Geometria de uma superfície (deslocamentos em bytes a partir do começo dela).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfDesc {
    pub layout: Layout,
    /// Tamanho visível (pixels).
    pub width: u32,
    pub height: u32,
    /// Bytes por linha do Y (o croma usa o mesmo passo no NV12, metade no I420).
    pub pitch: u32,
    /// Começo do UV (NV12) ou do U (I420).
    pub uv_off: u32,
    /// Começo do V (só I420).
    pub v_off: u32,
    /// Bytes totais, múltiplo de 4 KiB.
    pub size: u32,
}

impl SurfDesc {
    /// Superfície do MFX: largura alinhada a 128 (um tile), altura a 32; o UV começa numa linha de tile
    /// (`y_cb_offset` do `MFX_SURFACE_STATE`), como o i965 aloca.
    pub fn nv12_tiley(width: u32, height: u32) -> SurfDesc {
        let pitch = align(width.max(1), 128);
        let ah = align(height.max(1), 32);
        let ch = align(height.max(1).div_ceil(2), 32);
        SurfDesc { layout: Layout::Nv12TileY, width, height, pitch, uv_off: pitch * ah, v_off: 0, size: align(pitch * (ah + ch), 4096) }
    }
    /// C3.177: NV12 linear que o plano de vídeo da Intel consegue varrer: passo em 64 B e o UV começando em 4 KiB
    /// (o `PLANE_AUX_DIST` conta em páginas). A GUI lê igual ao `nv12_linear` (o desc leva o `uv_off`).
    pub fn nv12_scanout(width: u32, height: u32) -> SurfDesc {
        let pitch = align(width.max(1), 64);
        let uv = align(pitch * height, 4096);
        SurfDesc { layout: Layout::Nv12Linear, width, height, pitch, uv_off: uv, v_off: 0, size: align(uv + pitch * height.div_ceil(2), 4096) }
    }
    pub fn nv12_linear(width: u32, height: u32) -> SurfDesc {
        let pitch = align(width.max(1), 64);
        let uv = pitch * height;
        SurfDesc { layout: Layout::Nv12Linear, width, height, pitch, uv_off: uv, v_off: 0, size: align(uv + pitch * height.div_ceil(2), 4096) }
    }
    pub fn i420(width: u32, height: u32) -> SurfDesc {
        let pitch = align(width.max(1), 64);
        let cp = pitch / 2;
        let ch = height.div_ceil(2);
        let u = pitch * height;
        SurfDesc { layout: Layout::I420Linear, width, height, pitch, uv_off: u, v_off: u + cp * ch, size: align(u + 2 * cp * ch, 4096) }
    }
    /// Linhas de Y antes do UV (campo do `MFX_SURFACE_STATE`).
    pub fn y_cb_offset_rows(&self) -> u32 { self.uv_off / self.pitch }
    /// Passo do croma.
    /// C27.5: a superfície inteira em preto (Y 16, croma neutro 128). Memória zerada, em YUV, é verde.
    pub fn fill_black(&self, b: &mut [u8]) {
        let end = (self.size as usize).min(b.len());
        let uv = (self.uv_off as usize).min(end);
        b[..uv].fill(16);
        b[uv..end].fill(128);
    }
    pub fn c_pitch(&self) -> u32 { if self.layout == Layout::I420Linear { self.pitch / 2 } else { self.pitch } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    Free,
    /// O motor está escrevendo (CPU ou GPU).
    Engine,
    /// Pronta, avisada ao cliente, ainda não confirmada.
    Queued,
    /// Com o cliente (presenter).
    Client,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub owner: Owner,
    /// Sobe a cada reaproveitamento.
    pub gen: u16,
    /// Referências do codec (DPB) que ainda usam esta superfície.
    pub refs: u8,
    /// Número de sequência da GPU que precisa ter passado para o conteúdo valer (0 = escrito pela CPU).
    pub fence: u32,
    /// Instante de exibição (microssegundos), quando `Queued`/`Client`.
    pub pts_us: i64,
}

/// A GPU já chegou em `fence`? (comparação com volta: o contador é de 32 bits)
pub fn fence_passed(hw_seq: u32, fence: u32) -> bool { fence == 0 || hw_seq.wrapping_sub(fence) as i32 >= 0 }

pub struct Pool { pub desc: SurfDesc, slots: Vec<Slot> }

impl Pool {
    pub fn new(n: usize, desc: SurfDesc) -> Pool {
        let n = n.clamp(1, MAX_SURFACES);
        Pool { desc, slots: alloc::vec![Slot { owner: Owner::Free, gen: 0, refs: 0, fence: 0, pts_us: 0 }; n] }
    }
    pub fn len(&self) -> usize { self.slots.len() }
    pub fn is_empty(&self) -> bool { self.slots.is_empty() }
    pub fn slot(&self, i: usize) -> Option<&Slot> { self.slots.get(i) }
    pub fn bytes(&self) -> u64 { self.desc.size as u64 * self.slots.len() as u64 }
    fn is_free(s: &Slot) -> bool { s.owner == Owner::Free && s.refs == 0 }
    pub fn free_count(&self) -> usize { self.slots.iter().filter(|s| Self::is_free(s)).count() }
    /// Pega uma superfície livre para escrever. A geração sobe (devoluções antigas deixam de valer).
    pub fn acquire(&mut self) -> Option<(usize, u16)> {
        let i = self.slots.iter().position(Self::is_free)?;
        let s = &mut self.slots[i];
        s.owner = Owner::Engine;
        s.gen = NEXT_SURFACE_GEN.fetch_add(1, Ordering::Relaxed) as u16;
        s.fence = 0;
        Some((i, s.gen))
    }
    /// Pega uma superfície específica que está livre do motor/cliente, mesmo presa como referência (VP9
    /// `show_existing_frame`: a referência vai para a saída de novo). A geração sobe.
    pub fn take(&mut self, i: usize) -> Option<u16> {
        let s = self.slots.get_mut(i)?;
        if s.owner != Owner::Free { return None; }
        s.owner = Owner::Engine;
        s.gen = NEXT_SURFACE_GEN.fetch_add(1, Ordering::Relaxed) as u16;
        Some(s.gen)
    }
    pub fn set_fence(&mut self, i: usize, seq: u32) { if let Some(s) = self.slots.get_mut(i) { s.fence = seq; } }
    pub fn add_ref(&mut self, i: usize) { if let Some(s) = self.slots.get_mut(i) { s.refs = s.refs.saturating_add(1); } }
    pub fn drop_ref(&mut self, i: usize) { if let Some(s) = self.slots.get_mut(i) { s.refs = s.refs.saturating_sub(1); } }
    /// O motor terminou de escrever e não vai mostrar esta (só referência, ou já convertida para a saída).
    pub fn done(&mut self, i: usize) { if let Some(s) = self.slots.get_mut(i) { if s.owner == Owner::Engine { s.owner = Owner::Free; } } }
    /// Pronta para o cliente.
    pub fn queue(&mut self, i: usize, pts_us: i64) -> bool {
        match self.slots.get_mut(i) { Some(s) if s.owner == Owner::Engine => { s.owner = Owner::Queued; s.pts_us = pts_us; true } _ => false }
    }
    /// O cliente recebeu o aviso.
    pub fn give(&mut self, i: usize) -> bool {
        match self.slots.get_mut(i) { Some(s) if s.owner == Owner::Queued => { s.owner = Owner::Client; true } _ => false }
    }
    /// O cliente devolveu. Só vale com a geração certa.
    pub fn release(&mut self, i: usize, gen: u16) -> bool {
        match self.slots.get_mut(i) {
            Some(s) if s.gen == gen && matches!(s.owner, Owner::Client | Owner::Queued) => { s.owner = Owner::Free; true }
            _ => false,
        }
    }
    /// Pulo/fechamento: tudo que estava indo para o cliente volta (as que ele ainda segura voltam quando ele devolver;
    /// a geração nova não deixa nada antigo valer).
    pub fn flush_queued(&mut self) { for s in &mut self.slots { if s.owner == Owner::Queued { s.owner = Owner::Free; } } }
    /// Esquece as referências do codec (decodificador novo depois de um pulo).
    pub fn drop_all_refs(&mut self) { for s in &mut self.slots { s.refs = 0; if s.owner == Owner::Engine { s.owner = Owner::Free; } } }
    pub fn queued(&self) -> usize { self.slots.iter().filter(|s| s.owner == Owner::Queued).count() }
    pub fn with_client(&self) -> usize { self.slots.iter().filter(|s| s.owner == Owner::Client).count() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_follow_the_mfx_rules_and_are_page_sized() {
        let t = SurfDesc::nv12_tiley(1920, 1088);
        assert_eq!((t.pitch, t.y_cb_offset_rows()), (1920, 1088));
        assert_eq!(t.size % 4096, 0);
        assert_eq!(t.size, 1920 * (1088 + 544));
        let odd = SurfDesc::nv12_tiley(1000, 562);
        assert_eq!(odd.pitch, 1024);
        assert_eq!(odd.y_cb_offset_rows(), 576, "altura alinhada a 32");
        let i = SurfDesc::i420(1280, 720);
        assert_eq!((i.pitch, i.c_pitch(), i.uv_off, i.v_off), (1280, 640, 1280 * 720, 1280 * 720 + 640 * 360));
        assert!(i.size >= 1280 * 720 * 3 / 2);
        let n = SurfDesc::nv12_linear(854, 480);
        assert_eq!(n.pitch, 896);
        assert!(n.size as usize >= 896 * 480 + 896 * 240);
    }

    #[test]
    fn surfaces_cycle_without_allocating_and_stale_releases_are_ignored() {
        let mut p = Pool::new(3, SurfDesc::i420(64, 64));
        let (a, ga) = p.acquire().unwrap();
        assert!(p.queue(a, 1000));
        assert!(p.give(a));
        let (b, _) = p.acquire().unwrap();
        let (c, _) = p.acquire().unwrap();
        assert!(p.acquire().is_none(), "teto fixo: 3");
        assert!(!p.release(a, ga.wrapping_add(1)), "geração errada");
        assert!(p.release(a, ga));
        let (a2, ga2) = p.acquire().unwrap();
        assert_eq!(a2, a);
        assert_ne!(ga2, ga);
        assert!(!p.release(a2, ga), "devolução de antes do reaproveitamento");
        // referência do codec segura a superfície mesmo depois de "done"
        p.add_ref(b); p.done(b);
        p.done(c);
        assert_eq!(p.free_count(), 1);
        p.drop_ref(b);
        assert_eq!(p.free_count(), 2);
        // pulo: o que estava na fila volta
        assert!(p.queue(a2, 5)); p.flush_queued();
        assert_eq!(p.free_count(), 3);
    }

    #[test]
    fn fences_compare_across_the_32_bit_wrap() {
        assert!(fence_passed(5, 5));
        assert!(fence_passed(6, 5));
        assert!(!fence_passed(4, 5));
        assert!(fence_passed(2, u32::MAX - 1), "depois da volta");
        assert!(!fence_passed(u32::MAX - 1, 2));
        assert!(fence_passed(0, 0) && fence_passed(123, 0), "0 = CPU, sempre válido");
    }
}
