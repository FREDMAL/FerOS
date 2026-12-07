#!/usr/bin/env python3
"""Instrumentos e "DSP" estilo SPC700 (Super Nintendo) do Fer. As MÚSICAS do app Música usam isto via gen-musicas-snes.py;
os sons do SISTEMA não usam mais (são os do Fer original). Rodando direto, gera sons curtos de demonstração:

  tools/generators/gen-sons-snes.py PASTA_DESTINO

Como o chip original: instrumentos de amostra curta tocados a 32 kHz, interpolação suave (gaussiana), envelope ADSR,
um pouco de ruído de quantização (BRR de 4 bits) e eco com realimentação filtrada. Tudo é sintetizado aqui (numpy/scipy);
nenhum arquivo de áudio de terceiros. Saída: WAV 48 kHz mono 16 bits, o mesmo formato dos sons do shell original.
O resultado é determinístico (semente fixa): rodar de novo gera os mesmos bytes.
"""
import os
import sys
import wave

import numpy as np
from scipy.signal import butter, lfilter, resample_poly

SR = 32000          # taxa nativa do "chip"
OUT = 48000
rng = np.random.default_rng(1994)


def hz(m):
    return 440.0 * 2 ** ((m - 69) / 12.0)


NOTE = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}


def n(name):
    """'C5' / 'F#4' / 'Bb3' -> número MIDI."""
    base = NOTE[name[0]]
    i = 1
    if name[1] in "#b":
        base += 1 if name[1] == "#" else -1
        i = 2
    return base + 12 * (int(name[i:]) + 1)


def adsr(length, a, d, s, r, total=None):
    """Envelope linear no ataque e exponencial no resto, como o ADSR do DSP."""
    total = total or length
    t = np.arange(length) / SR
    env = np.ones(length)
    att = np.clip(t / max(a, 1e-4), 0, 1)
    dec = s + (1 - s) * np.exp(-np.clip(t - a, 0, None) / max(d, 1e-4))
    env = att * dec
    rel_n = int(r * SR)
    if rel_n > 0 and total < length:
        pass
    # liberação nos últimos `r` segundos
    if rel_n > 0 and length > rel_n:
        env[-rel_n:] *= np.linspace(1, 0, rel_n) ** 2
    return env


def sine(f, t):
    return np.sin(2 * np.pi * f * t)


def inst_bell(f, dur, vel=1.0):
    """Sino de FM: portadora + modulador 3,5x com índice decaindo + parcial inarmônico (o 'brilho' de Secret of Mana)."""
    n_ = int(dur * SR)
    t = np.arange(n_) / SR
    idx = 2.2 * np.exp(-t / 0.18)
    sig = sine(f, t) * np.exp(-t / 0.55) + 0.55 * np.sin(2 * np.pi * f * t + idx * np.sin(2 * np.pi * f * 3.5 * t)) * np.exp(-t / 0.35)
    sig += 0.18 * sine(f * 2.76, t) * np.exp(-t / 0.12)
    return sig * adsr(n_, 0.002, 1.0, 1.0, 0.03) * vel


def inst_harp(f, dur, vel=1.0):
    """Harpa/pizzicato: parciais harmônicos que somem mais rápido quanto mais agudos."""
    n_ = int(dur * SR)
    t = np.arange(n_) / SR
    sig = np.zeros(n_)
    for k in range(1, 9):
        if f * k > SR * 0.42:
            break
        sig += (1.0 / k ** 1.15) * sine(f * k, t) * np.exp(-t / (0.9 / (1 + 0.55 * (k - 1))))
    return sig * adsr(n_, 0.0015, 2.0, 1.0, 0.04) * vel


