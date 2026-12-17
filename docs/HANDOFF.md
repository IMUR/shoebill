# Handoff: moving the shoebill device from BirdNET-Pi to this build

Written for whoever (person or agent) does the on-device work. It assumes access to the Pi over SSH and to the development snapshot. Nothing in this repository has been run on the Pi yet.

## 1. Summary

**Goal.** Replace the BirdNET-Pi installation on shoebill (Raspberry Pi Zero 2 W, PiSugar Whisplay, Raspberry Pi OS Trixie arm64) with this build: one Rust server that owns capture, decisions, storage, the API and the new UI, plus a small Python worker that only scores audio.

**What is kept from BirdNET-Pi:** its Python environment (`~/BirdNET-Pi/birdnet`), its model folder (`~/BirdNET-Pi/model`), its database file and clip folder (used in place, same formats), and `ffmpeg`, `arecord`, `curl`.

**What is replaced:** `birdnet_recording`, `birdnet_analysis`, `livestream`, Icecast, Caddy, PHP-FPM, the PHP pages, sox spectrograms, `birdnet.conf` and the three species list files.

**How.** In stages, each reversible, each with a check:

| Stage | What changes on the device | Risk |
|---|---|---|
| 1. Frontend only | shoebill runs beside BirdNET-Pi on port 8090 and reads its database. Nothing of BirdNET-Pi's is touched. | Low. Can be done right away. |
| 2. Takeover | BirdNET-Pi's recording and analysis stop; shoebill captures and scores. Old UI still on port 80. | Medium. This is where the unverified parts run for the first time. |
| 3. Port 80 | Caddy and PHP-FPM stop; shoebill serves on port 80. | Low once stage 2 is stable. |

`deploy/rollback.sh` returns from stage 2 or 3 to the state before stage 2.

## 2. What is verified, and where

All of this was run on Linux x86_64 with the snapshot's model files, sample database and test recordings.

| Check | Result |
|---|---|
| Worker scores vs BirdNET-Pi | Same values as upstream's own test expects for `tests/testdata/Pica pica_30s.wav`: 0.912, 0.9316, 0.8857. Identical with XNNPACK off. |
| Location list | 246 species at 34.0349, -118.503, week 51, threshold 0.03, model version 1. Matches an earlier run of BirdNET-Pi's own model code on aarch64. |
| Whole pipeline with a stand-in microphone | `ffmpeg` played `known-bird-magpie-audible.wav` in real time as stereo PCM in place of `arecord`. Chunks were scored, Eurasian Magpie was rejected as not expected and logged with the reason; after Unignore the next chunks were kept, rows landed in `birds.db` in the old layout, 6 s mp3 and wav clips were written and played back. |
| API, live events, live audio, login | Exercised with curl and a WebSocket client: Basic auth, session cookie, 401 without either, clip Range requests. |
| UI | Headless Chrome at 390×844 and 1280×860: all four tabs, star / ignore / add a bird / undo, day view, clip spectrogram and playback, live spectrogram, settings save, the leave-without-saving dialog. No console errors. |
| Web-only against the sample database | `birds.db` was byte-identical afterwards and its journal mode unchanged. |
| `import-birdnet` | Run on the snapshot's `birdnet.conf` (paths rewritten) with a test exclude list. |
| Notifications | Posted to a local HTTP listener; the per-bird gap was respected. |
| Unit tests | 19 pass (`cargo test`): rules, ring buffer, rate halving filter, config, import, databases. |
| aarch64 binary | Cross-compiled, static (musl), 4.2 MB. Run in web-only mode on `crtr` (Debian trixie aarch64); see section 4. |

### Not verified: needs the Pi

1. **`arecord` on `whisplaysound` feeding shoebill.** The command is the one BirdNET-Pi uses, writing raw PCM to stdout instead of files: `arecord -q -D whisplaysound -f S16_LE -c 2 -r 48000 -t raw`.
2. **The worker under `tflite_runtime` 2.17.1 on Python 3.13.** It was run under `ai_edge_litert`. It uses only `Interpreter(model_path=…)`, `allocate_tensors`, `get_input_details`, `set_tensor`, `invoke`, `get_tensor`. Turning XNNPACK off additionally needs `OpResolverType.BUILTIN_WITHOUT_DEFAULT_DELEGATES` and the `experimental_op_resolver_type` argument. If the Pi's runtime lacks either, `shoebill check` and the self-test now **fail** rather than carry on with XNNPACK on (since 0.1.1).
3. **Memory.** This is the main risk. On x86 the worker's resident memory was about 35 MB after start, 170 MB with the main model loaded and **330 MB after the first score**; with `worker.xnnpack = false` it peaked near 190 MB and scored about 30% slower. The Pi has about 415 MiB. BirdNET-Pi's analysis process loads the same models the same way (plus librosa), so the worker should be no larger than what runs today, but that is an inference, not a measurement. `deploy/measure-worker.sh` gets the real numbers on the Pi before stage 2 (section 6). shoebill itself used 10 MB web-only and 16 MB in full mode.
4. **Speed on the Zero.** BirdNET-Pi took 2.8 to 3.3 s per 15 s chunk. The worker should be similar or faster (no file read, no resampling).
5. **The deploy scripts**, including `measure-worker.sh`. Syntax-checked and linted only.
6. **Long runs:** behaviour over hours, after the microphone stalls, across midnight and across a reboot.
7. **Browsers other than Chrome.** Safari on iOS in particular has not been tried.

