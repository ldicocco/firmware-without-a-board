"""Writes levels.wav, the microphone input of ch13_sound_level: a 1 kHz tone at 16 kHz,
16-bit mono, 0.3 s at each of three peaks (1036, 8192 and 16384: -30, -12 and -6 dB of
full scale), then the end of the file, after which esp32sim's microphone is silent.

Run from this directory: python3 make_levels_wav.py
"""

import math
import struct
import wave

RATE = 16_000
PEAKS = (1036, 8192, 16384)
SECONDS_EACH = 0.3

samples = []
for peak in PEAKS:
    for n in range(int(RATE * SECONDS_EACH)):
        samples.append(round(peak * math.sin(2 * math.pi * 1000 * len(samples) / RATE)))

with wave.open("levels.wav", "wb") as out:
    out.setnchannels(1)
    out.setsampwidth(2)
    out.setframerate(RATE)
    out.writeframes(struct.pack(f"<{len(samples)}h", *samples))