def inst_flute(f, dur, vel=1.0):
    """Flauta suave: seno + 2º/3º harmônicos, vibrato que entra depois do ataque, sopro leve."""
    n_ = int(dur * SR)
    t = np.arange(n_) / SR
    vib = 1 + 0.006 * np.sin(2 * np.pi * 5.3 * t) * np.clip((t - 0.12) / 0.2, 0, 1)
    ph = 2 * np.pi * np.cumsum(f * vib) / SR
    sig = np.sin(ph) + 0.22 * np.sin(2 * ph) + 0.08 * np.sin(3 * ph)
    breath = lfilter(*butter(2, [2500 / (SR / 2), 6000 / (SR / 2)], "band"), rng.standard_normal(n_)) * 0.02
    return (sig + breath) * adsr(n_, 0.03, 0.4, 0.8, 0.08) * vel


def inst_strings(f, dur, vel=1.0):
    """Cordas: três serras levemente desafinadas, passa-baixas, ataque lento (o 'colchão' do acorde final)."""
    n_ = int(dur * SR)
    t = np.arange(n_) / SR
    sig = np.zeros(n_)
    for d in (-0.07, 0.0, 0.09):
        ph = (f * (2 ** (d / 12.0)) * t) % 1.0
        sig += 2 * ph - 1
    sig = lfilter(*butter(2, min(3200, f * 6) / (SR / 2)), sig) / 3
    return sig * adsr(n_, 0.18, 0.5, 0.85, 0.35) * vel


def inst_pulse(f, dur, vel=1.0, duty=0.25):
    """Pulso estreito (25 %): o timbre 'de videogame' dos blips e do alerta."""
    n_ = int(dur * SR)
    t = np.arange(n_) / SR
    ph = (f * t) % 1.0
    sig = np.where(ph < duty, 1.0, -1.0)
    sig = lfilter(*butter(2, min(5200, f * 8) / (SR / 2)), sig)
    return sig * adsr(n_, 0.002, 0.25, 0.55, 0.02) * vel * 0.8


def inst_tri(f, dur, vel=1.0):
    n_ = int(dur * SR)
    t = np.arange(n_) / SR
    ph = (f * t) % 1.0
    return (4 * np.abs(ph - 0.5) - 1) * adsr(n_, 0.004, 0.5, 0.7, 0.05) * vel


def noise_burst(dur, lo, hi, vel=1.0, shape=1.0):
    n_ = int(dur * SR)
    x = rng.standard_normal(n_)
    b, a = butter(2, [lo / (SR / 2), min(hi, SR * 0.45) / (SR / 2)], "band")
    x = lfilter(b, a, x)
    t = np.linspace(0, 1, n_)
    return x * (np.sin(np.pi * t) ** shape) * vel


class Track:
    def __init__(self, seconds):
        self.buf = np.zeros(int((seconds + 0.2) * SR))

    def add(self, start, sig):
        i = int(start * SR)
        end = min(len(self.buf), i + len(sig))
        if end > i:
            self.buf[i:end] += sig[: end - i]

    def note(self, start, name, dur, inst, vel=1.0, **kw):
        self.add(start, inst(hz(n(name)) if isinstance(name, str) else hz(name), dur, vel, **kw))

    def seq(self, start, names, step, dur, inst, vel=1.0, **kw):
        for k, nm in enumerate(names):
            self.note(start + k * step, nm, dur, inst, vel, **kw)


def spc(x, echo_ms=110, fb=0.38, wet=0.34, dull=7200):
    """Passa pelo 'DSP': leve queda de agudos (interpolação gaussiana), quantização tipo BRR e eco com realimentação filtrada
    (cada repetição passa por um FIR de 8 pontos, como o eco do SPC700, então fica mais escura a cada volta)."""
    x = lfilter(*butter(1, dull / (SR / 2)), x)
    x = np.round(x * 700.0) / 700.0
    d = max(1, int(echo_ms / 1000 * SR))
    fir = np.array([0.34, 0.24, 0.17, 0.11, 0.07, 0.04, 0.02, 0.01])
    fir = fir / fir.sum()
    taps = 7
    y = np.zeros(len(x) + d * taps)
    y[: len(x)] = x
    wetbus = np.zeros_like(y)
    for b in range(0, len(y), d):
        prev = y[max(0, b - d): b]
        if len(prev) < d:
            prev = np.pad(prev, (d - len(prev), 0))
        fed = lfilter(fir, [1.0], prev)[: len(y) - b] * fb
        y[b: b + len(fed)] += fed
        wetbus[b: b + len(fed)] += fed
    dry = np.zeros_like(y)
    dry[: len(x)] = x
    return dry + wetbus * (wet / max(fb, 1e-3)) * fb * 2.0