### Not built in this cut

- **Opus.** The live stream is uncompressed 16-bit mono at 24 kHz (about 384 kbit/s) over a WebSocket. Fine on a LAN; no encoder load on the Pi.
- **Reading ALSA directly from Rust.** `arecord` is still the reader, as a child process. There is one read of the microphone either way.
- **The map picker.** Settings has place name, coordinates and "Use current location". The latter only works over HTTPS, a browser rule, so on plain HTTP it explains that instead.
- **Whisplay LCD and button.**
- Bird photos, BirdWeather, RTSP sources, Apprise (replaced by one ntfy/webhook URL), weekly report, species pages and charts, changing the password or language in the UI, backup/restore, update, reboot and shutdown buttons.
- **Disk purge.** BirdNET-Pi deletes old clips when the disk fills; shoebill does not. The card is 470 GB and 2% used, so this is not urgent, but it is a gap.
- **PNG spectrograms.** Not written. The old UI will show a broken image for detections made by shoebill.
- A way to see below-cutoff hits later. They appear in the Live tab as they happen and are not stored.

## 3. Facts about the device (from the snapshot, 2026-12-17)

- Host `shoebill`, user `birdnet`, LAN address `192.168.254.136` at export. Admin path used so far: `crtr` → SSH to `drtr` → router forwarding → shoebill; the SSH config is on `drtr` at `/home/drtr/birdnet-experiment/ssh_config`.
- BirdNET-Pi at `/home/birdnet/BirdNET-Pi`, config `/etc/birdnet/birdnet.conf`, clips under `/home/birdnet/BirdSongs/Extracted`.
- Services at export: `birdnet_recording` and `birdnet_analysis` running but **not enabled at boot**; `caddy` and `icecast2` running and enabled; the optional ones off.
- Ports in use or reserved by BirdNET-Pi: 80 (Caddy), 8000 (Icecast), 8080 (log viewer), 8501, 8888. shoebill defaults to **8090**.
- `whisplaysound` is an ALSA `plug` over `dsnoop`, so two programs can read the microphone at once.
- Memory at export: 301 of 415 MiB used, 288 MiB of zram swap used.
- A recovery backup exists on `drtr` at `/home/drtr/backups/zerouter-birdnet-20261217/`. Do not modify it.

## 4. Build and copy

On any machine with Rust and Node 22 (see README):

```sh
make test
make pi          # target/aarch64-unknown-linux-musl/release/shoebill, static
```

`make pi` needs `cargo-zigbuild` and the musl target. Without them, a native build on an aarch64 Linux machine whose glibc is no newer than the Pi's should also work: `crtr` is Debian trixie aarch64 like the Pi and has cargo and node, so `make build` there gives `target/release/shoebill`. That native build has not been tried.

Copy to the Pi: the binary and the `deploy/` folder.

```sh
scp target/aarch64-unknown-linux-musl/release/shoebill deploy/* birdnet@shoebill:shoebill-deploy/
```

**Prebuilt binaries** are on `crtr` in `~/prj/shoebill/dist/`. They are not tracked in git; rebuild after any change.

| File | Version | sha256 | Run on aarch64? |
|---|---|---|---|
| `shoebill-aarch64-0.1.1` | 0.1.1 (adds `selftest`, the XNNPACK check, worker peak memory) | `81a1209a41c7b262d79459a406c7344d8c5edfff44bcbdd879b1f7eebb4f3c93` | Yes, web-only on `crtr`: `version`, `check`, API and UI |
| `shoebill-aarch64` | 0.1.0, commit `7b14b1f` | `778e747406f94664616a96231e84e583444dc9b3ba963c31fc458e8aa0d51e4e` | Yes, web-only on `crtr`: `version`, `check`, API, UI and a clip, using 15 MB |

Neither has been run in full mode on aarch64. Stage 1 behaves the same with either; `measure-worker.sh` and stage 2's parity gate need 0.1.1.

## 5. Stage 1: frontend only (can be done now)

