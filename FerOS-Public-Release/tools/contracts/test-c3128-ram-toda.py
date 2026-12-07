#!/usr/bin/env python3
"""C3.128: o kernel usa TODA a RAM (antes: uma faixa so, abaixo de 1 GiB).

Contratos de texto sobre o codigo; a logica (planejador, alocador, zona DMA32) e testada em `kernel/src/mem/frames.rs`
(cargo test no host). O boot real so se confere no Surface Go: a serial deve mostrar `[MM-C3128] faixa #...` e
`[MM-C3128] pool: ...` com o total perto da RAM instalada.
"""
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
K = ROOT / 'kernel/src'
fr = (K / 'mem/frames.rs').read_text()
mm = (K / 'mem/kernel_space.rs').read_text()
main = (K / 'init/mod.rs').read_text()
img = (K / 'proc/image.rs').read_text()
mk = (ROOT / 'Makefile').read_text()

checks = {
    # pool de varias faixas
    'frames.rs e modulo puro do kernel': 'pub mod frames;' in (ROOT / 'kernel/src/mem/mod.rs').read_text() and 'pub struct Frames' in fr,
    'pool ate 32 GiB (C3.133; era 16) e 32 faixas': 'pub const MAX_FRAMES: usize = 8 << 20;' in fr and 'pub const MAX_REGIONS: usize = 32;' in fr,
    'mapa de bits (1 bit por pagina) no lugar do vetor de bool': 'static mut BITS: [u64; MAX_POOL_FRAMES / 64]' in mm and 'USED' not in mm,
    'MAX_POOL_FRAMES vem do frames.rs': 'pub const MAX_POOL_FRAMES: usize = crate::mem::frames::MAX_FRAMES;' in mm,
    'init_pool usa todas as faixas (frames::plan)': 'crate::mem::frames::plan(&ram[..nr], &res[..n_res], 64, MAX_POOL_FRAMES)' in mm,
    # reservas continuam fechadas
    'EFI Runtime continua reservado': 'res[2 + nm + i] = range' in mm and 'EFI_RUNTIME_RESERVED' in mm,
    'faixa do Surface Go (C3.84) continua fora': '(0x8bcd_e000, 0x8bed_e000)' in mm,
    'planejador falha fechado (reserva invalida ou demais)': 'reserved.len() > MAX_RESERVED || reserved.iter().any(|&(a, b)| a >= b)' in fr
        and 'pool automatico BLOQUEADO, usando fallback .bss' in mm,
    'reserva do Surface nao e descartada em silencio': 'if n_res < res.len() { res[n_res]' not in mm,
    # politica de alocacao
    'paginas avulsas de cima para baixo': 'fn alloc(&mut self)' in fr and 'self.top[k]' in fr,
    'blocos contiguos so abaixo de 4 GiB (DMA32)': 'r.base >= DMA32 { continue; }' in fr and '> DMA32 { break; }' in fr
        and 'contiguous_blocks_never_come_from_above_4_gib' in fr,
    'nada acima de 1 GiB antes da identidade alta': 'high_ready' in fr and 'frames().high_ready = true;' in mm,
    # identidade alta
    'RAM acima de 1 GiB alinhada a 2 MiB': 'if pa >= LOW_IDENTITY { HUGE } else { PAGE }' in fr,
    'corte do teto respeita 2 MiB acima de 1 GiB': 'end = end / HUGE * HUGE' in fr,
    'identidade alta: 2 MiB, RW, NX, so supervisor': 'a | paging::PRESENT | paging::WRITE | paging::HUGE | paging::NX' in mm
        and 'r.base >= 1 << 30' in mm,
    'identidade alta nao pisa no framebuffer nem em PD existente': 'if pdpe & paging::HUGE == 0' in mm
        and 'm.table_read(pdh, idx) & paging::PRESENT == 0' in mm,
    # liberacao segura
    'liberar duas vezes ou fora do pool para o kernel': 'frame fora do pool ou liberado duas vezes' in mm,
    # log de boot
    'serial mostra cada faixa e o total': '[MM-C3128] faixa #' in mm and '[MM-C3128] pool:' in mm and 'acima de 1 GiB' in mm,
    # testes do kernel no host voltaram a rodar
    'teste de imagem grande usa o teto atual': 'MAX_IMAGE_PAGES as u32 / 2 + 512' in img,
    # C14: declarados nos modulos pais (ipc/, arch/x86_64/) com cfg(any(target_os = "none", test))
    'shm e arch compilam nos testes do kernel': '#[cfg(any(target_os = "none", test))]\npub mod shm;' in (Path(__file__).resolve().parents[2] / "kernel/src/ipc/mod.rs").read_text()
        and '#[cfg(any(target_os = "none", test))]\npub mod cpu;' in (Path(__file__).resolve().parents[2] / "kernel/src/arch/x86_64/mod.rs").read_text(),
    'contrato ligado ao make test-c3-contracts': 'test-c3128-ram-toda.py' in mk,
}

for name, ok in checks.items():
    print(('ok   - ' if ok else 'FAIL - ') + name)
assert all(checks.values())
print(f'C3.128 RAM toda: {len(checks)} contratos ok')