def master(x, rms_db, peak_db, fade_ms=3.0, max_s=None):
    """Corta o silêncio do fim, iguala o nível (RMS dos trechos ativos) e limita o pico, como master-sounds.py do shell."""
    x = np.asarray(x, dtype=np.float64)
    x = x - np.mean(x)
    x = lfilter(*butter(1, 40 / (SR / 2), "high"), x)
    pk = np.max(np.abs(x)) + 1e-9
    keep = np.where(np.abs(x) > pk * 10 ** (-54 / 20))[0]
    x = x[: keep[-1] + 1] if len(keep) else x
    x = resample_poly(x, OUT, SR)
    if max_s is not None and len(x) > int(max_s * OUT):
        x = x[: int(max_s * OUT)]
        k2 = int(0.05 * OUT)
        x[-k2:] *= np.cos(np.linspace(0, np.pi / 2, k2)) ** 2
    act = np.abs(x) > np.max(np.abs(x)) * 10 ** (-30 / 20)
    rms = np.sqrt(np.mean(x[act] ** 2)) + 1e-12
    x = x * (10 ** (rms_db / 20) / rms)
    ceil = 10 ** (peak_db / 20)
    over = np.max(np.abs(x))
    if over > ceil:
        x = np.tanh(x / ceil * 0.9) / np.tanh(0.9) * ceil if over > ceil * 1.5 else x * (ceil / over)
        x = np.clip(x, -ceil, ceil)
    k = max(1, int(fade_ms / 1000 * OUT))
    x[:k] *= np.linspace(0, 1, k)
    tail = int(0.012 * OUT)
    x[-tail:] *= np.linspace(1, 0, tail) ** 2
    q = x * 32767 + (rng.random(len(x)) - rng.random(len(x)))
    return np.clip(np.round(q), -32768, 32767).astype("<i2")


# ───────────────────────────── os sons ─────────────────────────────

def s_boot():
    t = Track(3.6)
    # subida de harpa em Dó lídio (o F# dá o ar de "abertura de aventura") e acorde de Dó maior 9 com cordas e sinos
    t.seq(0.00, ["C4", "G4", "C5", "E5", "G5", "B5", "D6", "F#6"], 0.085, 0.9, inst_harp, 0.8)
    t.seq(0.0, ["C3", "G3"], 0.0, 0.0, inst_tri)  # (silencioso: só marca o compasso)
    for nm in ("C4", "G4", "E5", "B5"):
        t.note(0.78, nm, 2.2, inst_strings, 0.42)
    t.note(0.78, "C3", 2.4, inst_tri, 0.6)
    t.seq(0.80, ["E6", "G6", "B6"], 0.16, 1.3, inst_bell, 0.5)
    t.seq(1.55, ["D6", "C6"], 0.22, 1.5, inst_bell, 0.42)
    t.note(1.30, "G5", 1.8, inst_flute, 0.35)
    t.note(1.62, "E6", 1.6, inst_flute, 0.3)
    return master(spc(t.buf, 150, 0.42, 0.42), -17, -2, max_s=3.6)


def s_unlock():
    t = Track(0.55)
    t.seq(0.0, ["G4", "C5", "E5"], 0.065, 0.5, inst_harp, 0.9)
    t.note(0.13, "C6", 0.4, inst_bell, 0.35)
    return master(spc(t.buf, 90, 0.3, 0.25), -18, -3, max_s=0.42)


def s_lock():
    t = Track(0.5)
    t.seq(0.0, ["E5", "C5", "G4"], 0.075, 0.42, inst_harp, 0.85)
    t.note(0.15, "C4", 0.35, inst_tri, 0.4)
    return master(spc(t.buf, 90, 0.28, 0.22), -18, -3, max_s=0.38)


