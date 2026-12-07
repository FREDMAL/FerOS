"""Le (como TEXTO, sem compilar nem executar) as tabelas de vp9_probs.c do intel-vaapi-driver e monta o FRAME_CONTEXT
de 2048 bytes que o HCP le, na ordem dos campos de vp9_probs.h. Uso: gen_vp9_probs.py vp9_probs.c saida.rs"""
import re, sys
src = open(sys.argv[1]).read()
src = re.sub(r"/\*.*?\*/", "", src, flags=re.S)
src = re.sub(r"//[^\n]*", "", src)
def table(name, n):
    m = re.search(r"\b" + re.escape(name) + r"\b[^=;]*=\s*\{", src)
    assert m, name
    i, depth = m.end(), 1
    while depth:
        c = src[i]; depth += (c == "{") - (c == "}"); i += 1
    nums = [int(x) for x in re.findall(r"-?\d+", src[m.end():i])]
    assert len(nums) == n, (name, len(nums), n)
    return nums
fc = lambda: bytearray(2048)
def put(b, off, vals): b[off:off + len(vals)] = bytes(vals)
OFF = dict(tx=0, coef4=64, coef8=64 + 396, coef16=64 + 792, coef32=64 + 1188, skip=1664, inter_mode=1667, interp=1688, intra_inter=1696,
           comp_inter=1700, single_ref=1705, comp_ref=1715, y_mode=1720, partition=1756, nmvc=1804, uv_mode=1920, seg_tree=2010, seg_pred=2017)
common = [("tx", "default_tx_probs", 12), ("coef4", "default_coef_probs_4x4", 396), ("coef8", "default_coef_probs_8x8", 396),
          ("coef16", "default_coef_probs_16x16", 396), ("coef32", "default_coef_probs_32x32", 396), ("skip", "default_skip_probs", 3),
          ("seg_tree", "default_seg_tree_probs", 7), ("seg_pred", "default_seg_pred_probs", 3)]
key, inter = fc(), fc()
for k, n, c in common:
    v = table(n, c); put(key, OFF[k], v); put(inter, OFF[k], v)
put(key, OFF["partition"], table("vp9_kf_partition_probs", 48))
put(key, OFF["uv_mode"], table("vp9_kf_uv_mode_prob", 90))
for k, n, c in [("inter_mode", "default_inter_mode_probs", 21), ("interp", "default_switchable_interp_prob", 8), ("intra_inter", "default_intra_inter_p", 4),
                ("comp_inter", "default_comp_inter_p", 5), ("single_ref", "default_single_ref_p", 10), ("comp_ref", "default_comp_ref_p", 5),
                ("y_mode", "default_if_y_probs", 36), ("partition", "default_partition_probs", 48), ("nmvc", "default_nmv_context", 69),
                ("uv_mode", "default_if_uv_probs", 90)]:
    put(inter, OFF[k], table(n, c))
dc8, ac8 = table("vp9_quant_dc", 256), table("vp9_quant_ac", 256)
with open(sys.argv[2], "w") as f:
    f.write("//! Gerado por `tools/generators/gen-fermedia-vp9-probs.py` a partir das TABELAS (texto) de `vp9_probs.c` do intel-vaapi-driver\n")
    f.write("//! (licença MIT, © 2016 Intel; dados originais do libvpx, BSD). O layout é o `FRAME_CONTEXT` \"ajustado ao hardware\"\n")
    f.write("//! de `vp9_probs.h`: 2048 bytes que o HCP do Gen9 lê como buffer de probabilidades do VP9.\n#![allow(clippy::all)]\n")
    for k, v in OFF.items(): f.write(f"pub const OFF_{k.upper()}: usize = {v};\n")
    f.write("/// Região que os quadros-chave/intra recebem do contexto de quadro-chave (modo inter em diante).\npub const KEY_INTER_OFF: usize = 1667;\npub const KEY_INTER_SIZE: usize = 343;\n")
    for name, b in [("FC_KEY_DEFAULT", key), ("FC_INTER_DEFAULT", inter)]:
        f.write(f"pub const {name}: [u8; 2048] = [")
        for i, x in enumerate(b): f.write(("\n    " if i % 32 == 0 else " ") + f"{x},")
        f.write("\n];\n")
    for name, t in [("QUANT_DC_8", dc8), ("QUANT_AC_8", ac8)]:
        f.write(f"pub const {name}: [u16; 256] = [")
        for i, x in enumerate(t): f.write(("\n    " if i % 16 == 0 else " ") + f"{x},")
        f.write("\n];\n")
print("ok", len(key), len(inter))