**What it does.** Installs the binary, builds `/etc/shoebill/shoebill.toml` from `birdnet.conf` in web-only mode, and starts `shoebill.service` on port 8090. shoebill opens BirdNET-Pi's `birds.db` and clip folder for reading. It does not start Python, does not open the microphone, and does not change the database's journal mode. The web login is copied from `CADDY_PWD`.

```sh
ssh birdnet@shoebill
cd shoebill-deploy && sudo ./stage1-web-only.sh ./shoebill
```

**Check.**

- `shoebill check --config /etc/shoebill/shoebill.toml` prints only PASS lines (a WARN about a missing password is acceptable if none was set).
- `http://shoebill.local:8090/` loads; Today shows the same detections as the old UI; a detection opens, draws its spectrogram and plays.
- New detections made by BirdNET-Pi show up under Today within about 15 seconds (in web-only mode the page looks again on a timer, since nothing announces new rows).
- `systemctl is-active birdnet_recording birdnet_analysis caddy` is unchanged.

**Limits in this stage, by design.**

- Star, ignore and add are stored in shoebill's own database and shape the new UI only. They do not change what BirdNET-Pi saves. To make them count, set `shoebill set legacy.birdnet_dir=/home/birdnet/BirdNET-Pi` and restart: shoebill then rewrites BirdNET-Pi's `exclude_species_list.txt` and `whitelist_species_list.txt` on every change. That overwrites those two files; they are empty on this device today.
- The Ignored tab lists only birds ignored in the new UI. BirdNET-Pi does not record what it drops.
- The Live tab says it is unavailable.
- **Delete this detection** does remove the row and its clip from BirdNET-Pi's database and clip folder. It is the one action in this stage that changes BirdNET-Pi's data, and only when someone taps it and confirms.
- Settings are saved to `shoebill.toml` but only matter from stage 2 on. The page says so.
- Pins ("on your area list") do not show, because the location list comes from the worker, which is off. If memory allows, `shoebill set worker.enabled=true` turns it on with only the small location model loaded (about 70 MB on x86).

**Report back:** `free -m` before and after, `systemctl status shoebill`, the shoebill line of `ps -o rss,cmd -C shoebill`, and whether the UI works on the phone that will actually be used (Safari, if so).

**Undo:** `sudo systemctl disable --now shoebill`. Remove `/usr/local/bin/shoebill`, `/etc/shoebill` and `/var/lib/shoebill` to erase it completely.

### Working on the frontend

The UI is plain Svelte 5 in `web/src`: `App.svelte` (shell, tabs, toast, leave dialog), `views/Today.svelte`, `Detail.svelte`, `Live.svelte`, `Settings.svelte`, `Activity.svelte`, and `lib/` (`api.js`, `spectro.js` for both spectrograms, `Icon.svelte`). Styles are in `app.css` and each component.

```sh
cd web && npm ci
SHOEBILL=http://shoebill.local:8090 npm run dev    # hot reload, API calls go to the Pi
```

or with no Pi at all, `dev/demo.sh web /path/to/snapshot` and `SHOEBILL=http://127.0.0.1:8090 npm run dev`. To ship a UI change: `make pi`, copy the binary, `sudo systemctl restart shoebill`.

## 6. Stage 2: shoebill takes over capture and scoring

Do this when someone can watch it for an hour.

**Before.** Note `free -m`, and from the old UI or the log, how long an analysis takes.

**Measure first, then choose `worker.xnnpack`** (needs 0.1.1 or later, and stage 1 done):

```sh
sudo ./measure-worker.sh
```

It stops `birdnet_analysis` for a minute or two so two copies of the model are never loaded at once, scores BirdNET-Pi's reference recording with XNNPACK on and then off, and starts the analysis again if it was running. For each run it prints the scores and whether they match (`parity: PASS`), `XNNPACK: on|off`, `peak memory: N MB` and `time per 15 s of audio`. Pick the setting whose peak memory leaves room on the device and whose time stays well under the chunk length:

```sh
sudo -u birdnet shoebill set worker.xnnpack=false     # only if the numbers say so
```

Scores are compared to within 0.002, since a different CPU may move the last digit; on x86 they matched to four places either way. `shoebill selftest WAV [--expect NAME:P1,P2,…]` runs the same test by hand with the configured Python, model and XNNPACK setting.

**Run.**

```sh
sudo ./stage2-takeover.sh
```

