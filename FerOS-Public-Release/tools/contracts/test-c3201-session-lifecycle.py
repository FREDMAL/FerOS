#!/usr/bin/env python3
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
main = (ROOT / 'system/services/media-svc/src/main.rs').read_text()
present = (ROOT / 'system/services/media-svc/src/present.rs').read_text()
surface = (ROOT / 'system/runtime/media/fermedia/src/surface.rs').read_text()

checks = {
    'pool de saida mantem o epoch da sessao': 'present_epoch: i32' in main and 'present_epoch = self.pres.as_ref().map_or(0, |p| p.epoch())' in main,
    'close aposenta superficies ainda com o cliente': 'if v.out.with_client() > 0' in main and 'RetiredOutput { epoch: v.present_epoch' in main,
    'memoria aposentada so volta ao arena sem clientes': 'if self.retired[i].out.with_client() == 0' in main and 'for b in old.out_bufs { self.arena.put(b); }' in main,
    'K_RELEASE procura sessoes aposentadas': 'for old in &mut self.retired { if old.out.release(i as usize, g)' in main,
    'reciclagem identifica epoch antigo': 'p.drain(|epoch, i, g|' in main and 'find(|v| v.epoch == epoch)' in main,
    'Presenter preserva identificador do epoch nas devolucoes': 'f(h.area, h.id as usize, h.gen as u16)' in present,
    'geracoes de superficies sao globais entre pools': 'static NEXT_SURFACE_GEN: AtomicU32' in surface and 'NEXT_SURFACE_GEN.fetch_add(1, Ordering::Relaxed) as u16' in surface,
    'novo fluxo e validado antes de fechar a sessao atual': (lambda b: b.index('probe else') < b.index('self.close();'))(main[main.index('fn open(&mut self, path: String, len: u64, fd: i64)'):main.index('fn gpu_core', main.index('fn open(&mut self, path: String, len: u64, fd: i64)'))]),
}
failed = [name for name, ok in checks.items() if not ok]
for name, ok in checks.items():
    print(('PASS' if ok else 'FAIL') + ' ' + name)
print(f'{len(checks)-len(failed)}/{len(checks)} contratos C3.201 aprovados')
raise SystemExit(1 if failed else 0)
