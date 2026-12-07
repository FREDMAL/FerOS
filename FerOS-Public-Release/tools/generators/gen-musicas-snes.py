#!/usr/bin/env python3
"""Gera as músicas em estilo SNES do app Música do Fer (5 faixas, ~35 s cada, 16 kHz mono 16 bits).

  tools/generators/gen-musicas-snes.py PASTA_DESTINO     # grava snes-01.wav ... snes-05.wav

Usa os mesmos instrumentos e o mesmo "DSP" (eco com realimentação, BRR, gaussiana) de gen-sons-snes.py, mas com arranjo completo:
melodia (flauta/sino), arpejo de harpa, baixo triangular, colchão de cordas e percussão leve. Determinístico (semente fixa); sem áudio de terceiros.
"""
import importlib.util
import os
import sys
import wave

import numpy as np
from scipy.signal import resample_poly

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("sons", os.path.join(HERE, "gen-sons-snes.py"))
S = importlib.util.module_from_spec(spec)
spec.loader.exec_module(S)
SR = S.SR


def kick(t, start):
    n_ = int(0.18 * SR)
    tt = np.arange(n_) / SR
    f = 110 * np.exp(-tt * 22) + 42
    ph = 2 * np.pi * np.cumsum(f) / SR
    t.add(start, np.sin(ph) * np.exp(-tt / 0.07) * 0.9)


def snare(t, start, vel=0.5):
    t.add(start, S.noise_burst(0.12, 1400, 6500, vel, 0.35) * np.exp(-np.arange(int(0.12 * SR)) / SR / 0.05))


def hat(t, start, vel=0.18):
    t.add(start, S.noise_burst(0.035, 5500, 12000, vel, 0.6))


def parse(bars):
    """'E5:1.5 G5:.5 C6:2' -> [(nota ou None, batidas)]"""
    out = []
    for tok in bars.split():
        nm, b = tok.split(":")
        out.append((None if nm == "-" else nm, float(b)))
    return out


def render(spec_):
    bpm, bpb = spec_["bpm"], spec_["bpb"]
    beat = 60.0 / bpm
    chords = spec_["chords"]
    bars = len(chords)
    total = bars * bpb * beat
    t = S.Track(total + 2.5)
    # melodia: lista de compassos (cada um uma string), na mesma ordem dos acordes
    pos = 0.0
    for bar in spec_["melody"]:
        for nm, b in parse(bar):
            if nm:
                inst = spec_["lead"]
                t.note(pos, nm, b * beat * 1.05, inst, spec_.get("lead_vel", 0.85))
            pos += b * beat
    for i, ch in enumerate(chords):
        start = i * bpb * beat
        bass, tones = spec_["voicing"][ch]
        # baixo: raiz na 1ª batida, quinta no meio do compasso
        t.note(start, bass, beat * 1.9, S.inst_tri, 0.55)
        if bpb >= 4:
            t.note(start + 2 * beat, bass, beat * 1.9, S.inst_tri, 0.42)
        else:
            t.note(start + beat * 1.5, bass, beat * 1.4, S.inst_tri, 0.4)
        # colchão de cordas a cada 2 compassos (só quando o acorde muda de tom do compasso anterior ou início)
        if spec_.get("pad", True):
            t.note(start, tones[0], bpb * beat * 1.0, S.inst_strings, 0.22)
            t.note(start, tones[1], bpb * beat * 1.0, S.inst_strings, 0.18)
        # arpejo de harpa em colcheias
        step = beat / 2
        pat = spec_["arp"]
        for k in range(int(bpb * 2)):
            idx = pat[k % len(pat)]
            t.note(start + k * step, tones[idx % len(tones)] if idx < 3 else tones[idx - 3][:-1] + str(int(tones[idx - 3][-1]) + 1), step * 1.6, S.inst_harp, spec_.get("arp_vel", 0.34))
        if spec_.get("drums"):
            for b in range(bpb):
                if b % 2 == 0 and bpb == 4:
                    kick(t, start + b * beat)
                if b % 2 == 1 and bpb == 4:
                    snare(t, start + b * beat, 0.42)
                hat(t, start + (b + 0.5) * beat)
    x = S.spc(t.buf, spec_.get("echo", 150), 0.34, 0.30)
    pcm = S.master(x, -20, -1.5, fade_ms=8.0)
    # 48 kHz -> 16 kHz (o formato das músicas do app)
    y = resample_poly(pcm.astype(np.float64), 1, 3)
    # fade out final suave
    k = int(1.2 * 16000)
    y[-k:] *= np.linspace(1, 0, k) ** 1.5
    return np.clip(np.round(y), -32768, 32767).astype("<i2")