def s_notify():
    t = Track(1.5)
    t.note(0.0, "B5", 1.1, inst_bell, 0.8)
    t.note(0.18, "E6", 1.3, inst_bell, 0.85)
    t.note(0.18, "G5", 1.0, inst_flute, 0.25)
    return master(spc(t.buf, 130, 0.4, 0.38), -16, -2, max_s=1.6)


def s_mail():
    t = Track(1.6)
    t.seq(0.0, ["D5", "G5", "B5", "D6"], 0.11, 0.9, inst_harp, 0.8)
    t.note(0.34, "G6", 1.1, inst_bell, 0.45)
    t.note(0.34, "B5", 1.0, inst_flute, 0.3)
    return master(spc(t.buf, 120, 0.4, 0.36), -16, -2, max_s=1.6)


def s_message():
    t = Track(1.5)
    # figura saltitante (sol-lá-si-mi): leve e simpática
    t.note(0.00, "C6", 0.30, inst_bell, 0.7)
    t.note(0.12, "A5", 0.30, inst_bell, 0.65)
    t.note(0.24, "B5", 0.30, inst_bell, 0.7)
    t.note(0.40, "E6", 1.0, inst_bell, 0.85)
    t.note(0.40, "G5", 0.9, inst_flute, 0.22)
    return master(spc(t.buf, 120, 0.4, 0.36), -16, -2, max_s=1.5)


def s_reminder():
    t = Track(2.0)
    for k, base in enumerate((0.0, 0.62)):
        t.seq(base, ["E5", "G5", "C6"], 0.14, 0.5, inst_bell, 0.7)
    t.note(1.12, "D6", 0.8, inst_bell, 0.75)
    t.note(1.12, "G5", 0.8, inst_strings, 0.28)
    return master(spc(t.buf, 140, 0.42, 0.4), -16, -2, max_s=2.0)


def s_connected():
    t = Track(1.0)
    t.seq(0.0, ["C5", "G5", "C6"], 0.09, 0.7, inst_harp, 0.85)
    t.note(0.22, "E6", 0.7, inst_bell, 0.5)
    return master(spc(t.buf, 110, 0.36, 0.32), -17, -2, max_s=1.0)


def s_wifi_off():
    t = Track(0.6)
    t.seq(0.0, ["A5", "F5", "D5"], 0.09, 0.4, inst_harp, 0.8)
    return master(spc(t.buf, 90, 0.28, 0.22), -18, -3, max_s=0.5)


def s_device_on():
    t = Track(0.65)
    t.seq(0.0, ["C5", "G5"], 0.1, 0.5, inst_bell, 0.8)
    return master(spc(t.buf, 100, 0.3, 0.28), -18, -3, max_s=0.6)


def s_device_off():
    t = Track(0.7)
    t.seq(0.0, ["G5", "C5"], 0.1, 0.5, inst_bell, 0.8)
    return master(spc(t.buf, 100, 0.3, 0.28), -18, -3, max_s=0.6)


def s_charging():
    t = Track(1.5)
    # escada ascendente tipo "power-up" (pulso 25 %) com brilho de sino no topo
    t.seq(0.0, ["C5", "D5", "E5", "G5", "C6", "E6"], 0.07, 0.18, inst_pulse, 0.6, duty=0.25)
    t.note(0.42, "G6", 1.0, inst_bell, 0.6)
    t.note(0.42, "C5", 1.0, inst_strings, 0.25)
    return master(spc(t.buf, 110, 0.36, 0.32), -18, -3, max_s=1.4)


def s_charger_off():
    t = Track(1.0)
    # o espelho do "carregando": escada descendente que esvazia, com um sino grave no fim
    t.seq(0.0, ["E6", "C6", "G5", "E5", "C5", "G4"], 0.07, 0.16, inst_pulse, 0.55, duty=0.25)
    t.note(0.35, "C5", 0.6, inst_bell, 0.5)
    t.note(0.35, "C4", 0.6, inst_strings, 0.22)
    return master(spc(t.buf, 100, 0.34, 0.3), -18, -3, max_s=0.95)


