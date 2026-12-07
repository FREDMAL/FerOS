#!/usr/bin/env python3
"""C3.126 — gera os fluxos H.264 de teste do FerMedia (libx264) e o gabarito tirado do ffmpeg:
* <nome>.h264    : Annex-B
* <nome>.slices  : por slice, campos do cabecalho e a POSICAO DO 1o MACROBLOCO (bit), do filtro trace_headers
* <nome>.order   : ordem de exibicao (indice da unidade de acesso em ordem de decodificacao), do decodificador do ffmpeg
Uso: python3 tools/generators/gen-fermedia-h264-fixtures.py system/runtime/media/fermedia/testdata"""
import json, re, subprocess, sys
from pathlib import Path

OUT = Path(sys.argv[1])
SRC = "testsrc2=size={s}:rate=25,fade=in:0:8,fade=out:16:8"
CASES = {
    "base":  ("112x64", 30, ["-profile:v", "baseline", "-x264-params", "slices=2:keyint=10:scenecut=0:ref=3"]),
    "main":  ("128x96", 24, ["-profile:v", "main", "-x264-params", "bframes=3:b-pyramid=normal:ref=4:slices=3:weightp=2:weightb=1:keyint=12:scenecut=0"]),
    "high":  ("144x80", 24, ["-profile:v", "high", "-x264-params", "bframes=2:b-pyramid=strict:ref=3:8x8dct=1:cqm=jvt:deblock=-2,1:direct=temporal:weightb=1:keyint=24:scenecut=0"]),
    "nodbk": ("96x64", 12, ["-profile:v", "high", "-x264-params", "bframes=1:ref=2:no-deblock=1:keyint=6:scenecut=0:slices=2"]),
    "inter": ("128x96", 6, ["-profile:v", "high", "-flags", "+ildct", "-x264-params", "interlaced=1:bframes=0:keyint=6"]),
}
FIELDS = ["first_mb_in_slice", "slice_type", "frame_num", "pic_order_cnt_lsb", "num_ref_idx_l0_active_minus1", "num_ref_idx_l1_active_minus1",
          "slice_qp_delta", "disable_deblocking_filter_idc", "slice_alpha_c0_offset_div2", "slice_beta_offset_div2", "luma_log2_weight_denom", "direct_spatial_mv_pred_flag"]
LINE = re.compile(r"^(\d+)\s+(\S+)\s+([01]+) = (-?\d+)$")

def trace(path):
    p = subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "trace", "-i", str(path), "-c", "copy", "-bsf:v", "trace_headers", "-f", "null", "-"], capture_output=True, text=True)
    return [re.sub(r"^\[trace_headers @ 0x[0-9a-f]+\] ", "", l) for l in p.stderr.splitlines() if "[trace_headers" in l]

for name, (size, n, args) in CASES.items():
    h = OUT / f"{name}.h264"
    subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", SRC.format(s=size), "-frames:v", str(n), "-c:v", "libx264", *args, "-f", "h264", str(h)], check=True)
    out, cur, last = [], None, None
    for l in trace(h) + ["Slice Header"]:
        if l.startswith(("Slice Header", "Packet:", "Sequence Parameter", "Picture Parameter", "Supplemental")):
            if cur is not None:
                cur["end"] = last
                out.append(cur)
            cur = {"mods": [], "mmco": []} if l.startswith("Slice Header") else None
            continue
        m = LINE.match(l.strip())
        if not m or cur is None: continue
        pos, key, bits, val = int(m[1]), m[2], m[3], int(m[4])
        last = pos + len(bits)
        k = re.sub(r"\[.*", "", key)
        if k in FIELDS: cur[k] = val
        if k == "modification_of_pic_nums_idc": cur["mods"].append(str(val))
        if k in ("abs_diff_pic_num_minus1", "long_term_pic_num"): cur["mods"][-1] += f":{val}"
        if k == "memory_management_control_operation": cur["mmco"].append(str(val))
        if k in ("difference_of_pic_nums_minus1", "long_term_frame_idx", "max_long_term_frame_idx_plus1") and cur["mmco"]: cur["mmco"][-1] += f":{val}"
    with open(OUT / f"{name}.slices", "w") as f:
        for s in out:
            f.write(" ".join(f"{k}={s[k]}" for k in FIELDS if k in s) + f" end={s['end']} mods={','.join(s['mods']) or '-'} mmco={','.join(s['mmco']) or '-'}\n")
    fr = json.loads(subprocess.run(["ffprobe", "-v", "error", "-show_frames", "-show_entries", "frame=pkt_pos", "-of", "json", str(h)], capture_output=True, text=True).stdout)["frames"]
    pos = [int(f["pkt_pos"]) for f in fr]
    srt = sorted(pos)
    (OUT / f"{name}.order").write_text(" ".join(str(srt.index(p)) for p in pos) + "\n")
    print(name, h.stat().st_size, "bytes,", len(out), "slices,", len(pos), "quadros")
