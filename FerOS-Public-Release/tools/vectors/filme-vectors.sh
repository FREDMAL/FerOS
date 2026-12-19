#!/bin/bash
# C27.6: vetores de HEVC, H.264 de 10 bits / 4:2:2 / entrelaçado, Matroska com H.264/HEVC e os áudios de filme.
# Referência: ffmpeg. Quadros de mais de 8 bits viram 8 cortando os bits de baixo, como o player (`pack`).
set -e
cd "$(dirname "$0")/../../system/runtime/media/mp3core/testdata"
V='-f lavfi -i testsrc2=s=320x180:r=25:d=2'
A='-f lavfi -i sine=f=440:r=48000:d=2'
N='noise=alls=12:allf=t'
X5='log-level=error:keyint=25:min-keyint=10:bframes=3'
ff() { ffmpeg -v error -y "$@"; }
# HEVC Main (B-piramidal, SAO, AMP, TMVP) e Main10 com predição ponderada, WPP, listas de escala e vários slices
ff $V $A -vf "$N,format=yuv420p" -c:v libx265 -preset medium -crf 30 -x265-params "$X5" -tag:v hvc1 -c:a aac -b:a 64k vid_hevc.mp4
ff $V -vf "$N,fade=in:0:20,format=yuv420p10le" -c:v libx265 -preset medium -crf 30 -x265-params "$X5:weightb=1:wpp=1:slices=3:scaling-list=default:tskip=1" -tag:v hvc1 vid_hevc10.mp4
# GOP aberto (CRA + RASL) e tamanho que não é múltiplo do bloco (recorte)
ff -f lavfi -i testsrc2=s=318x178:r=25:d=2 -vf "$N,format=yuv420p" -c:v libx265 -preset fast -crf 32 -x265-params "$X5:open-gop=1" -tag:v hvc1 vid_hevcopen.mp4
# H.264: 10 bits (High 10), 4:2:2 de 10 bits, entrelaçado (PAFF/MBAFF do x264) e 4:4:4
ff $V -vf "$N,format=yuv420p10le" -c:v libx264 -preset medium -crf 28 -g 25 -bf 3 vid_h264_10.mp4
ff $V -vf "$N,format=yuv422p10le" -c:v libx264 -preset medium -crf 28 -g 25 -bf 2 vid_h264_422.mp4
ff $V -vf "$N,format=yuv420p" -c:v libx264 -preset medium -crf 28 -g 25 -bf 2 -flags +ilme+ildct -x264-params tff=1 vid_h264_int.mp4
# VP9 de 10 bits (perfil 2, o dos vídeos HDR da web), com superquadros
ff $V -vf "$N,format=yuv420p10le" -c:v libvpx-vp9 -profile:v 2 -b:v 300k -g 25 -deadline good -cpu-used 5 -auto-alt-ref 1 -lag-in-frames 16 vid_vp9_10.webm
# Matroska de filme: clusters de 1 s, 4 s
ff -f lavfi -i testsrc2=s=320x180:r=24:d=4 -f lavfi -i sine=f=440:r=48000:d=4 -vf "$N,format=yuv420p" -c:v libx264 -preset medium -crf 30 -g 24 -bf 3 -c:a aac -b:a 64k -cluster_time_limit 1000 filme_h264.mkv
ff -f lavfi -i testsrc2=s=320x180:r=24:d=4 -f lavfi -i sine=f=440:r=48000:d=4 -vf "$N,format=yuv420p10le" -c:v libx265 -preset medium -crf 30 -x265-params "$X5" -c:a ac3 -b:a 128k -cluster_time_limit 1000 filme_hevc.mkv
crc() { # arquivo, nome
  local pf=$(ffprobe -v error -select_streams v -show_entries stream=pix_fmt -of csv=p=0 "$1" | tr -d ',\n')
  local wh=$(ffprobe -v error -select_streams v -show_entries stream=width,height -of csv=p=0:s=x "$1" | tr -d '\n')
  ffmpeg -v error -i "$1" -an -f rawvideo -pix_fmt "$pf" - | python3 -c '
import sys, zlib
pf, (w, h) = sys.argv[1], map(int, sys.argv[2].rstrip("x").split("x"))
d = sys.stdin.buffer.read()
hi = "10le" in pf; b = 2 if hi else 1
cw, ch = (w + 1) // 2, (h + 1) // 2
c422 = "422" in pf
hs = h if c422 else ch
n = (w * h + 2 * cw * hs) * b
def corta(p):
    if not hi: return p
    return bytes(min((p[i] | p[i + 1] << 8) >> 2, 255) for i in range(0, len(p), 2))
for k in range(len(d) // n):
    q = d[k * n:(k + 1) * n]
    y, u, v = q[:w * h * b], q[w * h * b:(w * h + cw * hs) * b], q[(w * h + cw * hs) * b:]
    if c422:  # 4:2:2 vira 4:2:0 pegando uma linha de cor a cada duas
        u, v = (b"".join(p[2 * r * cw * b:(2 * r + 1) * cw * b] for r in range(ch)) for p in (u, v))
    print(w, h, "%08x" % zlib.crc32(corta(y) + corta(u) + corta(v)))
' "$pf" "$wh" > "$2.crc"
}
for n in vid_hevc vid_hevc10 vid_hevcopen vid_h264_10 vid_h264_422 vid_h264_int; do crc $n.mp4 $n; done
for n in filme_h264 filme_hevc; do crc $n.mkv $n; done
crc vid_vp9_10.webm vid_vp9_10
# áudio dos MKV, como o ffmpeg decodifica (estéreo, 48 kHz)
# (mono copiado nos 2 canais: o "-ac 2" do ffmpeg baixaria 3 dB)
P='pan=stereo|c0=c0|c1=c0'
M='-f lavfi -i sine=f=440:r=48000:d=2'
ff $M -c:a eac3 -b:a 96k som_eac3.mkv
ff $M -c:a libmp3lame -b:a 96k som_mp3.mkv
ff $M -c:a ac3 -b:a 96k som_ac3.mp4
ff $M -c:a eac3 -b:a 96k som_eac3.mp4
for n in filme_h264.mkv filme_hevc.mkv som_eac3.mkv som_mp3.mkv som_ac3.mp4 som_eac3.mp4; do ff -i $n -vn -af "$P" -f s16le -ar 48000 ${n%.*}.tmp; mv ${n%.*}.tmp ${n%.*}.s16; done
# 5.1 de verdade: cada canal com o seu tom (L 300, R 500, C 1000, LFE 60, Ls 1500, Rs 2000 Hz)
T="aevalsrc='0.2*sin(2*PI*300*t)|0.2*sin(2*PI*500*t)|0.2*sin(2*PI*1000*t)|0.2*sin(2*PI*60*t)|0.1*sin(2*PI*1500*t)|0.1*sin(2*PI*2000*t)':c=5.1:s=48000:d=1.5"
ff -f lavfi -i "$T" -c:a ac3 -b:a 384k som_51.mkv
ff -f lavfi -i "$T" -c:a eac3 -b:a 256k som_51e.mkv
ls -la vid_hevc* vid_h264* filme_* som_*
