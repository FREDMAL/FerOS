#!/usr/bin/env python3
"""C27.7 — contratos estaticos: a leitura do pendrive que falhava em cadeia, nada que dependa de uma amostra perdida chega
a tela, e a fala dos filmes 5.1 mais alta."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
rd = lambda p: (R / p).read_text()
usb, vid, vt = rd("apps/shell/src/usb.rs"), rd("apps/shell/src/video.rs"), rd("apps/shell/src/videoteste.rs")
lei, msvc = rd("system/services/media-svc/src/leitura.rs"), rd("system/services/media-svc/src/main.rs")
fm = lambda p: rd("system/runtime/media/fermedia/src/" + p)
mp3 = lambda p: rd("system/runtime/media/mp3core/src/" + p)
checks = {
    "cliente USB ocupado nao e erro de leitura": "pub const OCUPADO: i64 = 16;" in usb and "Err(usb::OCUPADO) => break," in vid,
    "a interface so responde 'pronto' com o bloco inteiro": "if n >= want { Some(true) } else { None }" in vid and "erros >= ERROS_LEITURA" in vid,
    "pedido e resposta numerados": "pub fn encode_read(block: u32, window: u64, seq: u32)" in fm("proto.rs") and "pub fn encode_read_done(block: u32, len: u32, seq: u32)" in fm("proto.rs"),
    "o mesmo bloco pedido de novo continua de onde parou": "let mesmo = r.rd.is_some_and(|l| l.block == block && l.win == win);" in vid,
    "resposta de pedido trocado nao conta": "if s != seq && !inteiro { VELHAS.fetch_add(1, Relaxed); return false; }" in lei,
    "bloco incompleto nunca entra no cache": "Some(io) if inteiro && io.len >= quer" in lei and "if v.len() < quer || quer == 0" in lei,
    "a amostra e pedida por tempo, nao 4 vezes": "pub const PRAZO_AMOSTRA_MS: u64 = 6_000;" in lei and "leitura::PRAZO_AMOSTRA_MS" in msvc and "TENTATIVAS" not in lei,
    "GPU: perda espera o quadro-chave e recomeca limpo": "g.espera_chave = true;" in msvc and "g.mostra_de = g.am.v[g.next].pts;" in msvc and "g.espera_chave && g.inflight.is_empty()" in msvc,
    "GPU: quadros antes do quadro-chave do recomeco nao aparecem": "show: mostra, key: s.idr" in msvc and "show: aparece && mostra" in msvc and "show: o.show && mostra" in msvc,
    "erro de decodificacao tambem espera o quadro-chave": msvc.count("ate o proximo quadro-chave nada aparece") >= 4,
    "software: perda espera o quadro-chave": "fn perdeu(&mut self) { self.espera_chave = true; self.perdas += 1; }" in mp3("video.rs") and "amostra_perdida_nunca_vira_borrao" in mp3("video.rs"),
    "H.264: referencia perdida nao vai para a GPU": "!sps.gaps_in_frame_num_allowed" in fm("h264.rs") and "referencia_perdida_nao_vai_para_a_gpu" in fm("gen9/hwavc.rs"),
    "teste do pendrive que trava": "fer.test.video.estol=1" in vt and "--estol" in rd("tools/qemu/test-video-disco.py"),
    "mistura de cinema nos filmes": "pub fn de_51(" in mp3("cinema.rs") and all("cinema" in mp3(f) for f in ("aac.rs", "filme.rs", "opus.rs", "vorbis.rs", "mka.rs")),
    "a mistura antiga (dividir pela soma) saiu": "GANHO_MISTURA" not in mp3("lib.rs") and "fn norma(" not in mp3("filme.rs"),
    "fala de filme 5.1 sai alta": "fn fala_de_filme_5_1_sai_alta" in mp3("aac.rs") and (R / "system/runtime/media/mp3core/testdata/filme51_fala.m4a").exists(),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
