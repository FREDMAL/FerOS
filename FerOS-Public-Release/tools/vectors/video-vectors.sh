#!/usr/bin/env bash
# Gera os videos de teste (system/runtime/media/mp3core/testdata/vid_*) com o ffmpeg/libx264 e o YUV 4:2:0 de referencia que o
# PROPRIO ffmpeg decodifica (ordem de exibicao). Pequenos de proposito (poucos KB cada).
set -euo pipefail
cd "$(dirname "$0")/../../system/runtime/media/mp3core/testdata"
F="ffmpeg -hide_banner -loglevel error -y"
A="sine=frequency=440:sample_rate=44100:duration=2"
$F -f lavfi -i "testsrc2=size=320x240:rate=25:duration=2" -f lavfi -i "$A" -c:v libx264 -profile:v main -bf 2 -g 25 -pix_fmt yuv420p -c:a aac -b:a 64k -shortest vid_main.mp4
$F -f lavfi -i "testsrc2=size=352x200:rate=30:duration=1.5" -c:v libx264 -profile:v high -bf 3 -g 15 -pix_fmt yuv420p vid_high.mp4
$F -f lavfi -i "testsrc=size=160x120:rate=15:duration=2" -c:v libx264 -profile:v baseline -g 10 -pix_fmt yuv420p vid_base.mp4
$F -f lavfi -i "testsrc2=size=320x240:rate=25:duration=2" -c:v libx264 -profile:v main -bf 2 -g 25 -pix_fmt yuv420p -movflags frag_keyframe+empty_moov+default_base_moof vid_frag.mp4
# WebM (C3.104): VP8 + Vorbis; VP9 em tempo real (tem superquadros: quadro escondido + mostrado) + Opus; VP9 em tamanho ímpar;
# AV1 da libaom em WebM + Opus; AV1 do SVT-AV1 em MP4.
M="sine=frequency=330:sample_rate=48000:duration=2"
$F -f lavfi -i "testsrc2=size=320x240:rate=25:duration=2" -f lavfi -i "$M" -c:v libvpx -pix_fmt yuv420p -b:v 400k -auto-alt-ref 1 -lag-in-frames 16 -g 25 -ac 1 -c:a libvorbis -q:a 3 -shortest vid_vp8.webm
$F -f lavfi -i "testsrc2=size=320x240:rate=25:duration=2" -f lavfi -i "$M" -c:v libvpx-vp9 -pix_fmt yuv420p -b:v 300k -g 25 -deadline realtime -cpu-used 8 -ac 1 -c:a libopus -b:a 48k -shortest vid_vp9.webm
$F -f lavfi -i "testsrc=size=350x198:rate=30:duration=1.5" -c:v libvpx-vp9 -pix_fmt yuv420p -crf 30 -b:v 0 -g 15 vid_vp9odd.webm
$F -f lavfi -i "testsrc2=size=320x240:rate=25:duration=2" -f lavfi -i "$M" -c:v libaom-av1 -pix_fmt yuv420p -cpu-used 8 -crf 40 -g 25 -ac 1 -c:a libopus -b:a 48k -shortest vid_av1.webm
$F -f lavfi -i "testsrc2=size=320x240:rate=25:duration=2" -c:v libsvtav1 -pix_fmt yuv420p -preset 10 -crf 40 -g 25 vid_av1svt.mp4
# áudio de referência dos WebM: o PCM s16 que o ffmpeg decodifica (libopus / vorbis), mono copiado nos 2 canais
# (o "-ac 2" do ffmpeg baixaria 3 dB)
$F -c:a libopus -i vid_vp9.webm -map 0:a -af "pan=stereo|c0=c0|c1=c0" -f s16le -acodec pcm_s16le vid_vp9.webm.s16
$F -c:a libopus -i vid_av1.webm -map 0:a -af "pan=stereo|c0=c0|c1=c0" -f s16le -acodec pcm_s16le vid_av1.webm.s16
$F -i vid_vp8.webm -map 0:a -af "pan=stereo|c0=c0|c1=c0" -f s16le -acodec pcm_s16le vid_vp8.webm.s16
# referencia: CRC-32 (zlib) de cada quadro YUV 4:2:0 decodificado pelo ffmpeg, um por linha: "largura altura crc"
# (AV1 decodificado pela libdav1d)
for n in vid_main.mp4 vid_high.mp4 vid_base.mp4 vid_frag.mp4 vid_vp8.webm vid_vp9.webm vid_vp9odd.webm vid_av1.webm vid_av1svt.mp4; do
  b=${n%.*}
  D=""; case $n in *av1*) D="-c:v libdav1d";; esac
  $F $D -i $n -map 0:v -f rawvideo -pix_fmt yuv420p /tmp/$b.yuv
  W=$(ffprobe -v error -select_streams v:0 -show_entries stream=width -of csv=p=0 $n)
  H=$(ffprobe -v error -select_streams v:0 -show_entries stream=height -of csv=p=0 $n)
  python3 -c "import sys,zlib; w,h=int(sys.argv[2]),int(sys.argv[3]); cw,ch=(w+1)//2,(h+1)//2; n=w*h+2*cw*ch; d=open(sys.argv[1],'rb').read(); print('\\n'.join(f'{w} {h} {zlib.crc32(d[i:i+n]):08x}' for i in range(0,len(d),n)))" /tmp/$b.yuv $W $H > $b.crc
done
ls -l vid_*