def s_battery_low():
    t = Track(1.7)
    # alerta gentil em Lá menor, duas vezes (descendo), sem som áspero
    for base in (0.0, 0.75):
        t.seq(base, ["E5", "C5", "A4"], 0.15, 0.45, inst_pulse, 0.55, duty=0.5)
    t.note(1.2, "A3", 0.5, inst_tri, 0.5)
    return master(spc(t.buf, 120, 0.4, 0.3), -15, -2, max_s=1.8)


def s_error():
    t = Track(0.7)
    t.note(0.0, "B3", 0.14, inst_pulse, 0.7, duty=0.5)
    t.note(0.15, "F3", 0.3, inst_pulse, 0.75, duty=0.5)
    return master(spc(t.buf, 80, 0.25, 0.18), -16, -2, max_s=0.55)


def s_test():
    t = Track(1.0)
    t.seq(0.0, ["C5", "E5", "G5", "C6", "E6"], 0.09, 0.6, inst_harp, 0.8)
    t.note(0.36, "G6", 0.6, inst_bell, 0.45)
    return master(spc(t.buf, 110, 0.36, 0.3), -16, -2, max_s=1.1)


def s_close_all():
    t = Track(0.6)
    t.seq(0.0, ["C6", "G5", "E5", "C5"], 0.07, 0.3, inst_harp, 0.8)
    return master(spc(t.buf, 80, 0.26, 0.2), -18, -3, max_s=0.5)


def s_toggle_on():
    t = Track(0.14)
    t.seq(0.0, ["C6", "G6"], 0.045, 0.07, inst_pulse, 0.7, duty=0.25)
    return master(spc(t.buf, 40, 0.1, 0.05), -19, -3, 0.5, max_s=0.14)


def s_toggle_off():
    t = Track(0.14)
    t.seq(0.0, ["G6", "C6"], 0.045, 0.07, inst_pulse, 0.7, duty=0.25)
    return master(spc(t.buf, 40, 0.1, 0.05), -19, -3, 0.5, max_s=0.14)


def s_click():
    t = Track(0.05)
    t.note(0.0, "F#6", 0.03, inst_pulse, 0.9, duty=0.125)
    return master(spc(t.buf, 30, 0.05, 0.02), -19, -3, 0.3, max_s=0.05)


def s_volume():
    t = Track(0.06)
    t.note(0.0, "B5", 0.04, inst_pulse, 0.8, duty=0.25)
    return master(spc(t.buf, 30, 0.05, 0.02), -21, -3, 0.3, max_s=0.05)


def s_whoosh():
    t = Track(0.3)
    x = noise_burst(0.22, 500, 5200, 0.9, 1.4)
    t.add(0.0, x)
    t.note(0.02, "C5", 0.2, inst_tri, 0.15)
    return master(spc(t.buf, 60, 0.2, 0.12), -19, -3, 4.0, max_s=0.3)


SOUNDS = {
    "boot": s_boot, "unlock": s_unlock, "lock": s_lock, "notify": s_notify, "mail": s_mail, "message": s_message,
    "reminder": s_reminder, "connected": s_connected, "wifi_off": s_wifi_off, "device_on": s_device_on,
    "device_off": s_device_off, "charging": s_charging, "charger_off": s_charger_off, "battery_low": s_battery_low, "error": s_error, "test": s_test,
    "close_all": s_close_all, "toggle_on": s_toggle_on, "toggle_off": s_toggle_off, "click": s_click, "volume": s_volume,
    "whoosh": s_whoosh,
}


def write_wav(path, pcm):
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(OUT)
        w.writeframes(pcm.tobytes())


def main():
    dest = sys.argv[1] if len(sys.argv) > 1 else "snes"
    os.makedirs(dest, exist_ok=True)
    for name, fn in SOUNDS.items():
        rng.bit_generator.state = np.random.default_rng(sum(map(ord, name))).bit_generator.state
        pcm = fn()
        write_wav(os.path.join(dest, name + ".wav"), pcm)
        print(f"{name:12s} {len(pcm) / OUT:5.2f} s  pico {np.max(np.abs(pcm)) / 32768:.2f}")


if __name__ == "__main__":
    main()
