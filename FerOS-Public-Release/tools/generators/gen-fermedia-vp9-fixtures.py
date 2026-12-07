#!/usr/bin/env python3
"""C3.127 — gabarito dos cabecalhos VP9 dos WebM de teste do player, tirado do filtro trace_headers do ffmpeg:
uma linha por quadro (superquadros incluidos) com os campos que o HCP precisa e o tamanho do cabecalho nao comprimido.
Uso: python3 tools/generators/gen-fermedia-vp9-fixtures.py system/runtime/media/mp3core/testdata system/runtime/media/fermedia/testdata"""
import re, subprocess, sys
from pathlib import Path
SRC, OUT = Path(sys.argv[1]), Path(sys.argv[2])
KEYS = ["profile_low_bit", "show_existing_frame", "frame_to_show_map_idx", "frame_type", "show_frame", "error_resilient_mode", "intra_only",
        "reset_frame_context", "refresh_frame_flags", "refresh_frame_context", "frame_parallel_decoding_mode", "frame_context_idx",
        "loop_filter_level", "loop_filter_sharpness", "base_q_idx", "segmentation_enabled", "tile_rows_log2", "header_size_in_bytes",
        "allow_high_precision_mv", "is_filter_switchable", "raw_interpolation_filter_type"]
LINE = re.compile(r"^(\d+)\s+(\S+)\s+([01]*) = (-?\d+)$")
for name in ["vid_vp9", "vid_vp9odd"]:
    p = subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "trace", "-i", str(SRC / f"{name}.webm"), "-c", "copy", "-bsf:v", "trace_headers", "-f", "null", "-"], capture_output=True, text=True)
    lines = [re.sub(r"^.*\[trace_headers @ 0x[0-9a-f]+\] ", "", l) for l in p.stderr.splitlines() if "[trace_headers" in l]
    frames, cur = [], None
    for l in lines:
        if l.strip() == "Frame":
            if cur: frames.append(cur)
            cur = {}
            continue
        if cur is None: continue
        m = re.match(r"Frame:\s+size (\d+)x(\d+)", l.strip())
        if m: cur["w"], cur["h"] = m[1], m[2]; continue
        m = LINE.match(l.strip())
        if not m: continue
        pos, key, bits, val = int(m[1]), re.sub(r"\[.*", "", m[2]), m[3], int(m[4])
        if key == "ref_frame_idx": cur.setdefault("refs", []).append(str(val))
        if key in KEYS: cur[key] = val
        if key == "header_size_in_bytes": cur["uncomp_bytes"] = (pos + len(bits) + 7) // 8
        if key == "show_existing_frame" and val == 1: cur["uncomp_bytes"] = 1
    if cur: frames.append(cur)
    with open(OUT / f"{name}.vp9frames", "w") as f:
        for c in frames:
            refs = c.pop("refs", [])
            f.write(" ".join(f"{k}={v}" for k, v in c.items()) + f" refs={','.join(refs) or '-'}\n")
    print(name, len(frames), "quadros")
