#!/usr/bin/env python3
"""Receive Birdcall protocol-v1 AUDIO frames and write a 48 kHz mono WAV.

This is the desktop side of the S3 bench test. It deliberately performs no
handshake: the development firmware opens TCP and sends AUDIO frames directly.
Sample indices are checked modulo 2**32, so ring overflows and network gaps are
visible to the receiver as well as in the firmware's own counters. One TCP
connection is one measurement: a disconnect invalidates that run, so restart
the receiver (and let firmware reconnect) rather than resuming a partial WAV.
"""

import argparse
import json
import socket
import struct
import sys
import time
import wave
from pathlib import Path

HEADER = struct.Struct("<BBH")
AUDIO_TYPE = 5
MAX_AUDIO_SAMPLES = 1024
SAMPLE_RATE = 48000


def recv_exact(conn: socket.socket, size: int) -> bytes:
    chunks = bytearray()
    while len(chunks) < size:
        data = conn.recv(size - len(chunks))
        if not data:
            raise EOFError(f"peer closed with {size - len(chunks)} bytes left in frame")
        chunks.extend(data)
    return bytes(chunks)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--listen", default="0.0.0.0")
    parser.add_argument("--port", type=int, default=8093)
    parser.add_argument("--seconds", type=float, default=600.0)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)

    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as server:
        server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        server.bind((args.listen, args.port))
        server.listen(1)
        print(f"LISTENING {args.listen}:{args.port}", flush=True)
        conn, peer = server.accept()
        with conn:
            print(f"CONNECTED {peer[0]}:{peer[1]}", flush=True)
            conn.settimeout(10.0)
            started = time.monotonic()
            next_report = started + 10.0
            expected = None
            frames = 0
            samples = 0
            gaps = 0
            missing_samples = 0
            late_frames = 0
            arrival_stalls = 0
            max_inter_frame_seconds = 0.0
            previous_arrival = None
            first_sample = None
            last_sample = None

            with wave.open(str(args.output), "wb") as wav:
                wav.setnchannels(1)
                wav.setsampwidth(2)
                wav.setframerate(SAMPLE_RATE)
                while time.monotonic() - started < args.seconds:
                    frame_type, flags, payload_len = HEADER.unpack(recv_exact(conn, 4))
                    if frame_type != AUDIO_TYPE or flags != 0:
                        raise ValueError(f"unexpected frame type={frame_type} flags={flags}")
                    if payload_len < 4 or payload_len > 4 + MAX_AUDIO_SAMPLES * 2:
                        raise ValueError(f"invalid AUDIO payload length {payload_len}")
                    payload = recv_exact(conn, payload_len)
                    index = struct.unpack_from("<I", payload)[0]
                    pcm = payload[4:]
                    if len(pcm) % 2:
                        raise ValueError("odd AUDIO sample byte count")
                    count = len(pcm) // 2
                    if not count or count > MAX_AUDIO_SAMPLES:
                        raise ValueError(f"invalid AUDIO sample count {count}")

                    if expected is None:
                        expected = index
                        first_sample = index
                    delta = (index - expected) & 0xFFFFFFFF
                    if delta:
                        if delta < 0x80000000:
                            gaps += 1
                            missing_samples += delta
                            print(f"GAP frame={frames} missing={delta}", flush=True)
                        else:
                            late_frames += 1
                            print(f"LATE frame={frames} delta={delta - 0x100000000}; dropped", flush=True)
                            continue
                    expected = (index + count) & 0xFFFFFFFF
                    last_sample = expected
                    wav.writeframesraw(pcm)
                    frames += 1
                    samples += count

                    now = time.monotonic()
                    if previous_arrival is not None:
                        inter_frame = now - previous_arrival
                        max_inter_frame_seconds = max(max_inter_frame_seconds, inter_frame)
                        if inter_frame > 0.200:
                            arrival_stalls += 1
                            print(f"ARRIVAL_STALL seconds={inter_frame:.3f}", flush=True)
                    previous_arrival = now
                    if now >= next_report:
                        elapsed = now - started
                        print(
                            f"PROGRESS elapsed={elapsed:.1f}s frames={frames} "
                            f"samples={samples} rate={samples / elapsed:.1f}/s "
                            f"gaps={gaps} missing={missing_samples} late={late_frames} stalls={arrival_stalls}",
                            flush=True,
                        )
                        next_report = now + 10.0

            elapsed = time.monotonic() - started
            summary = {
                "elapsed_seconds": round(elapsed, 3),
                "frames": frames,
                "samples": samples,
                "sample_rate": SAMPLE_RATE,
                "observed_samples_per_second": round(samples / elapsed, 3),
                "first_sample": first_sample,
                "next_sample": last_sample,
                "gaps": gaps,
                "missing_samples": missing_samples,
                "late_frames": late_frames,
                "arrival_stalls_over_200ms": arrival_stalls,
                "maximum_inter_frame_seconds": round(max_inter_frame_seconds, 6),
                "rate_tolerance": "1%",
                "wav": str(args.output),
            }
            print("SUMMARY " + json.dumps(summary, sort_keys=True), flush=True)
            rate_ok = abs(summary["observed_samples_per_second"] - SAMPLE_RATE) <= SAMPLE_RATE * 0.01
            return 0 if frames and rate_ok and not gaps and not missing_samples and not late_frames and not arrival_stalls else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (EOFError, OSError, ValueError) as exc:
        print(f"ERROR {exc}", file=sys.stderr, flush=True)
        raise SystemExit(2)
