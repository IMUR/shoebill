#!/usr/bin/env python3
"""shoebill scoring worker.

A long-lived child of the shoebill server. It owns the two BirdNET TFLite
models and nothing else: no files, no database, no decisions.

Protocol (stdin -> stdout), one request at a time:

  request   one JSON line, optionally followed by raw audio bytes
  response  one JSON line

  {"op":"hello"}
      -> {"ok":true,"runtime":...,"model":...,"labels":6522}

  {"op":"warm"}        load the main model now instead of on the first score
      -> {"ok":true}

  {"op":"species","lat":34.03,"lon":-118.5,"week":51}
      -> {"ok":true,"species":[["Haemorhous mexicanus",0.95], ...]}
      Every label with an occurrence score >= "floor" (default 0.001),
      highest first. The server applies the user's threshold.

  {"op":"score","samples":720000,"overlap":0.0,"sensitivity":1.25,
   "top":10,"privacy_threshold":0}
  followed by samples*2 bytes of signed 16-bit little-endian mono 48 kHz PCM
      -> {"ok":true,"ms":2900,"slices":[
            {"start":0.0,"end":3.0,"human":false,
             "top":[["Pica pica",0.912], ...]}, ...]}

Scoring follows BirdNET-Pi (Nachtzuster fork, scripts/utils/analysis.py and
models.py) so results match the installation this replaces.

Run by hand for a parity check:
  shoebill_worker.py --model-dir DIR --selftest some_48k_mono.wav
"""
import argparse
import json
import math
import os
import sys
import time

import numpy as np

SAMPLE_RATE = 48000
CHUNK_SECONDS = 3.0
MIN_SECONDS = 1.5

MODEL = "BirdNET_GLOBAL_6K_V2.4_Model_FP16"
META_MODELS = {
    1: "BirdNET_GLOBAL_6K_V2.4_MData_Model_FP16",
    2: "BirdNET_GLOBAL_6K_V2.4_MData_Model_V2_FP16",
}


def load_runtime():
    """Return (interpreter module, description). Tries the small runtimes first."""
    errors = []
    try:
        import tflite_runtime.interpreter as tfl
        import tflite_runtime
        return tfl, "tflite_runtime " + getattr(tflite_runtime, "__version__", "?")
    except Exception as e:  # noqa: BLE001
        errors.append("tflite_runtime: %s" % e)
    try:
        from ai_edge_litert import interpreter as tfl
        return tfl, "ai_edge_litert"
    except Exception as e:  # noqa: BLE001
        errors.append("ai_edge_litert: %s" % e)
    try:
        from tensorflow import lite as tfl
        return tfl, "tensorflow.lite"
    except Exception as e:  # noqa: BLE001
        errors.append("tensorflow: %s" % e)
    raise RuntimeError("no TFLite runtime found (" + "; ".join(errors) + ")")


def read_labels(model_dir, model):
    with open(os.path.join(model_dir, model + "_Labels.txt"), encoding="utf-8") as f:
        labels = [line.strip() for line in f if line.strip()]
    # "Scientific name_Common name" -> "Scientific name"
    if labels and labels[0].count("_") == 1:
        labels = [label.split("_", 1)[0] for label in labels]
    return labels


class Worker:
    def __init__(self, model_dir, meta_version=1, threads=None, xnnpack=True):
        tfl, self.runtime = load_runtime()
        self._options = {}
        if not xnnpack:
            # Plain built-in kernels: slower, but the model's weights are not
            # unpacked into a second copy, which saves a lot of memory.
            try:
                self._options["experimental_op_resolver_type"] = tfl.OpResolverType.BUILTIN_WITHOUT_DEFAULT_DELEGATES
                self.runtime += " (no XNNPACK)"
            except AttributeError:
                self.runtime += " (XNNPACK cannot be turned off in this runtime)"
        Interpreter = tfl.Interpreter
        self.model_dir = model_dir
        self.labels = read_labels(model_dir, MODEL)
        self._threads = threads
        self.net = None  # loaded on first score: web-only setups never need it
        self.human = np.array(["Human" in label for label in self.labels])

        self.meta_name = META_MODELS[meta_version]
        self.meta = None  # loaded on first use, it is only needed when the place or week changes
        self._Interpreter = Interpreter

    def _load_net(self):
        kwargs = dict(self._options)
        if self._threads:
            kwargs["num_threads"] = self._threads
        self.net = self._Interpreter(model_path=os.path.join(self.model_dir, MODEL + ".tflite"), **kwargs)
        self.net.allocate_tensors()
        self.net_in = self.net.get_input_details()[0]["index"]
        self.net_out = self.net.get_output_details()[0]["index"]

    # -- location model ---------------------------------------------------
    def species(self, lat, lon, week, floor=0.001):
        if self.meta is None:
            self.meta = self._Interpreter(model_path=os.path.join(self.model_dir, self.meta_name + ".tflite"), **self._options)
            self.meta.allocate_tensors()
            self.meta_in = self.meta.get_input_details()[0]["index"]
            self.meta_out = self.meta.get_output_details()[0]["index"]
        sample = np.expand_dims(np.array([lat, lon, week], dtype="float32"), 0)
        self.meta.set_tensor(self.meta_in, sample)
        self.meta.invoke()
        scores = self.meta.get_tensor(self.meta_out)[0]
        order = np.argsort(-scores, kind="stable")
        out = []
        for i in order:
            s = float(scores[i])
            if s < floor:
                break
            out.append([self.labels[i], round(s, 6)])
        return out

    # -- main model -------------------------------------------------------
    @staticmethod
    def split(sig, overlap):
        step = int((CHUNK_SECONDS - overlap) * SAMPLE_RATE)
        size = int(CHUNK_SECONDS * SAMPLE_RATE)
        chunks = []
        for i in range(0, len(sig), step):
            part = sig[i:i + size]
            if len(part) < int(MIN_SECONDS * SAMPLE_RATE):
                break
            if len(part) < size:
                padded = np.zeros(size, dtype="float32")
                padded[:len(part)] = part
                part = padded
            chunks.append(part)
        return chunks

    def score(self, pcm16, overlap=0.0, sensitivity=1.25, top=10, privacy_threshold=0.0):
        if self.net is None:
            self._load_net()
        sig = pcm16.astype("float32") / 32768.0
        slope = max(0.5, min(1.0 - (sensitivity - 1.0), 1.5))
        human_cutoff = max(10, int(6000 * privacy_threshold / 100.0))
        slices = []
        start = 0.0
        for chunk in self.split(sig, overlap):
            self.net.set_tensor(self.net_in, chunk[np.newaxis, :])
            self.net.invoke()
            logits = self.net.get_tensor(self.net_out)[0]
            p = 1.0 / (1.0 + np.exp(-slope * logits))
            order = np.argsort(-p, kind="stable")
            end = start + CHUNK_SECONDS
            slices.append({
                "start": round(start, 3),
                "end": round(end, 3),
                "human": bool(self.human[order[:human_cutoff]].any()),
                "top": [[self.labels[i], round(float(p[i]), 4)] for i in order[:top]],
            })
            start = end - overlap
        return slices


