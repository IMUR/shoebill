#!/usr/bin/env python3
"""Analyze a mono 16-bit WAV for the S3 clean-tone check (standard library only)."""

import argparse
import array
import cmath
import json
import math
import statistics
import sys
import wave


def fft(values: list[complex]) -> list[complex]:
    """Iterative radix-2 FFT; input length must be a power of two."""
    n = len(values)
    if n < 1 or n & (n - 1):
        raise ValueError("FFT size must be a power of two")
    output = list(values)
    j = 0
    for i in range(1, n):
        bit = n >> 1
        while j & bit:
            j ^= bit
            bit >>= 1
        j ^= bit
        if i < j:
            output[i], output[j] = output[j], output[i]
    length = 2
    while length <= n:
        root = cmath.exp(-2j * math.pi / length)
        half = length // 2
        for start in range(0, n, length):
            factor = 1 + 0j
            for offset in range(half):
                even = output[start + offset]
                odd = output[start + offset + half] * factor
                output[start + offset] = even + odd
                output[start + offset + half] = even - odd
                factor *= root
        length *= 2
    return output


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wav")
    parser.add_argument("--start", type=float, default=5.0, help="window start in seconds")
    parser.add_argument("--samples", type=int, default=65536, help="power-of-two FFT size")
    args = parser.parse_args()
    if args.samples < 16 or args.samples & (args.samples - 1):
        parser.error("--samples must be a power of two >= 16")

    with wave.open(args.wav, "rb") as source:
        if source.getnchannels() != 1 or source.getsampwidth() != 2:
            parser.error("WAV must be mono signed 16-bit PCM")
        rate = source.getframerate()
        first = int(args.start * rate)
        if first < 0 or first + args.samples > source.getnframes():
            parser.error("requested analysis window is outside the recording")
        source.setpos(first)
        raw = source.readframes(args.samples)
    samples = array.array("h")
    samples.frombytes(raw)
    if sys.byteorder != "little":
        samples.byteswap()

    window = [0.5 - 0.5 * math.cos(2 * math.pi * i / (args.samples - 1)) for i in range(args.samples)]
    coherent_gain = sum(window)
    spectrum = fft([complex(sample * weight, 0.0) for sample, weight in zip(samples, window)])
    bins = args.samples // 2
    amplitudes = [2.0 * abs(spectrum[k]) / coherent_gain for k in range(bins)]
    hz_per_bin = rate / args.samples
    minimum_bin = max(1, int(20 / hz_per_bin))
    maximum_bin = min(bins - 1, int(20000 / hz_per_bin))
    peak_bin = max(range(minimum_bin, maximum_bin + 1), key=amplitudes.__getitem__)
    peak = amplitudes[peak_bin]

    # Top separated peaks expose harmonics and unexpected spectral lines.
    remaining = set(range(minimum_bin, maximum_bin + 1))
    separated = []
    for _ in range(5):
        candidate = max(remaining, key=amplitudes.__getitem__)
        separated.append({"hz": round(candidate * hz_per_bin, 3), "dbfs": round(20 * math.log10(max(amplitudes[candidate] / 32768, 1e-15)), 3)})
        remaining.difference_update(range(max(minimum_bin, candidate - 4), min(maximum_bin, candidate + 4) + 1))

    excluded = set()
    fundamental = peak_bin
    for harmonic in range(1, 9):
        center = fundamental * harmonic
        if center > maximum_bin:
            break
        excluded.update(range(max(minimum_bin, center - 4), min(maximum_bin, center + 4) + 1))
    noise = [amplitudes[k] for k in range(minimum_bin, maximum_bin + 1) if k not in excluded]
    noise_median = statistics.median(noise) if noise else 0.0
    clipped = sum(1 for sample in samples if sample >= 32767 or sample <= -32768)
    max_step = max(abs(samples[i] - samples[i - 1]) for i in range(1, len(samples)))
    result = {
        "wav": args.wav,
        "sample_rate": rate,
        "window_start_seconds": args.start,
        "fft_samples": args.samples,
        "hz_per_bin": round(hz_per_bin, 6),
        "peak_hz": round(peak_bin * hz_per_bin, 3),
        "peak_dbfs": round(20 * math.log10(max(peak / 32768, 1e-15)), 3),
        "median_nonharmonic_noise_dbfs": round(20 * math.log10(max(noise_median / 32768, 1e-15)), 3),
        "peak_to_median_noise_db": round(20 * math.log10(max(peak / max(noise_median, 1e-15), 1e-15)), 3),
        "top_separated_peaks": separated,
        "clipped_samples_in_window": clipped,
        "maximum_adjacent_sample_step": max_step,
    }
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
