# Notes for agents working in this repository

Read `docs/HANDOFF.md` first: it says what has been verified, what has not, and the staged plan for the device. `docs/ARCHITECTURE.md` has the rules, schemas, API and worker protocol.

## Commands

```sh
cargo test                                  # unit tests; keep them passing
(cd web && npm ci && npm run build)         # UI -> web/dist (embedded into the binary)
cargo build                                 # debug binary; reads web/dist from disk at run time
make pi                                     # static aarch64 release binary for the Pi
dev/demo.sh web|full /path/to/snapshot      # run on a desktop from the development snapshot
```

## Ground rules

- The Pi is a working device. Do on-device work only through the stages in `docs/HANDOFF.md`, and report the measurements each stage asks for.
- `birds.db` must stay in BirdNET-Pi's table layout. New data goes in `shoebill.db`.
- The decision logic lives in one place, `src/rules.rs`. Change it there, with a test.
- The worker scores audio and nothing else. Keep files, databases and decisions out of it. After changing it, re-run the parity check (`shoebill selftest "Pica pica_30s.wav" --expect "Pica pica:0.9120,0.9316,0.8857"`); the three values must not move.
- Do not commit model files (`*.tflite`), databases, `web/dist` or `target`.
- UI text is for someone who is not a developer: plain words, no service names.
- Settings are edited as a working copy and reach the device only on Save; star, ignore and add apply at once with Undo. Keep that split.
