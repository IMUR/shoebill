# Notes for agents working in this repository

Read root `HANDOFF.md` first for the current live session state (Shoebill production Pi + Birdcall firmware) and `docs/HANDOFF.md` for detailed deployment history: it says what has been verified, what has not, and the staged plan for the device. `docs/ARCHITECTURE.md` has the rules, schemas, API and worker protocol. `docs/UI-PLAN.md` is the plan and task list for the new UI.

## Commands

```sh
cargo test                                  # unit tests; keep them passing
(cd web && npm ci && npm run build)         # type-check, then UI -> web/dist (embedded into the binary)
cargo build                                 # debug binary; reads web/dist from disk at run time
make pi                                     # static aarch64 release binary for the Pi
dev/demo.sh web|full /path/to/snapshot      # run on a desktop from the development snapshot
target/debug/shoebill seed-demo --data-dir demo-data   # made-up birds, to run the UI with no snapshot and no Pi
```

## Ground rules

- The Pi is a working device. Do on-device work only through the stages in `docs/HANDOFF.md`, and report the measurements each stage asks for.
- `birds.db` must stay in BirdNET-Pi's table layout. New data goes in `shoebill.db`.
- The decision logic lives in one place, `src/rules.rs`. Change it there, with a test.
- The worker scores audio and nothing else. Keep files, databases and decisions out of it. After changing it, re-run the parity check (`shoebill selftest "Pica pica_30s.wav" --expect "Pica pica:0.9120,0.9316,0.8857"`); the three values must not move.
- Do not commit model files (`*.tflite`), databases, `web/dist` or `target`.
- UI text is for someone who is not a developer: plain words, no service names.
- Settings are edited as a working copy and reach the device only on Save; star, ignore, add, seen and Later apply at once with Undo. Keep that split.
- The new screens' responses are structs in `src/web/screens.rs`. `cargo test` writes them as TypeScript into `web/src/lib/api/`: never edit those files by hand, and commit them when they change.
- A read that can touch many rows runs on a blocking thread (`off_thread` in `src/web/screens.rs`) and goes through `Db::read`, so it cannot hold up the pipeline.
