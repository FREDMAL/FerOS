#!/usr/bin/env bash
# Gera os arquivos de teste de audio (system/runtime/media/mp3core/testdata) com o ffmpeg: um sinal sintetico (tons + ruido leve),
# codificado em FLAC com varios niveis, e o PCM de referencia decodificado pelo PROPRIO ffmpeg (s16le).
set -euo pipefail
cd "$(dirname "$0")/../../system/runtime/media/mp3core/testdata"
SRC="aevalsrc=0.4*sin(2*PI*440*t)+0.2*sin(2*PI*1203*t)*sin(2*PI*0.7*t)+0.004*(random(0)-0.5)|0.35*sin(2*PI*330*t)+0.25*sin(2*PI*2500*t+t*t)+0.004*(random(1)-0.5):s=44100:d=3"
F="ffmpeg -hide_banner -loglevel error -y"
$F -f lavfi -i "$SRC" -sample_fmt s16 -c:a flac -compression_level 5 -metadata title="Faixa de teste" -metadata artist="Fer" stereo16.flac
$F -f lavfi -i "$SRC" -sample_fmt s16 -c:a flac -compression_level 0 stereo16_fast.flac
$F -f lavfi -i "$SRC" -sample_fmt s16 -c:a flac -compression_level 12 -lpc_type cholesky stereo16_best.flac
$F -f lavfi -i "$SRC" -ac 1 -sample_fmt s16 -c:a flac mono16.flac
$F -f lavfi -i "$SRC" -c:a flac -sample_fmt s32 -bits_per_raw_sample 24 stereo24.flac
$F -f lavfi -i "$SRC" -c:a libvorbis -q:a 0 tone.ogg
$F -f lavfi -i "$SRC" -c:a libopus -b:a 48k tone.opus
# alta resolucao (96 kHz / 24 bits) e 5.1 (6 canais; a referencia e o downmix estereo do proprio ffmpeg)
$F -f lavfi -i "aevalsrc=0.5*sin(2*PI*1000*t)|0.5*sin(2*PI*1500*t):s=96000:d=0.5" -c:a flac -sample_fmt s32 -bits_per_raw_sample 24 hires96.flac
$F -i hires96.flac -f s16le -acodec pcm_s16le hires96.s16
$F -f lavfi -i "aevalsrc=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*500*t)|0.3*sin(2*PI*700*t)|0.3*sin(2*PI*50*t)|0.3*sin(2*PI*900*t)|0.3*sin(2*PI*1100*t):s=48000:d=0.5:c=5.1" -sample_fmt s16 -c:a flac surround51.flac
$F -i surround51.flac -ac 2 -f s16le -acodec pcm_s16le surround51_stereo.s16
# Vorbis: varias qualidades/taxas/canais; a referencia e o decodificador Vorbis nativo do ffmpeg (float -> s16)
$F -f lavfi -i "$SRC" -c:a libvorbis -q:a 6 -metadata title="Faixa Vorbis" -metadata artist="Fer" vorbis_q6.ogg
$F -f lavfi -i "$SRC" -ac 1 -c:a libvorbis -q:a 3 vorbis_mono.ogg
$F -f lavfi -i "aevalsrc=0.5*sin(2*PI*660*t)*sin(2*PI*0.5*t)|0.3*sin(2*PI*880*t)+0.01*(random(2)-0.5):s=48000:d=2" -c:a libvorbis -q:a 0 vorbis_48k_q0.ogg
$F -f lavfi -i "aevalsrc=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*500*t)|0.3*sin(2*PI*700*t)|0.3*sin(2*PI*50*t)|0.3*sin(2*PI*900*t)|0.3*sin(2*PI*1100*t):s=48000:d=1:c=5.1" -c:a libvorbis -q:a 4 vorbis51.ogg
for n in tone vorbis_q6 vorbis_mono vorbis_48k_q0; do $F -i $n.ogg -f s16le -acodec pcm_s16le ${n}_ogg.s16; done
$F -i vorbis51.ogg -ac 2 -f s16le -acodec pcm_s16le vorbis51_stereo.s16
PAN='pan=stereo|c0=0.5*FL+0.5*FC+0.353553*BL|c1=0.5*FR+0.5*FC+0.353553*BR'  # C27.7: mistura de cinema (fala inteira), a meia escala
$F -i vorbis51.ogg -af "$PAN" -f s16le -acodec pcm_s16le vorbis51_cinema.s16
# Opus (libopus): CELT, SILK banda estreita/larga, hibrido, baixa latencia e 5.1 (familia 1); referencia = libopus via ffmpeg
SPEECH="aevalsrc=0.35*sin(2*PI*(180+40*sin(2*PI*3*t))*t)*(0.6+0.4*sin(2*PI*2*t))+0.15*sin(2*PI*900*t)*sin(2*PI*1.3*t)+0.01*(random(3)-0.5):s=48000:d=3"
$F -f lavfi -i "$SPEECH" -ar 8000 -c:a libopus -b:a 10k -application voip opus_silk_nb.opus
$F -f lavfi -i "$SPEECH" -ar 16000 -c:a libopus -b:a 16k -application voip opus_silk_wb.opus
$F -f lavfi -i "$SPEECH" -ac 2 -ar 48000 -c:a libopus -b:a 24k -application voip -metadata title="Faixa Opus" -metadata artist="Fer" opus_hybrid.opus
$F -f lavfi -i "$SRC" -ar 48000 -c:a libopus -b:a 96k -application lowdelay -frame_duration 10 opus_celt_lowdelay.opus
$F -f lavfi -i "aevalsrc=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*500*t)|0.3*sin(2*PI*700*t)|0.3*sin(2*PI*50*t)|0.3*sin(2*PI*900*t)|0.3*sin(2*PI*1100*t):s=48000:d=1:c=5.1" -c:a libopus -b:a 192k -mapping_family 1 opus51.opus
for n in tone opus_silk_nb opus_silk_wb opus_hybrid opus_celt_lowdelay; do $F -c:a libopus -i $n.opus -ar 48000 -f s16le -acodec pcm_s16le ${n}_opus.s16; done
$F -c:a libopus -i opus51.opus -ac 2 -f s16le -acodec pcm_s16le opus51_stereo.s16
$F -c:a libopus -i opus51.opus -af "$PAN" -f s16le -acodec pcm_s16le opus51_cinema.s16
# AAC-LC (codificador nativo do ffmpeg); referencia = decodificador AAC do ffmpeg. Cliques forcam janelas curtas.
CLK="aevalsrc='0.35*sin(2*PI*440*t)+0.15*sin(2*PI*3100*t)*sin(2*PI*0.7*t)+0.5*lt(mod(t,0.37),0.0015)+0.003*(random(4)-0.5)|0.3*sin(2*PI*330*t)+0.2*sin(2*PI*5200*t+t*t)+0.5*lt(mod(t+0.1,0.53),0.0015)+0.003*(random(5)-0.5)':s=44100:d=3"
$F -f lavfi -i "$CLK" -c:a aac -b:a 128k -aac_pns 0 -metadata title="Faixa AAC" -metadata artist="Fer" -metadata album="Testes" aac_stereo.m4a
$F -f lavfi -i "$CLK" -ac 1 -ar 22050 -c:a aac -b:a 48k -aac_pns 0 aac_mono22.m4a
$F -f lavfi -i "$CLK" -c:a aac -b:a 128k -aac_pns 0 -f adts aac_adts.aac
$F -f lavfi -i "$CLK" -c:a aac -b:a 128k -aac_pns 0 -movflags frag_keyframe+empty_moov+default_base_moof -frag_duration 500000 aac_frag.m4a
$F -f lavfi -i "$CLK" -ar 48000 -c:a aac -b:a 96k -aac_pns 0 aac_48k_96.m4a
$F -f lavfi -i "anoisesrc=color=pink:amplitude=0.3:d=3:r=44100" -ac 2 -c:a aac -b:a 64k -aac_coder fast aac_pns.m4a
$F -f lavfi -i "aevalsrc=0.3*sin(2*PI*300*t)|0.3*sin(2*PI*500*t)|0.3*sin(2*PI*700*t)|0.3*sin(2*PI*50*t)|0.3*sin(2*PI*900*t)|0.3*sin(2*PI*1100*t):s=48000:d=1:c=5.1" -c:a aac -b:a 256k -aac_pns 0 aac51.m4a
for n in aac_stereo.m4a aac_mono22.m4a aac_adts.aac aac_frag.m4a aac_48k_96.m4a aac_pns.m4a; do $F -i $n -f s16le -acodec pcm_s16le $n.s16; done
$F -i aac51.m4a -ac 2 -f s16le -acodec pcm_s16le aac51.m4a.s16
$F -i aac51.m4a -af "$PAN" -f s16le -acodec pcm_s16le aac51_cinema.s16
# C27.7: filme 5.1 com a fala só no central a -31 dBFS
$F -f lavfi -i "aevalsrc=0.01*sin(2*PI*220*t)|0.01*sin(2*PI*330*t)|0.0632*(0.6+0.4*sin(2*PI*4*t))*(sin(2*PI*180*t)+0.6*sin(2*PI*360*t)+0.4*sin(2*PI*900*t)+0.2*sin(2*PI*2400*t))/1.33|0.02*sin(2*PI*40*t)|0.006*sin(2*PI*500*t)|0.006*sin(2*PI*700*t):s=48000:d=6:c=5.1" -c:a aac -b:a 128k filme51_fala.m4a
for n in stereo16 mono16 stereo24; do $F -i $n.flac -f s16le -acodec pcm_s16le $n.s16; done
ls -l
