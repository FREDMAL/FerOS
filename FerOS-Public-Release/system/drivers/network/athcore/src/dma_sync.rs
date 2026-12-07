//! C3.49: preparação CPU-only de descritores CE7/BMI. Nenhuma fila é publicada.
use crate::qca6174::{DmaPlan, Region};
pub const DESC_BYTES: usize = 8;
pub const PROBE_BYTES: u16 = 4;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepError { MissingRegion, Unaligned, Above4G, OutOfArena, TooSmall }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair { pub src_desc: usize, pub dst_desc: usize, pub tx_buf: usize, pub rx_buf: usize, pub tx_phys: u32, pub rx_phys: u32 }
fn region<'a>(p: &'a DmaPlan, kind: &'static str) -> Option<&'a Region> { p.regions.iter().find(|r| r.ce == 7 && r.kind == kind) }
pub fn prepare_pair(p: &DmaPlan, phys: u64, len: usize) -> Result<Pair, PrepError> {
 if phys & 4095 != 0 { return Err(PrepError::Unaligned); }
 if phys.checked_add(len as u64).filter(|&e| e <= 0x1_0000_0000).is_none() { return Err(PrepError::Above4G); }
 if p.used_bytes > len { return Err(PrepError::TooSmall); }
 let a=region(p,"src_desc").ok_or(PrepError::MissingRegion)?; let b=region(p,"dst_desc").ok_or(PrepError::MissingRegion)?;
 let tx=region(p,"tx_buffers").ok_or(PrepError::MissingRegion)?; let rx=region(p,"rx_buffers").ok_or(PrepError::MissingRegion)?;
 for x in [a,b,tx,rx] { if x.offset.checked_add(x.bytes).filter(|&e| e<=len).is_none() { return Err(PrepError::OutOfArena); } }
 if a.bytes<DESC_BYTES || b.bytes<DESC_BYTES || tx.bytes<4 || rx.bytes<4 { return Err(PrepError::TooSmall); }
 let txp=phys.checked_add(tx.offset as u64).filter(|&v|v<=u32::MAX as u64).ok_or(PrepError::Above4G)? as u32;
 let rxp=phys.checked_add(rx.offset as u64).filter(|&v|v<=u32::MAX as u64).ok_or(PrepError::Above4G)? as u32;
 Ok(Pair{src_desc:a.offset,dst_desc:b.offset,tx_buf:tx.offset,rx_buf:rx.offset,tx_phys:txp,rx_phys:rxp})
}
pub fn encode_desc(addr:u32,n:u16,flags:u16)->[u8;8] { let mut b=[0;8]; b[..4].copy_from_slice(&addr.to_le_bytes()); b[4..6].copy_from_slice(&n.to_le_bytes()); b[6..8].copy_from_slice(&flags.to_le_bytes()); b }
#[cfg(test)] mod tests { use super::*; use crate::qca6174::dma_plan; #[test] fn ce7_pair_valid(){let p=dma_plan().unwrap();let x=prepare_pair(&p,0x0e866000,p.recommended_bytes).unwrap();assert_ne!(x.tx_phys,x.rx_phys);assert!(x.tx_phys<u32::MAX&&x.rx_phys<u32::MAX);} #[test] fn desc_le(){assert_eq!(encode_desc(0x12345678,4,0),[0x78,0x56,0x34,0x12,4,0,0,0]);} #[test] fn rejects_bad_phys(){let p=dma_plan().unwrap();assert_eq!(prepare_pair(&p,0x1001,p.recommended_bytes),Err(PrepError::Unaligned));assert_eq!(prepare_pair(&p,0xfffff000,p.recommended_bytes),Err(PrepError::Above4G));}}


/// C3.50: descoberta e manutenção de linhas de cache para buffers DMA.
/// CLFLUSH escreve de volta e invalida a linha; não habilita DMA nem publica filas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheError { Unsupported, InvalidLineSize, Null, Overflow }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheInfo { pub line_bytes: usize }
pub fn cache_info() -> Result<CacheInfo, CacheError> {
    // CPUID.01H:EDX[19] = CLFSH; EBX[15:8] = tamanho da linha em unidades de 8 bytes.
    let r = core::arch::x86_64::__cpuid(1);
    if r.edx & (1 << 19) == 0 { return Err(CacheError::Unsupported); }
    let line = (((r.ebx >> 8) & 0xff) as usize) * 8;
    if line < 16 || !line.is_power_of_two() { return Err(CacheError::InvalidLineSize); }
    Ok(CacheInfo { line_bytes: line })
}
fn cache_span(start: usize, len: usize, line: usize) -> Result<(usize, usize), CacheError> {
    if len == 0 { return Ok((start, start)); }
    if start == 0 { return Err(CacheError::Null); }
    let end = start.checked_add(len).ok_or(CacheError::Overflow)?;
    let first = start & !(line - 1);
    let last = end.checked_add(line - 1).ok_or(CacheError::Overflow)? & !(line - 1);
    Ok((first, last))
}
/// Executar apenas sobre memória mapeada e válida. CLFLUSH é definido para endereços virtuais.
pub unsafe fn flush_invalidate_range(ptr: *const u8, len: usize) -> Result<usize, CacheError> {
    let info = cache_info()?;
    let (mut p, end) = cache_span(ptr as usize, len, info.line_bytes)?;
    let mut count = 0;
    while p < end {
        core::arch::asm!("clflush [{addr}]", addr = in(reg) p, options(nostack, preserves_flags));
        p += info.line_bytes;
        count += 1;
    }
    core::arch::asm!("mfence", options(nostack, preserves_flags));
    Ok(count)
}

/// C3.51: transfere a propriedade lógica de uma faixa entre CPU e dispositivo.
/// A operação só executa manutenção de cache/barreiras; não inicia DMA.
pub unsafe fn sync_for_device(ptr: *const u8, len: usize) -> Result<usize, CacheError> {
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Release);
    let lines = flush_invalidate_range(ptr, len)?;
    core::arch::asm!("sfence", options(nostack, preserves_flags));
    Ok(lines)
}

/// C3.51: invalida a visão em cache antes da CPU consumir dados do dispositivo.
/// É apenas uma primitiva de sincronização; não prova snooping PCIe.
pub unsafe fn sync_for_cpu(ptr: *const u8, len: usize) -> Result<usize, CacheError> {
    core::arch::asm!("mfence", options(nostack, preserves_flags));
    let lines = flush_invalidate_range(ptr, len)?;
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::Acquire);
    Ok(lines)
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    #[test] fn cache_span_aligns_edges() { assert_eq!(cache_span(0x103f, 2, 64), Ok((0x1000,0x1080))); }
    #[test] fn cache_span_empty() { assert_eq!(cache_span(0x1000, 0, 64), Ok((0x1000,0x1000))); }
    #[test] fn cache_span_rejects_overflow() { assert_eq!(cache_span(usize::MAX-3, 8, 64), Err(CacheError::Overflow)); }
}