It records which old services were running and enabled, stops and disables `birdnet_recording`, `birdnet_analysis`, `livestream` and `icecast2`, and sets `capture.enabled` and `worker.enabled`. Before starting shoebill it runs two gates: `shoebill check` (starts the worker, builds the location list, scores three seconds of silence, reports the worker's peak memory, confirms the XNNPACK setting took effect, and reads the microphone for two seconds), then the parity self-test on BirdNET-Pi's reference recording. If either fails it runs `rollback.sh` by itself.

**Check.**

- `journalctl -u shoebill -f` shows `worker ready (tflite_runtime …)` and `local bird list: 246 species` (the number depends on the week).
- The header says **Listening**. Activity → Device details shows a microphone level that moves with sound, the model runtime, "Bird model memory, peak" and "Last check took".
- Live shows a moving spectrogram and, after the first chunk, "What it's hearing".
- Play a bird recording near it. A bird expected in Santa Monica is saved and appears under Today without a reload. One that is not expected appears under Ignored with the reason; Unignore, play it again, and it is saved.
- The clip plays and its spectrogram draws.
- `dropped_chunks` in `/api/status` stays 0.

**Measure and report back.**

| What | How |
|---|---|
| Worker memory | "Bird model memory, peak" in Device details (`worker.peak_mb` in `/api/status`), and `ps -o rss,cmd -C python3` |
| shoebill memory | `ps -o rss,cmd -C shoebill` |
| System | `free -m`, and `dmesg | grep -i -E "oom|killed"` after an hour |
| Time per chunk | "Last check took" in Device details, or `last_score_ms` in `/api/status` |
| CPU | `top` for a minute: shoebill, python3, arecord |
| Stability | `systemctl status shoebill` after an hour: no restarts; `dropped_chunks` still 0 |

**If memory is tight.** `shoebill set worker.xnnpack=false` and restart: roughly half the worker memory on x86, slower scoring (`measure-worker.sh` gives the Pi's own numbers). If scoring then takes longer than the chunk, `dropped_chunks` will rise; raise `detection.chunk_seconds` no further than 30, or turn XNNPACK back on. `worker.threads` (1 to 4) is the other lever.

**Known side effect.** `birds.db` switches to write-ahead journaling. PHP runs as the `caddy` user; if it cannot create files next to the database, the old UI will fail to read it. If the old UI must keep working during this stage: `shoebill set storage.wal=false`, stop shoebill, `shoebill journal-mode delete`, start shoebill.

**Undo:** `sudo ./rollback.sh`.

## 7. Stage 3: retire the old web server

```sh
sudo ./stage3-port80.sh
```

Stops and disables Caddy and PHP-FPM and moves shoebill to port 80. Check `http://shoebill.local/`. Undo with `rollback.sh`.

After that, at leisure: enable-at-boot is already set for shoebill by stage 1; reboot once and confirm it comes back listening (BirdNET-Pi's recording and analysis were never enabled at boot on this device, so this is the first time listening survives a reboot). Uninstalling Caddy, PHP, Icecast and the BirdNET-Pi services is optional and not scripted. **Do not delete `~/BirdNET-Pi/birdnet` or `~/BirdNET-Pi/model`**: the worker runs from them.

## 8. Behaviour that differs from BirdNET-Pi

- **The include list is gone.** "Only these birds" has no equivalent; imported include entries become favorites. Exclude → ignored, whitelist → added, with the same precedence (ignored wins).
- **Nothing is scored until the location list has loaded.** BirdNET-Pi treats an empty list as "keep everything".
- **Clips** are mono, and are cut from memory around the detection, so they can reach past a 15 s boundary. Default length 6 s as before.
- **No recordings are written to the SD card** on their way to the model.
- **Not written any more:** `BirdDB.txt`, the per-recording `.json` files in `StreamData`, `IdentifiedSoFar.txt`, PNG spectrograms.
- **Rejected hits are stored** (30 days) with the reason.
- **Settings apply without restarts**, including chunk length.
- **Week number:** unchanged by default. See "Week numbers" in ARCHITECTURE.md for the `birdnet48` option and why it exists.

## 9. Decisions waiting for Fella

1. Whether favorites should be the only notification trigger (it is the default: notifications off, "only for my favorites" on).
2. `location.week_scale`: stay with BirdNET-Pi's behaviour, or switch to the 48-week mapping (fewer birds expected in December: roughly 150 instead of 246 at this location).
3. Whether to keep mp3 clips (needs ffmpeg per detection) or move to wav (larger, written directly).
4. What to build next from the "not built" list. The map picker, disk purge and the LCD are the ones the earlier design discussion touched.

## 10. Layout of this repository

```
src/            the server: main (CLI), config, app (shared state, ring buffer), capture, worker (link),
                pipeline, rules, db, clips, notify, import, check, web (API + UI serving)
worker/         shoebill_worker.py, the Python scoring worker (embedded into the binary at build)
web/            the Svelte UI; `npm run build` writes web/dist, which the binary embeds
deploy/         shoebill.service, stage1/2/3 scripts, measure-worker.sh, rollback.sh, common.sh
dev/demo.sh     run on a desktop from the snapshot
docs/           this file and ARCHITECTURE.md
```
