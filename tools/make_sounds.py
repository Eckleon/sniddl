"""Generate Sniddl's five built-in alert sounds into app/sounds/*.wav.

Pure Python (no numpy): run `python tools/make_sounds.py` from the project folder.
Each sound is synthesized, so there are no third-party audio files or licences involved.
"""
import math
import os
import struct
import wave

RATE = 44100
OUT = os.path.join(os.path.dirname(__file__), "..", "app", "sounds")


def silence(sec):
    return [0.0] * int(RATE * sec)


def mix(dst, src, at_sec=0.0, gain=1.0):
    start = int(at_sec * RATE)
    need = start + len(src)
    if need > len(dst):
        dst.extend([0.0] * (need - len(dst)))
    for i, v in enumerate(src):
        dst[start + i] += v * gain
    return dst


def tone(partials, dur, tau, freq_fn=None):
    """partials: list of (freq_multiplier_or_hz, amp, decay_scale). freq_fn(t) overrides base freq."""
    n = int(RATE * dur)
    out = []
    phases = [0.0] * len(partials)
    for i in range(n):
        t = i / RATE
        v = 0.0
        for k, (f, a, d) in enumerate(partials):
            freq = freq_fn(t) * f if freq_fn else f
            phases[k] += 2 * math.pi * freq / RATE
            v += a * math.sin(phases[k]) * math.exp(-t / (tau * d))
        out.append(v)
    return out


def fade_in(s, ms=3):
    n = int(RATE * ms / 1000)
    for i in range(min(n, len(s))):
        s[i] *= i / n
    return s


def fade_out(s, ms=20):
    n = int(RATE * ms / 1000)
    for i in range(min(n, len(s))):
        s[-1 - i] *= i / n
    return s


def save(name, s, peak=0.7):
    m = max(abs(v) for v in s) or 1.0
    s = [v / m * peak for v in s]
    fade_in(s)
    fade_out(s)
    os.makedirs(OUT, exist_ok=True)
    path = os.path.join(OUT, name + ".wav")
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(b"".join(struct.pack("<h", int(max(-1, min(1, v)) * 32767)) for v in s))
    print(f"{name}.wav  {len(s) / RATE:.2f}s")


# 1. Pop: quick downward "bloop", soft and short
save("pop", tone([(1, 1.0, 1)], 0.11, 0.035, freq_fn=lambda t: 250 + 650 * math.exp(-t / 0.018)))

# 2. Chime: two rising bell notes (E6 -> A6)
chime = silence(0.0)
for at, f in ((0.0, 1318.5), (0.12, 1760.0)):
    mix(chime, tone([(f, 1.0, 1), (f * 2, 0.3, 0.6), (f * 3, 0.12, 0.4)], 0.8, 0.32), at)
save("chime", chime)

# 3. Ding: a single bell with bell-like (inharmonic) overtones
f = 1046.5
save("ding", tone([(f, 1.0, 1), (f * 2.76, 0.4, 0.5), (f * 5.4, 0.2, 0.3), (f * 8.93, 0.08, 0.2)], 1.0, 0.45))

# 4. Bubble: two quick upward "blub"s
def bubble(f0, f1, dur):
    n = int(RATE * dur)
    out, ph = [], 0.0
    for i in range(n):
        t = i / RATE
        freq = f0 * (f1 / f0) ** (t / dur)
        ph += 2 * math.pi * freq / RATE
        out.append(math.sin(ph) * math.sin(math.pi * t / dur) ** 1.5)
    return out
b = silence(0.0)
mix(b, bubble(320, 950, 0.11))
mix(b, bubble(480, 1400, 0.09), 0.085, 0.7)
save("bubble", b)

# 5. Blip: retro two-note game blip (B5 -> E6), square-ish
def square(freq, dur):
    n = int(RATE * dur)
    out = []
    for i in range(n):
        t = i / RATE
        v = sum(math.sin(2 * math.pi * freq * h * t) / h for h in (1, 3, 5, 7))
        out.append(v * math.exp(-t / 0.05))
    return out
bl = silence(0.0)
mix(bl, square(987.8, 0.06))
mix(bl, square(1318.5, 0.09), 0.07)
save("blip", bl, peak=0.5)