def V(**kw):
    return kw


# acordes: nome -> (baixo, [3 notas da tríade na região 4])
C = {"C": ("C3", ["C4", "E4", "G4"]), "G": ("G2", ["G3", "B3", "D4"]), "Am": ("A2", ["A3", "C4", "E4"]), "F": ("F2", ["F3", "A3", "C4"]),
     "Em": ("E2", ["E3", "G3", "B3"]), "Dm": ("D3", ["D4", "F4", "A4"])}

T1 = V(bpm=112, bpb=4, lead=S.inst_flute, drums=True, arp=[0, 1, 2, 1, 0, 1, 2, 1], voicing=C,
       chords=["C", "G", "Am", "F", "C", "G", "F", "G", "F", "G", "Em", "Am", "F", "G", "C", "C"],
       melody=["E5:1.5 G5:.5 C6:2", "B5:1.5 A5:.5 G5:2", "A5:1 C6:1 E6:1 C6:1", "A5:2 G5:1 F5:1",
               "E5:1.5 G5:.5 C6:2", "D6:1.5 B5:.5 G5:2", "A5:1 G5:1 F5:1 A5:1", "G5:3 -:1",
               "C6:1 A5:1 F5:1 A5:1", "B5:1 D6:1 G6:2", "E6:1.5 D6:.5 B5:2", "C6:1 E6:1 A5:2",
               "A5:1 C6:1 F6:2", "E6:1 D6:1 B5:1 G5:1", "E6:1 C6:1 G5:1 E5:1", "C6:4"])

D = {"D": ("D3", ["D4", "F#4", "A4"]), "A": ("A2", ["A3", "C#4", "E4"]), "Bm": ("B2", ["B3", "D4", "F#4"]), "G": ("G2", ["G3", "B3", "D4"]),
     "Em": ("E3", ["E4", "G4", "B4"]), "F#m": ("F#2", ["F#3", "A3", "C#4"])}
T4 = V(bpm=132, bpb=4, lead=S.inst_pulse, lead_vel=0.62, drums=True, arp=[0, 2, 1, 2, 0, 2, 1, 2], voicing=D, echo=120,
       chords=["D", "A", "Bm", "G", "D", "A", "G", "A", "G", "D", "Em", "A", "Bm", "G", "A", "D"],
       melody=["D6:1 A5:.5 D6:.5 F#6:2", "E6:1 C#6:1 A5:2", "D6:1 F#6:1 B5:1 D6:1", "B5:1.5 D6:.5 G5:2",
               "A5:.5 D6:.5 F#6:1 A6:2", "G6:1 E6:1 C#6:1 E6:1", "D6:1 B5:1 G5:1 B5:1", "C#6:1 E6:1 A5:2",
               "B5:1 D6:1 G6:2", "F#6:1 A6:1 D6:2", "G6:1.5 F#6:.5 E6:2", "E6:1 C#6:1 A5:1 C#6:1",
               "D6:1 F#6:1 B6:2", "A6:1 G6:1 D6:1 B5:1", "C#6:1 E6:1 A6:1 G6:1", "F#6:1 D6:1 D6:2"])

F_ = {"F": ("F2", ["F3", "A3", "C4"]), "C": ("C3", ["C4", "E4", "G4"]), "Gm": ("G2", ["G3", "Bb3", "D4"]), "Bb": ("Bb2", ["Bb3", "D4", "F4"]),
      "Dm": ("D3", ["D4", "F4", "A4"]), "Am": ("A2", ["A3", "C4", "E4"])}
