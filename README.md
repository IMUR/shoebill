# shoebill

A rebuild of the shoebill bird-identification appliance (Raspberry Pi Zero 2 W + PiSugar Whisplay), replacing the BirdNET-Pi web stack with one small server and a new UI.

**Status: first working cut, not yet run on the Pi.** Everything below has been run on a desktop against the development snapshot's model files, sample database and test recordings. What has and has not been verified, and the staged plan for moving the device over, is in [`docs/HANDOFF.md`](docs/HANDOFF.md). Start there if you are picking this up.

## What it is

```
mic (ALSA) ── arecord ──► shoebill (Rust, one binary)
                            ├─ RAM ring buffer: one read of the mic feeds everything
                            ├─ chunks ──► Python worker (TFLite) ──► scores
                            ├─ rules: cutoff, ignored, expected-here, added-by-you
                            │     ├─ kept      ► birds.db (BirdNET-Pi's table layout) + clip
                            │     └─ rejected  ► shoebill.db, with the reason
                            ├─ JSON API, live events (SSE), live audio (WebSocket)
                            └─ the web UI (Svelte, embedded in the binary)
```

Two processes replace BirdNET-Pi's recording, analysis, live-stream, Icecast, Caddy and PHP-FPM services:

| Part | What it does | Where |
|---|---|---|
| `shoebill` | capture, decisions, storage, API, UI | `src/` (Rust) |
| scoring worker | turns audio into scores; nothing else | `worker/shoebill_worker.py` (embedded in the binary, written out at start) |
| UI | Today, Live, Settings, Activity | `web/` (Svelte 5, built to static files) |

The worker reuses the Python environment and model files BirdNET-Pi already installed. Its scores match BirdNET-Pi's: on upstream's reference recording it returns the same three values upstream's own test expects (0.912, 0.9316, 0.8857).

It can also run **web-only**: no microphone, no model, just the new UI over an existing BirdNET-Pi database. That is the first stage of the move and changes nothing in the existing install.

## Build

Needs a recent stable Rust (built here with 1.97), Node 22 and, for the Pi binary, `cargo-zigbuild` (`pip install cargo-zigbuild ziglang`, `rustup target add aarch64-unknown-linux-musl`).

```sh
make test     # unit tests
make build    # UI + release binary for this machine
make pi       # UI + static aarch64 binary: target/aarch64-unknown-linux-musl/release/shoebill
```

The UI is embedded from `web/dist`, so build it before the binary (`make` does). Without it the server still runs and says the UI is missing.

## Try it without a Pi

With the development snapshot (the folder holding `sample-state/`, `source/`, `assets/`):

```sh
(cd web && npm ci && npm run build) && cargo build

dev/demo.sh web /path/to/snapshot          # UI over a copy of the sample database

python3 -m venv .venv && .venv/bin/pip install numpy ai-edge-litert
PYTHON=.venv/bin/python dev/demo.sh full /path/to/snapshot   # whole pipeline; a test recording plays the microphone
```

Then open http://127.0.0.1:8090. In `full`, the recording is a Eurasian Magpie, which is not expected in Santa Monica: it appears under **Ignored** with the reason, and **Unignore** makes the next check keep it.

Without the snapshot, made-up data is enough to work on the UI (no microphone, so Live stays empty):

```sh
cargo build
target/debug/shoebill seed-demo --data-dir demo-data
target/debug/shoebill run --config demo-data/shoebill.toml
```

To work on the UI with hot reload against any running shoebill:

```sh
cd web && SHOEBILL=http://127.0.0.1:8090 npm run dev
```

## Commands

```
shoebill run            start the server
shoebill check          test config, paths, model, worker and microphone; prints PASS/WARN/FAIL lines
shoebill selftest WAV   score a recording once; prints scores, peak memory and timing
shoebill import-birdnet build a config (and bird choices) from an existing BirdNET-Pi install
shoebill set a.b=value  change settings in the config file
shoebill journal-mode   show or change how birds.db is journaled
shoebill init           write a default config
shoebill seed-demo      for development: fill a folder with made-up birds, recordings and a config
```

HTTPS is optional: point `server.https_listen`, `server.tls_cert` and `server.tls_key` at a certificate and shoebill serves it and redirects plain HTTP (HANDOFF section 8).

Config lives in one file, `/etc/shoebill/shoebill.toml` by default. Every setting is described in [`src/config.rs`](src/config.rs).

## More

- [`docs/HANDOFF.md`](docs/HANDOFF.md): summary, what is verified, what is not built, and the staged on-device plan with rollback.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md): the rules, both databases, the API, the worker protocol.
- [`docs/UI-PLAN.md`](docs/UI-PLAN.md): the new five-section UI: decisions, the API behind it, and the task list.
- [`deploy/`](deploy/): the systemd unit and the stage scripts.

The BirdNET model files are not in this repository. Check their license before redistributing them.