def read_exact(stream, n):
    buf = bytearray()
    while len(buf) < n:
        part = stream.read(n - len(buf))
        if not part:
            raise EOFError("stdin closed in the middle of an audio block")
        buf.extend(part)
    return bytes(buf)


def serve(worker):
    stdin = sys.stdin.buffer
    stdout = sys.stdout.buffer

    def reply(obj):
        stdout.write(json.dumps(obj, separators=(",", ":")).encode("utf-8") + b"\n")
        stdout.flush()

    while True:
        line = stdin.readline()
        if not line:
            return
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
            op = req.get("op")
            if op == "hello":
                reply({"ok": True, "runtime": worker.runtime, "model": MODEL,
                       "meta_model": worker.meta_name, "labels": len(worker.labels)})
            elif op == "warm":
                if worker.net is None:
                    worker._load_net()
                reply({"ok": True})
            elif op == "species":
                week = float(req["week"])
                if not math.isfinite(week):
                    week = -1.0
                reply({"ok": True, "species": worker.species(
                    float(req["lat"]), float(req["lon"]), week, float(req.get("floor", 0.001)))})
            elif op == "score":
                n = int(req["samples"])
                # read the audio before anything can fail, so the stream stays in step
                raw = read_exact(stdin, n * 2)
                t0 = time.time()
                pcm = np.frombuffer(raw, dtype="<i2")
                slices = worker.score(
                    pcm,
                    overlap=float(req.get("overlap", 0.0)),
                    sensitivity=float(req.get("sensitivity", 1.0)),
                    top=int(req.get("top", 10)),
                    privacy_threshold=float(req.get("privacy_threshold", 0.0)),
                )
                reply({"ok": True, "ms": int((time.time() - t0) * 1000), "slices": slices})
            elif op == "quit":
                reply({"ok": True})
                return
            else:
                reply({"ok": False, "error": "unknown op %r" % (op,)})
        except EOFError:
            return
        except Exception as e:  # noqa: BLE001
            reply({"ok": False, "error": "%s: %s" % (type(e).__name__, e)})


def selftest(worker, path, sensitivity, cutoff):
    import wave
    with wave.open(path, "rb") as w:
        if w.getframerate() != SAMPLE_RATE or w.getsampwidth() != 2:
            raise SystemExit("selftest needs 48 kHz 16-bit WAV")
        raw = w.readframes(w.getnframes())
        pcm = np.frombuffer(raw, dtype="<i2")
        if w.getnchannels() > 1:
            pcm = pcm.reshape(-1, w.getnchannels()).mean(axis=1).astype("<i2")
    t0 = time.time()
    slices = worker.score(pcm, sensitivity=sensitivity)
    print("runtime: %s, %d slices in %.2fs" % (worker.runtime, len(slices), time.time() - t0))
    for s in slices:
        name, p = s["top"][0]
        flag = "KEEP" if p >= cutoff else "    "
        print("%5.1f-%5.1f  %s %-32s %.4f%s" % (s["start"], s["end"], flag, name, p, "  [human]" if s["human"] else ""))


def main():
    ap = argparse.ArgumentParser(description="shoebill scoring worker")
    ap.add_argument("--model-dir", required=True)
    ap.add_argument("--meta-version", type=int, default=1, choices=[1, 2])
    ap.add_argument("--threads", type=int, default=0)
    ap.add_argument("--no-xnnpack", action="store_true", help="use less memory, score more slowly")
    ap.add_argument("--selftest", metavar="WAV")
    ap.add_argument("--sensitivity", type=float, default=1.25)
    ap.add_argument("--cutoff", type=float, default=0.7)
    args = ap.parse_args()

    worker = Worker(args.model_dir, args.meta_version, args.threads or None, not args.no_xnnpack)
    if args.selftest:
        selftest(worker, args.selftest, args.sensitivity, args.cutoff)
    else:
        serve(worker)


if __name__ == "__main__":
    main()
