#!/usr/bin/env python3
"""C27.5 — contratos estaticos: segurar/dois toques, som acima de 100 %, video sem verde e sem esperar o disco."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
core = lambda p: rd("sdk/fer-core/src/" + p)
sel, ops, somui, qs, prefs = core("shell/vids/sel.rs"), core("shell/files/ops.rs"), core("shell/somui.rs"), core("shell/qs.rs"), core("prefs.rs")
mix, rea, cod, aud = (rd("system/drivers/audio/hdacore/src/" + p) for p in ("mix.rs", "realce.rs", "codec.rs", "driver.rs"))
msvc, leit, pres = (rd("system/services/media-svc/src/" + p) for p in ("main.rs", "leitura.rs", "present.rs"))
fm = lambda p: rd("system/runtime/media/fermedia/src/" + p)
gui = rd("apps/shell/src/video.rs")
checks = {
    "Videos: um toque seleciona, o segundo abre": "} else if o.sel.as_deref() == Some(path) {" in sel and "self.vids_card_tap(&p)" in core("shell/vids.rs"),
    "segurar abre o menu com copiar e selecionar tudo (Arquivos e Videos)": "self.open_menu(h.x, h.y, Some(n));" in ops and "acts.extend([VAct::Copy, VAct::Fav, VAct::SelectAll, VAct::Delete])" in sel,
    "quadradinhos de selecao nos dois apps": "fn checkbox(" in ops and "files::checkbox(" in sel,
    "a folga do toque acompanha o tamanho da tela": "let s = TAP_SLOP * self.u.max(1.0);" in core("shell.rs"),
    "copiar no Videos chega ao Arquivos, dentro ou fora da interface": all("CTL_CLIP" in t for t in (sel, core("shell/mediaremote.rs"), rd("apps/shell/src/fileshost.rs"), rd("apps/files/src/main.rs"))),
    "acima de 100% so depois do aviso sobre a audicao": "fn ask_volume_boost" in somui and "problemas na audição" in somui and "v.clamp(0.0, self.volume_max())" in core("shell.rs"),
    "o aparelho nunca liga acima de 100%": "volume: pct(volume)" in prefs and "x.clamp(0.0, 1.0) * 100.0" in prefs,
    "o limitador vale sempre e o reforco nao alcanca os sons da interface": "self.limiter.run(" in mix and "self.master.min(VOLUME_BOOST)" in mix,
    "EAPD automatico do Realtek desligado na partida": "self.realtek_eapd(h, l);" in cod and "0x0298" in cod,
    "a copia do mixer nao desfaz a escolha do realce": "cp.set_enhanced(mix.enhanced());" in aud,
    "o tamanho da imagem vem do fluxo, nao da etiqueta do MP4": "match s.visible_size().0 { 0 => width, w => w }" in fm("probe.rs"),
    "nenhuma superficie comeca zerada (verde)": "surf_desc.fill_black(sf.bytes())" in msvc and msvc.count("fill_black(b.bytes())") >= 2 and "pad_black(dst, dd, w, h);" in fm("vpe.rs"),
    "imagem sem nenhuma referencia nao vai para a GPU": "!self.dpb.iter().any(|r| r.surface.is_some()) { return Err(Error::Bitstream); }" in fm("h264.rs"),
    "amostra que nao veio e pedida de novo, nao pulada": "leitura::PRAZO_AMOSTRA_MS" in msvc,  # C27.7: por tempo (6 s), nao 4 vezes
    "a cor do primeiro quadro da GPU tambem e conferida": "csum" in msvc,
    "quadro de outra geracao de superficies e devolvido sem olhar": "if f.serial != o.serial {" in gui and "serial: h.area as u8" in pres,
    "o arquivo e lido antes de fazer falta": "v.cache.adianta_proxy(&svc.link, v.len)" in msvc and "Adiantado::comeca(fd, len, b)" in leit,
    "o diagnostico nao grava com o video andando": "if v.clock_moving && andou { self.diag_ms = now; return; }" in msvc,
    "o salto para o quadro-chave arredonda": "fermedia::sync::to_ticks(target_s, g.timescale)" in msvc,
    "superficies repartidas em pedacos grandes": "fermedia::arena::Ranges::new(want)" in msvc and "SHM_SLOTS: usize = 128" in rd("kernel/src/ipc/shm.rs"),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
