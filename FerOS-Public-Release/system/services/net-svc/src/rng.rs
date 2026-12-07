//! Entropia para o TLS. **Sem RDRAND nao ha HTTPS**: um TLS com chaves previsiveis seria pior que nenhum.
//!
//! O kernel do Fer ainda nao tem gerador de numeros aleatorios. Usamos a instrucao `RDRAND` (CPUID.1:ECX[30]), que o
//! Intel Pentium Gold 4415Y do Surface Go tem. O `qemu64` padrao NAO tem: rode o QEMU com `-cpu max` (ou `host` com KVM).
//! A saida do RDRAND ja vem condicionada pelo proprio hardware (DRBG AES-CTR da Intel) e e usada direto (nao ha SHA-256 extra aqui).
use core::arch::x86_64::{__cpuid, _rdrand64_step};

pub fn available() -> bool { __cpuid(1).ecx & (1 << 30) != 0 }

fn rdrand64() -> Option<u64> {
    for _ in 0..16 {
        let mut v = 0u64;
        if unsafe { _rdrand64_step(&mut v) } == 1 { return Some(v); }
    }
    None
}

/// Preenche `out` com bytes do RDRAND. `Err` se o hardware falhar (nunca devolve bytes fracos).
pub fn fill(out: &mut [u8]) -> Result<(), ()> {
    if !available() { return Err(()); }
    for chunk in out.chunks_mut(8) {
        let v = rdrand64().ok_or(())?;
        chunk.copy_from_slice(&v.to_le_bytes()[..chunk.len()]);
    }
    Ok(())
}

fn custom(buf: &mut [u8]) -> Result<(), getrandom::Error> { fill(buf).map_err(|_| getrandom::Error::UNSUPPORTED) }
getrandom::register_custom_getrandom!(custom);
