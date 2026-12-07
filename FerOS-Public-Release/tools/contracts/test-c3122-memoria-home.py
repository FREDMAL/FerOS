#!/usr/bin/env python3
"""C3.122 — contratos estaticos: busca fixa no painel do meio, rolagem dos aplicativos abertos e memoria (alocador e
buffers de video). Nao substitui medir no Surface Go."""
from pathlib import Path

R = Path(__file__).resolve().parents[2]
U = R 
shell = (U / "sdk/fer-core/src/shell.rs").read_text()
win = (U / "sdk/fer-core/src/shell/win.rs").read_text()
vid = (U / "sdk/fer-core/src/shell/video.rs").read_text()
browser = (U / "sdk/fer-core/src/shell/browser.rs").read_text()
pool = (U / "system/runtime/fer-rt/src/alloc_pool.rs").read_text()
rt = (U / "system/runtime/fer-rt/src/rt.rs").read_text()
mv = (U / "system/runtime/media/mp3core/src/video.rs").read_text()
gvideo = (U / "apps/shell/src/video.rs").read_text()
gmain = (U / "apps/shell/src/main.rs").read_text()
build = (R / "tools/build/build-userland.sh").read_text()

checks = {
    "busca desliza com o painel do meio": "let sr = Rect::new(self.ox + (w - sw) / 2.0, 54.0 * u, sw, 43.0 * u);" in shell,
    "busca so aceita toque com o painel do meio parado": "if self.ox.abs() < 1.0 { self.hit_search = Some(sr); }" in shell,
    "busca nao rola com a grade (icones recortados abaixo dela)": "let area = Rect::new(self.ox, grid_top," in shell and "self.cv.clip_intersect(area);" in shell,
    "aplicativos abertos: estado de rolagem": "pub sw_scroll: f32," in win and "pub sw_max: f32," in win,
    "aplicativos abertos: arrastar na vertical rola": "Cards { x0: f32, y0: f32, moved: bool, s0: f32, vert: bool }" in shell and "self.win_switcher_drag(s0 - dy);" in shell,
    "aplicativos abertos: arremesso e elastico com a fisica da grade": "fn fling_step(" in shell and "fling_step(&mut x, &mut v, self.win.sw_max, dt, self.u)" in win,
    "aplicativos abertos: lista recortada entre cabecalho e 'Fechar todos'": "let view = Rect::new(ox, 88.0 * u, w, (h - 100.0 * u - 88.0 * u).max(0.0));" in win,
    "aplicativos abertos: so a parte visivel responde ao toque": "let y0 = r.y.max(view.y);" in win,
    "alocador: blocos grandes viram extensoes livres que se fundem": "unsafe fn dealloc_large(" in pool and "funde com a seguinte" in pool and "funde com a anterior" in pool,
    "alocador: extensao no topo volta para a arena": "volta para o \"bump\"" in pool and "self.next = start;" in pool,
    "alocador: grandes arredondados a pagina, nao a potencia de 2": "fn large_block(" in pool,
    "alocador: pequenos agrupados em pedacos de 64 KiB": "const SMALL_CHUNK: usize = 1 << LARGE_SHIFT;" in pool,
    "alocador: heap de 1 pagina (disk-svc) continua funcionando": "c3122_one_page_heap_still_works_like_before" in pool and "--heap-pages 1 " in build,
    "realloc sem copia quando cabe no mesmo bloco": "unsafe fn realloc(" in rt and "ClassAlloc::same_block(" in rt,
    # C22.5: o arquivo do disco nem vem inteiro para a RAM: lido aos pedacos (cache de 2 MiB), sem copia nem reserva
    "video: arquivo do disco lido aos pedacos (sem copia inteira na RAM)": "Data::File(k)" in gvideo and "kfile::KFile::open(path)" in gvideo,
    "video: teto fixo do pool de quadros": "pub const FRAME_POOL_MAX: usize = 3;" in mv and "self.pool.len() < FRAME_POOL_MAX" in mv,
    "video: RGB devolvido ao heap com o plano ativo": "self.video.frame = None;\n        self.video.spare = None;" in vid,
    "navegador: imagem decodificada sem segunda copia": "ImgState::Ready(Canvas::from_px(img.w as usize, img.h as usize, img.px))" in browser,
    "paginas do net-svc lidas com reserva": "out.try_reserve_exact((len as usize).min(max))" in gmain,
}
for name, ok in checks.items():
    print(("OK" if ok else "FAIL") + " - " + name)
if not all(checks.values()):
    raise SystemExit(1)