T2 = V(bpm=100, bpb=3, lead=S.inst_bell, lead_vel=0.8, drums=False, arp=[0, 1, 2, 1, 2, 1], voicing=F_, echo=170,
       chords=["F", "C", "Dm", "Bb", "F", "C", "Bb", "C", "F", "Gm", "C", "F", "Dm", "Bb", "C", "F"],
       melody=["A5:1 C6:1 F6:1", "E6:2 C6:1", "D6:1 F6:1 A5:1", "D6:2 Bb5:1", "A5:1 C6:1 F6:1", "G6:2 E6:1", "F6:1 D6:1 Bb5:1", "C6:3",
               "C6:1 A5:1 F5:1", "D6:1.5 C6:.5 Bb5:1", "C6:1 E6:1 G6:1", "A6:2 F6:1", "F6:1 D6:1 A5:1", "Bb5:1 D6:1 F6:1", "E6:1 D6:1 C6:1", "F6:3"])

A_ = {"Am": ("A2", ["A3", "C4", "E4"]), "F": ("F2", ["F3", "A3", "C4"]), "C": ("C3", ["C4", "E4", "G4"]), "G": ("G2", ["G3", "B3", "D4"]),
      "Dm": ("D3", ["D4", "F4", "A4"]), "E": ("E2", ["E3", "G#3", "B3"])}
T3 = V(bpm=84, bpb=4, lead=S.inst_bell, lead_vel=0.8, drums=False, arp=[0, 2, 1, 2, 0, 1, 2, 1], voicing=A_, echo=210, arp_vel=0.3,
       chords=["Am", "F", "C", "G", "Am", "F", "Dm", "E", "Am", "F", "C", "G", "Dm", "Am", "E", "Am"],
       melody=["E6:1 -:.5 C6:.5 A5:2", "C6:1.5 A5:.5 F5:2", "E5:1 G5:1 C6:2", "D6:2 B5:1 G5:1",
               "A5:1 C6:1 E6:2", "F6:1.5 E6:.5 C6:2", "D6:1 F6:1 A6:2", "G#5:1 B5:1 E6:2",
               "E6:1 C6:1 A5:1 C6:1", "A5:1 C6:1 F6:2", "G6:1 E6:1 C6:2", "B5:1 D6:1 G6:2",
               "F6:1 A6:1 D6:2", "E6:1 C6:1 A5:2", "G#5:1 B5:1 E6:1 G#6:1", "A6:4"])

E_ = {"Em": ("E2", ["E3", "G3", "B3"]), "C": ("C3", ["C4", "E4", "G4"]), "G": ("G2", ["G3", "B3", "D4"]), "D": ("D3", ["D4", "F#4", "A4"]),
      "Am": ("A2", ["A3", "C4", "E4"]), "B": ("B2", ["B3", "D#4", "F#4"])}
T5 = V(bpm=72, bpb=4, lead=S.inst_flute, lead_vel=0.9, drums=False, arp=[0, 1, 2, 1, 2, 1, 0, 1], voicing=E_, echo=230, arp_vel=0.28,
       chords=["Em", "C", "G", "D", "Em", "C", "Am", "B", "Em", "C", "G", "D", "Am", "Em", "B", "Em"],
       melody=["B5:2 G5:1 E5:1", "G5:1.5 E5:.5 C5:2", "D5:1 G5:1 B5:2", "A5:2 F#5:2",
               "B5:1 E6:1 G6:2", "E6:1.5 C6:.5 G5:2", "C6:1 E6:1 A5:2", "D#6:2 B5:2",
               "G6:2 E6:1 B5:1", "E6:1.5 C6:.5 G5:2", "B5:1 D6:1 G6:2", "F#6:2 D6:2",
               "C6:1 E6:1 A6:2", "G6:1 E6:1 B5:2", "D#6:1 F#6:1 B6:2", "E6:4"])

TRACKS = [("snes-01", T1), ("snes-02", T2), ("snes-03", T3), ("snes-04", T4), ("snes-05", T5)]


def main():
    dest = sys.argv[1] if len(sys.argv) > 1 else "musicas-snes"
    os.makedirs(dest, exist_ok=True)
    for name, spec_ in TRACKS:
        S.rng.bit_generator.state = np.random.default_rng(sum(map(ord, name))).bit_generator.state
        pcm = render(spec_)
        with wave.open(os.path.join(dest, name + ".wav"), "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(16000)
            w.writeframes(pcm.tobytes())
        print(f"{name} {len(pcm) / 16000:5.1f} s  pico {np.max(np.abs(pcm)) / 32768:.2f}  rms {np.sqrt(np.mean(pcm.astype(float) ** 2)) / 32768:.3f}")


if __name__ == "__main__":
    main()
