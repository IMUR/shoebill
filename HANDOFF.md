# Session handoff — Shoebill appliance + Birdcall satellite microphones

Written 2026-12-28 evening so a fresh session/agent can continue with **zero prior chat context**. Keep this file updated when state changes; commit and push it to **both** git remotes. `docs/HANDOFF.md` holds detailed production deployment history and earlier sections of this log.

---

## 0. TL;DR for the next agent

1. **Shoebill on the Pi is standalone and working.** `0.3.7` is running on `192.168.254.136` (Wi-Fi `Internet Tube`) and reachable over ethernet `192.168.254.128`, listening (`arecord` running), `https://birds.shoes` returning **200**, `shoebill.local` → `.136`. It has **zero BirdNET-Pi runtime dependency** and BirdNET-Pi's old folders have been moved off their live paths into a backup stash (`/var/backups/birdnet-pi-retired-20261228-165902/`). Do **not** delete that stash or `/var/backups/shoebill-before-*` — they are the rollback lifelines.
2. **Birdcall S3 is complete and included in the current `birdcall/m1-sources` branch.** ESP-IDF **`v6.1` (`fff9895c`)** builds and runs signed C++ firmware on the attached XIAO ESP32-C5 on the frozen two-slot OTA partition layout with **zero eFuse changes**. The IM73D122 is wired: **stride 2, 384,000 raw words/s, 50.35% ones, stable MSB-first**. The full **600.007 s** stream carried **28,800,384 samples** with **zero DMA overruns, ring drops, receiver gaps or late frames**; filter CPU was **11.257%** at 160 MHz. The clean-tone FFT peaked at **999.756 Hz**, **60.661 dB** above median non-harmonic noise, with zero clipping. Exact results and the 5 GHz channel-48 workaround are in `birdcall/README.md` → **S3 hardware results**.
3. **Current software work and next actions:**
   - **M1a and M1b (full M1) are implemented on `birdcall/m1-sources`, not deployed to the Pi.** M1a: additive `shoebill.db` source tables, authenticated safe source API + SSE, watch-driven capture off/on, **Settings → Microphones** with immediate switches. M1b adds the per-source runtime registry (own 75 s ring, status, live stream and watch per source), `[[command_sources]]` test config persisted predictably in `shoebill.db`, `detection.max_sources` (default 2) enforced with the plain message, a 10 s no-audio watchdog for command sources (process-group kill, no orphans), fair round-robin scoring with one outstanding score, per-source drops + gaps + "what it's hearing", cross-source merge in `src/rules.rs` (first source owns row/clip/notification, later hearer adds a link), collision-safe clip names, `heard_by` on detection responses and the detection page, per-source `/api/live?source=` and `/api/hearing?source=`, the struggling flag (SB-22), and `shoebill sources` + per-source `check`. `cargo test` (**126 tests**) passes; the web UI builds. Review fixes cover fast off→on cursor reset, ring-generation-safe clips, startup limit enforcement, any-source listening/health, per-source Live filtering and watchdog backoff. A controlled three-source boot verified only two processes start, the third is rejected until room is freed, source-1 status compatibility, `live`/`live_any`, and config save/reload. **The staged S5 hour run on the Pi is still pending and has NOT been run; the parity selftest has NOT been re-run on the Pi. This is not Add a birdcall (M3) and no pairing endpoints exist.**
   - Next software slices: **M2** authenticated Birdcall link, then **M3 Add a birdcall** pairing UI. Do not expose a dead Add button or claim pairing works before those land. S1/S2 and firmware S4 remain required hardware gates before real Pi pairing.
   - **S1/S2 on the Pi require the owner present and watching** (Section 4, Step 3). Production Shoebill remains `0.3.7`; M1a/M1b have not been deployed and capture/scoring parity is unchanged.
   - The C5 remains on the signed **release S3 image** (capture active, Wi-Fi/bench USB console excluded). Do not power-cycle unnecessarily.

---

## 1. Repository, git remotes and rules

### Git topology (`/home/crtr/prj/shoebill`, machine `cooperator`)
Two remotes — names are non-obvious (`origin` is NOT GitHub):
- `github` → `git@github.com:IMUR/shoebill.git` (GitHub `IMUR/shoebill`; `main` tracks `github/main`).
- `origin` → `ssh://git@git.rtr.dev:6666/rtr/shoebill.git` (private RTR git server).
- **Owner wants both remotes kept up to speed:** push branches/`main` to **both** `github` and `origin` after committing (`git push github <branch> && git push origin <branch>`).
- `gh` CLI is **not installed/authed** on `cooperator`. Push branches and give PR URLs (`https://github.com/IMUR/shoebill/pull/new/<branch>`). Never force-push.
- Branches right now:
  - `main` = `5ebcbf8` (synced to both remotes, matches Pi source for `0.3.7` + hotspot scan snapshot fix).
  - `birdcall/m0-scaffold` = `main` + scaffold `74f80bc` + handoff/remote-access/wiring documentation.
  - `birdcall/m0-s3-capture` adds the real capture task, PSRAM ring, development-only Wi-Fi/serial bench, receiver/FFT tools, separate release build and S3 measurements.
  - **`birdcall/m1-sources` (checked out)** includes S3 plus M1a built-in microphone persistence, API and UI controls. `birds.db` and the Python scoring worker remain untouched.

### Hard project rules (from `AGENTS.md`, PRD §14, and owner)
- **`birds.db` keeps BirdNET-Pi's table layout** (`birds.db` is now at `/var/lib/shoebill/birds.db`, schema unchanged). New tables/columns go in `shoebill.db`.
- **Decision logic lives in `src/rules.rs`** with unit tests (includes cross-source merge when added).
- **Python scoring worker and its protocol are untouched.** Parity values for `"Pica pica_30s.wav"` must stay **`0.9120, 0.9316, 0.8857`** with `worker.xnnpack = false`. Do **not** change `PdmFilter.h` behaviour in Birdcall either (vendored unchanged).
- **Never edit `web/src/lib/api/*.ts` by hand** — they are generated by `cargo test` from structs in `src/web/screens.rs` (commit generated TS when structs change).
- **Large DB reads** run on blocking threads via `off_thread` / `Db::read`.
- **UI text is plain English for non-developers:** no "BLE", "TCP", "OTA", "provisioning", "firmware slot", service names or protocol jargon on screen.
- **Settings split:** star/ignore/seen/add/Later and **Microphones page device actions** apply at once; general settings stay a working copy until Save (PRD §6).
- **Never burn eFuses** on birdcall without explicit written owner approval (FW-5). Never put signing private key in repo, on Pi, or in logs. `*.pem` is globally gitignored.
- Never edit shared files while running parallel `bash` git commits in the same tool-call batch (caused doc race repeats); commit in a separate turn after edits finish.

---

## 2. Machine and tooling cheatsheet (`cooperator`)

- `cooperator` is aarch64 Linux (Pi 5-class SoC, 4 CPU cores, 941 GB root disk with **~785 GB free**). `crtr` user is in `dialout` (can open `/dev/ttyACM0` without sudo) and `sudo -n` works (NOPASSWD).
- **`/tmp` is an 8 GB tmpfs sitting ~97% full** because of another process's `/tmp/vice-housekeeping-venv314` (~6.8 GB — **not ours; do NOT delete it**). Always set `TMPDIR=/home/crtr/.cache/shoebill-bench/tmp` for manual IDF builds, or use `make birdcall` (Makefile already sets `TMPDIR` inside `birdcall/build/.tmp` and recreates `birdcall/sdkconfig` so `sdkconfig.defaults` edits always apply — **don't edit `birdcall/sdkconfig` directly expecting persistence**).
- Build/flash env snippet for direct `idf.py`/`esptool` use:
  ```sh
  export IDF_PATH="$HOME/esp/esp-idf"
  export IDF_TOOLS_PATH="$HOME/.espressif"
  export TMPDIR="$HOME/.cache/shoebill-bench/tmp"
  export PATH="$HOME/.espressif/python_env/idf6.1_py3.14_env/bin:$PATH"
  source "$IDF_PATH/export.sh" >/dev/null 2>&1
  # then `idf.py build`, `idf.py -p /dev/ttyACM0 flash`, or `python -m esptool ...`
  ```
  Do **not** run `idf.py set-target esp32c5 build` in one command on a fresh build dir (hit Ninja regen quirk); `CONFIG_IDF_TARGET="esp32c5"` is already in `sdkconfig.defaults` so plain `idf.py build` works.

### Key paths on `cooperator`
- ESP-IDF v6.1 checkout: `~/esp/esp-idf` at commit **`fff9895c`** (`v6.1`). Tools: `~/.espressif` (`riscv32-esp-elf` 15.2.0 aarch64, Python env `idf6.1_py3.14_env`). *(User also had an earlier v6.1 dir — same `~/esp/esp-idf` — we left it in place and used it per owner's decision to use v6.1.)*
- **Birdcall RSA-3072 signing key (SECRET):** `~/.shoebill-keys/birdcall-signing-rsa3072.pem` (dir `0700`, key `0600`). Public key: `~/.shoebill-keys/birdcall-signing-rsa3072.pub.pem` (SHA-256 of DER public key: `234560763ca11da09b7d2435b0b63045b4e695ce0b0e4f233adca2ff4663a788`). Never copy to Pi or repo. Remind owner to back it up offline.
- BirdNETMic reference clone (`v2.08`, exact commit `702a18de47cd2599dd0c2ff7cd3bb33a847ddd0b`): `/home/crtr/.cache/shoebill-bench/birdnetmic-ref`.
- Bench PDM probe project & logs: `/home/crtr/.cache/shoebill-bench/pdm-probe/` (`run-probe.sh` builds & flashes it to `/dev/ttyACM0` — use `TMPDIR` env above when running it) and `/home/crtr/.cache/shoebill-bench/logs/`.

---

## 3. Shoebill production Pi state (verified)

- **Host:** `shoebill` Raspberry Pi Zero 2 W, **415 MiB RAM**, Raspberry Pi OS Trixie aarch64, Python 3.13.5.
- **SSH (key `~/.ssh/id_ed25519`, user `birdnet`, `sudo -n` works):**
  - Wi-Fi: `ssh -o BatchMode=yes -o ConnectTimeout=5 -i ~/.ssh/id_ed25519 birdnet@192.168.254.136`
  - Ethernet: same with `192.168.254.128` (ethernet is **plugged in right now** — great lifeline).
- **Version running:** `shoebill 0.3.7` (`systemctl is-active shoebill caddy avahi-daemon bluetooth` all `active`), `arecord` running, worker ready `tflite_runtime 2.17.1 (no XNNPACK)`. `https://birds.shoes` = **200** (Caddy terminates TLS with `/etc/shoebill/tls/*.pem` and proxies `127.0.0.1:8090`; `http://` redirects `307` to `https://birds.shoes` with no Basic-auth challenge). HTML username/passphrase sign-in with session cookie; `0.3.6` removed `WWW-Authenticate` from Shoebill `401`s — **never re-add `WWW-Authenticate`** or native browser Basic modal pops over sign-in page (and `state.svelte.ts` skips status polling while signed out).

### Remote access and current sign-in name (configured 2026-12-29)
- **Remote access works with Tailscale ON.** `birds.shoes` still resolves publicly to the private Wi-Fi address `192.168.254.136`; it is not a public endpoint and Tailscale OFF only works on the home LAN. `drtr` advertises the single-host route `192.168.254.136/32`, approved on the Headscale controller. The owner confirmed remote reachability by loading the sign-in page from a phone on a remote network. No Pi, Caddy, DNS, Ethernet or Bluetooth configuration was changed for this.
- `drtr`'s previous Tailscale preferences were backed up to **`/home/drtr/birdnet-experiment/tailscale-prefs-before-shoebill-20261229-000809.json`**. The route was added with `tailscale set --advertise-routes=...` while preserving all five existing routes. The controller is Headscale v0.29.2 on `cooperator` (`https://vpn.rtr.dev`); the new route was approved with `sudo headscale nodes approve-routes -i 3 -r ...`, also preserving every existing approved route. Do not advertise the whole LAN just for Shoebill.
- **Route rollback:** on `drtr`, run `sudo tailscale set --advertise-routes="192.168.254.10/32,192.168.254.12/32,192.168.254.23/32,192.168.254.34/32,192.168.254.45/32"`; on `cooperator`, run the same removal from the approved list with `sudo headscale nodes approve-routes -i 3 -r "192.168.254.10/32,192.168.254.12/32,192.168.254.23/32,192.168.254.34/32,192.168.254.45/32"`.
- **Active Shoebill username is now `shoebill`; the passphrase is unchanged and is not recorded here.** It was changed through the supported session-authenticated `PUT /api/credentials` API and a fresh sign-in plus authenticated `/api/status` were verified. Credentials are seeded from TOML only on first start and then live in `shoebill.db` (`meta` key `signin`), so the database—not a stale seed name in `/etc/shoebill/shoebill.toml`—is the current source of truth. A temporary Tailscale Serve HTTPS attempt failed because this Headscale setup does not implement that feature; `tailscale serve status` remained **No serve config**, so there is nothing extra to disable.

### Self-contained runtime (all under `/var/lib/shoebill`)
`/etc/shoebill/shoebill.toml` (`birdnet:birdnet` mode `600` — **always run `shoebill set` via `sudo -u birdnet`**, because `Config::save` writes `0600` and root-run would make it unreadable by service):
- `paths.birds_db = "/var/lib/shoebill/birds.db"` (WAL, `birdnet:birdnet`)
- `paths.clips_dir = "/var/lib/shoebill/clips"` (`By_Date` inside; all 46 pre-existing clips verified)
- `paths.model_dir = "/var/lib/shoebill/model"`
- `worker.python = "/var/lib/shoebill/venv/bin/python3"` (minimal venv: `numpy==2.5.5` + `tflite_runtime==2.17.1` only; `tflite_runtime` `.whl` also stashed in `/var/lib/shoebill/wheels/`).
- Parity WAV saved at `/var/lib/shoebill/testdata/Pica pica_30s.wav`. Self-test command (**only when `shoebill.service` is stopped** — two loaded model workers can OOM the 415 MiB Pi!): `sudo -u birdnet /usr/local/bin/shoebill selftest "/var/lib/shoebill/testdata/Pica pica_30s.wav" --expect "Pica pica:0.9120,0.9316,0.8857"`. Same warning for `shoebill check` (loads model).

### Retired BirdNET-Pi (nothing runs from it)
- Old folders (`~/BirdNET-Pi`, `~/BirdSongs`, `~/phpsysinfo`, `/etc/birdnet`, `/etc/avahi/services/http.service`) moved intact into root-only **`/var/backups/birdnet-pi-retired-20261228-165902/`** via same-filesystem rename. They no longer exist at live paths. Zero symlinks point to them; zero BirdNET systemd unit files/symlinks remain (`birdnet_recording` etc. gone; `php8.4-fpm` disabled/inactive; `icecast2` init.d removed; `rollback.sh` refuses to run). `shoebill.local` resolved by stock `avahi-daemon` (old `avahi-alias` pinned stale hotspot IP `10.99.99.1` and was removed).
- Rollback points on Pi: `/var/backups/shoebill-before-selfcontained-20261229-003514/` (path rollback), `/var/backups/shoebill-before-037-20261228-174448/` (`0.3.6` binary + prior `wifi_app.py`), plus older `/var/backups/shoebill-before-03*`.

### Wi-Fi / hotspot / Whisplay `WiFi` design (hard-won facts — do not regress)
- One CYW43430 (`brcmfmac` 43430) Wi-Fi/BT radio. Hotspot and client can't coexist. All `deploy/wifi.py` mutating ops are `flock`-serialized on `/run/shoebill-wifi.lock` (PR-8 pairing helper must coordinate on radio lock and never run during Wi-Fi setup hotspot).
- **Hotspot WPA2:** `proto=rsn` + **`pmf=disable`** gives `WPA-PSK WPA-PSK-SHA256`, `ieee80211w=0` — without `proto=rsn` NM gave `key_mgmt=NONE`; with default PMF it gave SAE/PMF where clients timed out associating. **Never modify/bounce a live hotspot profile** (can leave brcmfmac advertising without answering). Recreate profile fresh on `hotspot()`, bring AP up once.
- **Portal plumbing (not Caddy):** `wifi.py` maintains dnsmasq catch-all `/etc/NetworkManager/dnsmasq-shared.d/shoebill-captive.conf` (`address=/#/10.99.99.1`) and nft table `inet shoebill-setup` redirecting TCP 80 on `wlan0` to portal `10.99.99.1:8091` (`PORTAL_PORT` in `src/setup.rs`; nft table & snapshot removed on `stop`). Any Host header reaches portal.
- **Portal popup network list:** `wifi.py hotspot()` runs one real STA scan on all channels **before** AP comes up, writes `/run/shoebill-wifi-scan.json`; `scan()` merges snapshot with `nmcli ... list --rescan no`. Why: kernel `cfg80211` BSS cache expires non-home-channel networks after **~15 s** in AP mode (left only strong ch-5 `Internet Tube` bleeding into ch-6 hotspot!), while forcing firmware rescan in AP mode triggers `brcmf_escan_timeout` stalls. Never use bare `--rescan no` and never rescan in AP mode. Pre-AP scan adds ~4 s (total hotspot start ~7.9 s).
- **Hotspot-to-client `join()`:** candidate client profile created with `connection.autoconnect=no`, hotspot brought fully down, settle, **one** `nmcli connection up`, `autoconnect=yes` only after verified IP. (`autoconnect=yes` on creation let NM autoconnect start and our `up` 1.5 s later cancel its 4-way handshake.) Verified 4.0 s join with known-good PSK. Failed join restores hotspot with **same code** only if `was_hotspot` (otherwise `stop()`).
- **`src/setup.rs`:** explicit in-memory `Setup` state (`hotspot`/`joining`/`failed`/`joined`/`ended`), idempotent awaited `end()` on `radio` mutex (teardown in spawned task so caller disconnect can't abort), `/api/setup/done` on both routers with CORS `*`. Supports optional `target_ssid` lock (phone only asks that password; server returns `403` for other SSIDs) — **Whisplay `Hotspot setup` currently starts without target (`{}`)** per owner's rule that the available-Wi-Fi list belongs on the phone popup.
- **Whisplay `WiFi` app (`deploy/wifi_app.py` → `~/Whisplay/daemon/internal_apps/wifi_app.py`):**
  - **Owner's explicit UI rules:** device main list = `Back`, `Hotspot setup`, **registered (saved) networks only**. **NO available-Wi-Fi list on device ever.** `Hotspot setup` starts hotspot immediately and shows code on a **single-row screen** (long-press always stops hotspot and returns). Available networks list is **only on phone's hotspot popup**. Forget removes SSID from list immediately and deletes profile by UUID via `wifi.py forget`.
  - **Bug that bit us (fixed):** earlier `0.3.5` `refresh_async` spawned nonexistent `_refresh_avail` leaving `busy=True` forever and `if busy: return` sat before `Back` — caused "holding select does nothing" with cursor still movable. Fixed: `Back` before `busy`, `busy` released in `finally`, `avail` screen gone, `exit_gesture="quad_click"` (**4 rapid button clicks always return to desktop** at daemon level — works even if app code misbehaves).
  - Separate `Wi-Fi Setup` external desktop entry stashed in `~/.whisplay-daemon/app-removed-20261227-223158/` (reversible).

### Small remaining Shoebill product-polish items (not urgent)
- Tighten `birdnet` blanket `NOPASSWD: ALL` sudoers to only Wi-Fi/BLE helpers + poweroff/reboot (PRD SB-61 explicitly says BLE helper must not rely on broad sudo — add a narrow sudoers rule when deploying `shoebill-ble`).
- Disk purge policy for old clips/DB rows (SD card ~470 GB, only ~2% used, not urgent).
- TLS cert for `birds.shoes` expires **Mar 18, 2027**; Caddy loads static files `/etc/shoebill/tls/fullchain.pem` + `privkey.pem` issued via `crtr` DNS-01 — Caddy won't renew those files by itself; verify renewal automation before March.
- Optional UI button in Settings to start Wi-Fi setup from browser.

---

## 4. Birdcall — decisions, verified measurements and next steps

### Owner delegation and adopted decisions
- PRD (`Birdcall PRD satellite microphones for shoebill.md` at repo root, also committed on branch) is **advisory**; owner explicitly told agent to **own this part of the process** ("take the PRD under advisement and you are in a better position to own this part"). Owner wired the IM73D122 on 2026-12-29.
- Defaults A1–A9 adopted with these recorded choices (`birdcall/README.md` has full deviation log):
  - **Firmware:** C++ on ESP-IDF **pinned to `v6.1` commit `fff9895c`** (not 5.5.x). Rationale: already installed/working on aarch64 host, native `network_provisioning` generation, PDM RX API and `NO_SECURE_BOOT` RSA signing present. FW-2 allows newer IDF if re-verified; PDM stride quirk verified on hardware, bit order to verify once mic connected.
  - Clean project in `birdcall/`, not a BirdNETMic fork, not Rust firmware. Only filter/framing/gain settings borrowed (see `birdcall/THIRD_PARTY.md`).
  - Birdcall calls shoebill over TCP (`link.listen`, default port `8092`); shoebill scores. Two enabled sources max on Pi Zero (`detection.max_sources` default 2). One detection, multiple hearers. Streams whenever powered in v1 (code modular for future sleep). Shared secret HMAC proof on link + RSA-3072 signed firmware verified on OTA; audio not separately TLS-encrypted (home Wi-Fi trust). Built-in mic stays **on by default** when birdcalls added (zero change for single-mic installs). RSA key on `cooperator` (`~/.shoebill-keys/`), never on Pi.
  - UI Remove command and 10 s button hold both wipe birdcall to Fresh; Bluetooth radio off once linked.

### Frozen partition table and signing (`birdcall/README.md` §frozen layout)
| Partition | Offset | Size | End |
|---|---|---|---|
| `nvs` | `0x009000` | `0x006000` (24 KiB) | `0x00f000` |
| `otadata` | `0x00f000` | `0x002000` (8 KiB) | `0x011000` |
| `phy_init` | `0x011000` | `0x001000` (4 KiB) | `0x012000` |
| `ota_0` | `0x020000` | `0x3c0000` (3.75 MiB) | `0x3e0000` |
| `ota_1` | `0x3e0000` | `0x3c0000` (3.75 MiB) | `0x7a0000` |

Ends at `0x7a0000` (< `0x800000`, 384 KiB slack). Bring-up image is **200,704 bytes**. **Never change `birdcall/partitions.csv`.**

### Signing config (verified in IDF v6.1 source and boot/eFuse hardware)
`sdkconfig.defaults` pins:
- `CONFIG_SECURE_SIGNED_APPS_NO_SECURE_BOOT=y`, `CONFIG_SECURE_SIGNED_APPS_RSA_SCHEME=y`, `CONFIG_SECURE_SIGNED_ON_UPDATE_NO_SECURE_BOOT=y` (defaults `y` with NO_SECURE_BOOT).
- `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE=y`, `CONFIG_BOOTLOADER_APP_ANTI_ROLLBACK=n` (anti-rollback burns secure-version eFuses — must stay `n`).
- All eFuse-burning flags explicitly `n`: `SECURE_BOOT=n`, `SECURE_FLASH_ENC_ENABLED=n`, `SECURE_DISABLE_ROM_DL_MODE=n`, `SECURE_ENABLE_SECURE_ROM_DL_MODE=n`.
- Trust model: `esp_ota_end()` verifies new image's RSA-PSS signature block against the **running signed app's embedded public-key digest** (`secure_boot_num_blocks = 1` when `SECURE_SIGNED_ON_UPDATE_NO_SECURE_BOOT`) — **no eFuse key digest or key burning involved**. `esp_secure_boot_init_checks()` **aborts boot if running app is unsigned** — therefore **every image ever flashed (including USB first flash) must be signed**. `make birdcall` signs automatically via `sdkconfig.key` (`CONFIG_SECURE_BOOT_SIGNING_KEY` from `BIRDCALL_SIGN_KEY`, default `~/.shoebill-keys/birdcall-signing-rsa3072.pem`).

### Build and test commands (verified working on `cooperator`)
```sh
make birdcall-test       # all host tests pass (g++ -std=c++17 -O2 -fno-exceptions -fno-rtti -Wall -Wextra -Werror)
make birdcall            # signed birdcall/build/birdcall.bin
make birdcall-release    # signed bin + espsecure public-key verification + manifest.json in birdcall/dist/
cargo test --locked      # 96 pass — Rust and birdcall builds are fully independent
```
Flashing over USB from repo root (signed `ota_0` at `0x20000`, otadata `0xf000`, partition table `0x8000`, bootloader `0x2000` — `idf.py flash` uses `flasher_args` automatically):
```sh
export IDF_PATH="$HOME/esp/esp-idf" IDF_TOOLS_PATH="$HOME/.espressif" TMPDIR=/home/crtr/.cache/shoebill-bench/tmp
source "$IDF_PATH/export.sh" >/dev/null 2>&1
(cd birdcall && idf.py -p /dev/ttyACM0 flash)
```

### Protocol v1 (`birdcall/PROTOCOL.md` — single source of truth for link)
- Frame header 4 B (`type u8`, `flags u8` = 0, `len u16le`), max payload `8192` (larger = close TCP; unknown frame types within max framed by length and ignored). Pure codec in `birdcall/proto/link_proto.*` + self-contained SHA-256/HMAC in `birdcall/proto/sha256.*` (allocation-free, compiles with `-fno-exceptions -fno-rtti` on host and ESP-IDF).
- `device_id` = 6-byte base MAC. `HELLO` 56 B, `CHALLENGE` 50 B, `PROOF` 32 B. Proofs are HMAC-SHA-256 under 32-byte secret `K`:
  - `server_proof = HMAC(K, "shoebill" || 0x00 || nonce_c || nonce_s || device_id)`
  - `birdcall_proof = HMAC(K, "birdcall" || 0x00 || nonce_s || nonce_c || device_id)`
  - Test vectors in `PROTOCOL.md` §6 match Python `hmac` and C++ tests (`server = 0f2fe9df…b5c3`, `birdcall = e88fd600…85bb`). Rust side should use `ring::hmac` (already in shoebill `Cargo.toml`) and assert those same vectors.
- `READY`/`STATUS`/`COMMAND`/`RESULT` use TLV `[tag u8][len u16le][value]` (unknown tags skipped, unknown command opcodes answered `RESULT` `kResUnsupported=3` without disconnect). Gain passed as `gain_q8` (`u16le`, `24*256 = 6144` default) converted by exact integer shift to Q20 (`gain_q8 << 12`) in `birdcall/pcm_scale.h` (matches BirdNETMic `FixedAudio.h` non-HPF formula bit-for-bit, **no HPF and no NoiseShadow** — PRD FW-15). `STATUS` `battery_mv` uses `0xFFFF` = on power/no battery.
- `AUDIO`: `first_sample:u32le` + ≤1024 `int16le` samples; receiver uses modular `int32_t` delta (handles uint32 wrap every 24.86 h), marks ring gaps on positive jump, drops stale negative jumps, and marks a ring gap if `AUDIO` arrivals pause >200 ms during streaming. `PING`/`PONG` after 2 s silence, close TCP after 6 s without receiving bytes, backoff reconnect `1,2,4,8,16,30` s with ±10% jitter after first retry.
- OTA update over same TCP connection: `begin_update` (`size`, `sha256`, `version`) → **pause audio and disable I2S PDM channel/clocks before flash writes** (BirdNETMic v1.33 lesson), `RESULT` progress every 32 KiB with `next_offset`, shoebill keeps ≤64 KiB unacked, mismatched offset answered with `next_offset` resync, then verify running SHA-256 + `esp_ota_end` signature check → `esp_ota_set_boot_partition` → `RESULT` `ready_to_reboot` (4) → graceful TCP close up to 2 s before `esp_restart()`. Boot in `PENDING_VERIFY` must link (`READY` after proof) and send 10 s continuous audio to call `esp_ota_mark_app_valid_cancel_rollback()` within **3 minutes** or call `esp_ota_mark_app_invalid_rollback_and_reboot()` (PRD FW-43). Full details in `PROTOCOL.md` §4–5.

### Hardware measurements already recorded (M0 results)
- C5 chip rev **v1.2**, Base MAC `44:bd:8d:ac:92:24`, flash **8 MiB**, PSRAM heap pool **8,388,608 bytes** (8192K added by ESP-IDF), CPU **160,000,000 Hz** at boot.
- Signed bring-up `0.1.0` boots on frozen partition `ota_0` (`0x20000`), internal free heap ~341,035 bytes, on-chip HMAC + filter self-check **PASS**.
- **S7 (partial — proven):** `espefuse summary` **byte-for-byte identical** before and after flashing & booting signed `0.1.0`; `espsecure verify-signature` passes original (`rc=0`) with public key and **rejects 1-byte tampered image** (`rc=2`). Still to prove in S7 via link OTA: altered/unsigned OTA refused by `esp_ota_end` on device and eFuses still unchanged after OTA.
- **PDM on IDF v6.1:** raw PDM RX at 3.072 MHz (`I2S_PDM_RX_CLK_DEFAULT_CONFIG(3072000)`, `I2S_PDM_RX_SLOT_RAW_FMT_DEFAULT_CONFIG(I2S_DATA_BIT_WIDTH_16BIT, I2S_SLOT_MODE_MONO)`, `slot_mask = I2S_PDM_SLOT_LEFT`, `dma_desc_num = 8`, `dma_frame_num = 1024`, `clk = GPIO_NUM_7`, `din = GPIO_NUM_25`, `clk_inv = false`) compiles with identical macro names as 5.5. Measured **raw arrival `384,000` words/s** (exact 2× plain `192,000`) → **duplicated-word quirk still present on v6.1**, `WordRateDetector` latched `stride=2`, `q_ovf=0`. With the IM73D122 wired, ones density is **50.35%**, bit order is stable **MSB-first**, and the 10-minute S3 stream passed with zero DMA/ring/receiver loss.
- Host tests pass: filter test (`73.7 dB` SINAD @ -6 dBFS, `39.2 dB` @ -40 dBFS, 0 wrong bit-order cases, < -60 dB alias rejection), framer tests, `pcm_scale` exactness, link codec (1-byte fragmented TCP feeds, unaligned frame offsets — note always decode `int16le` via `decode_s16le_samples`, never cast unaligned `int16_t*`), SHA/HMAC vectors.

### Important Birdcall coding gotchas to preserve
- **Stride detection for IM73D122 must be by word arrival rate** (`WordRateDetector` in `PdmCapture.h`), **not** word-equality (`detectWordStride`): IM73D122's paired words need not match. Skip ~100 ms startup DMA backlog; never latch a stride from a window with DMA overruns. Keep byte (`hasByte`) and pair (`secondOfPair`) phase across odd/partial `i2s_channel_read` chunks via `WordFramer`. Expected plain word rate = `48000 * 4 = 192000` words/s (`stride 1` = 192k/s, `stride 2` = 384k/s). On stride change reset `framer.secondOfPair`, `pdmsw::init`, bit-order state.
- **Bit order:** default `lsbFirst = false` (MSB-first). Call `detectBitOrder` once stride confirmed (after ~4 chunks settle, then periodically e.g. every 32 chunks until decided — BirdNETMic only runs detector when `order_decided == 0`; on stride change reset `order_decided`). `detectBitOrder` never disturbs live decoder (tests verify no clicks) and must return `undecided` on pure idle noiseless pattern (keep current order and retry).
- **Memory placement (BirdNETMic C5 v1.34 lesson + IDF sdkconfig `SPIRAM_MALLOC_ALWAYSINTERNAL=16384`):** `malloc()` of buffers >16 KB goes to PSRAM! So allocate `pdmsw::Decimator` (~4.4 KB), read buffers and PCM decode scratch explicitly with **`heap_caps_malloc(..., MALLOC_CAP_INTERNAL | MALLOC_CAP_DMA or MALLOC_CAP_8BIT)`** (filter runs per word from internal RAM; DMA needs internal DMA-capable RAM). Allocate 5 s+ PCM ring (`48000 * 2 * 5 = 480,000` bytes or more, e.g. 6–8 s) explicitly with **`MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT`**. Check `esp_ptr_external_ram` / `heap_caps_get_free_size(MALLOC_CAP_INTERNAL)` when reporting free heap. `on_recv_q_ovf` callback signature in IDF v6.1 is `bool cb(i2s_chan_handle_t, i2s_event_data_t*, void*)` registered via singular **`i2s_channel_register_event_callback`** (not `_callbacks`); avoid `volatile++` (`-Werror=volatile` in C++ — use `__atomic_fetch_add`).
- **IDs/defines on C5:** `esp_ptr_external_ram` declared in `esp_memory_utils.h`. `MINIMAL_BUILD ON` requires every header's component listed in `main/CMakeLists.txt` `PRIV_REQUIRES` (`esp_driver_i2s`, `esp_driver_gpio`, `esp_psram`, `esp_app_format`, `esp_timer`, `esp_system`, `heap`, `nvs_flash`, `app_update`, `spi_flash`, plus `esp_wifi`, `esp_event`, `esp_netif`, `esp_pm`, `bt` when added). Add components to `PRIV_REQUIRES` as modules include their headers.
- **Button/LED pins:** Boot GPIO28 (strapping, read after startup; active level — check pull-up/board circuit empirically on hardware rather than assuming; PRD notes strapping pins: read button only after startup and leave LED GPIO27 default through reset). LED GPIO27 active-low. Battery ADC GPIO6 with enable GPIO26 (read only when checking battery, never enable random GPIOs blindly). Never print Wi-Fi password or secret in serial logs (FW-31).

### Ordered next steps

**Step 1 — DONE 2026-12-29: IM73D122 wired, stride/bit order and signed-firmware restore verified**
Wiring (also in `birdcall/README.md`): module pin 1 `3.3V`→`3V3`, pin 2 `GND`→`GND`, pin 3 `NC`→unconnected, pin 4 `L/R`→`GND` (left slot), pin 5 `CLOCK`→`D3` (GPIO7), pin 6 `DATA`→`D2` (GPIO25). Strapping note: GPIO7 and GPIO25 are strapping pins — if board fails to boot with module wired, power-cycle cleanly or reseat per PRD §14.

Physical wiring reference for owner (no breadboard needed): saved BirdNETMic's exact diagram of this green round Teyleten IM73D122 breakout at **`~/birdcall-wiring-reference.png`** on `cooperator` (original: `~/.cache/shoebill-bench/birdnetmic-ref/assets/connection-IM73D122.png`). Module has two 3-pin strips: `3.3V`/`GND`/`NC` on one strip (top-to-bottom) and `L/R`/`CLOCK`/`DATA` on the other. Easiest no-breadboard hookup: tiny jumper bridging module `L/R` straight to module `GND` on the module itself, then five wires XIAO↔module (`3V3`↔`3.3V`, `GND`↔`GND`, `D3`↔`CLOCK`, `D2`↔`DATA`, plus module-internal `L/R`↔`GND` = four wires between boards!). On XIAO with USB-C at top: left edge `VBUS` (1st), `GND` (2nd), `3V3` (3rd); right edge `D0` (1st), `D1` (2nd), `D2` (3rd), `D3` (4th) — always confirm by silk label. **Ignore the `HLK-PM01` 5V AC supply drawn in the illustration** — XIAO runs from normal USB-C (`3V3` comes from XIAO). If XIAO/module holes are bare without soldered headers, female Dupont wires won't make reliable contact (DATA reads 0%) — solder headers or wires before testing, and unplug USB-C while wiring.
Quick verification using bench probe (note: probe is **unsigned** and has `SECURE_SIGNED_APPS_NO_SECURE_BOOT` unset — flashes cleanly with hardware secure boot off; it uses the **same `partitions.csv`** copied at probe creation so partition table stays frozen):
```sh
export IDF_PATH="$HOME/esp/esp-idf" IDF_TOOLS_PATH="$HOME/.espressif" TMPDIR=/home/crtr/.cache/shoebill-bench/tmp
source "$IDF_PATH/export.sh" >/dev/null 2>&1
/home/crtr/.cache/shoebill-bench/run-probe.sh   # builds & flashes probe to /dev/ttyACM0
python3 - <<'PY'
import os, termios, select, time
fd = os.open("/dev/ttyACM0", os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)
a = termios.tcgetattr(fd); a[4] = termios.B115200; a[2] = termios.B115200
termios.tcsetattr(fd, termios.TCSANOW, a)
buf = b""; t0 = time.time()
while time.time() - t0 < 25:
    r, _, _ = select.select([fd], [], [], 0.4)
    if r:
        d = os.read(fd, 4096)
        if d: buf += d
os.close(fd)
print(buf.decode(errors="replace"))
PY
# Afterwards restore signed repo firmware back onto board:
(cd /home/crtr/prj/shoebill/birdcall && idf.py -p /dev/ttyACM0 flash)
```
Good signal signature: `stride=2` (~384k raw words/s), `ones_pct` near **~50%** varying slightly with sound (not 0% or 100%), `order` latches `LSB` or `MSB` (never flapping), `mean_abs`/`peak16` respond to taps or speech near mic, `q_ovf=0`.

**Step 2 — DONE 2026-12-29: S3 capture firmware and 10-minute / 1 kHz gates passed on branch `birdcall/m0-s3-capture`**

Final code adds `main/capture/`, `main/bench/`, separate development/release configs and build directories, `tools/s3_receiver.py` and `tools/s3_analyze.py`. Full measurements are in `birdcall/README.md` → **S3 hardware results**; recordings/logs are outside git in `~/.cache/shoebill-bench/logs/`. Final release has no bench symbols/command strings. The original implementation procedure below remains as a record; do not rerun it as a pending task.
Implement clean `capture` module (pure module separation from link/power per FW-61: `capture_start`, `capture_stop`, stats getters for overruns, dropped samples, measured filter CPU share via `esp_timer_get_time()` delta around `pdmsw::process` vs wall chunk time → answers PRD agent Q5 with real hardware CPU % instead of emulator's 10–15%!). Configure Wi-Fi credentials for bench streaming via **development-only USB serial command** (PRD M2 explicitly allows a dev-only USB serial provisioning path **compiled out of release builds** via `#ifndef CONFIG_BIRDCALL_RELEASE` / build flag — make sure release build excludes it; never log Wi-Fi password, FW-31). Stream 10 minutes over Wi-Fi to a desktop listener on `cooperator` (or Pi TCP test receiver on bench port, not production link): S3 pass = **0 DMA overruns over 10 min**, 1 kHz tone shows one clean peak in FFT on receiver, no clicks by ear / spectral glitch check (play a 1 kHz test tone WAV from phone/speaker near mic if available). Record S3 measurements in `birdcall/README.md` or `docs/HANDOFF.md`.

**Step 3 — NEXT: S1 and S2 on production Pi (ONLY with owner present and watching)**
- **Do not run while owner is at dinner.** Rollback pre-written:
  - Baseline state (verified 2026-12-28): `/usr/sbin/rfkill` exists (also `/sbin/rfkill`), `hci0` **Soft blocked: yes**, `bluetooth.service` active/enabled, `bluetoothctl show` `Powered: no` (`PowerState: off-blocked`). Pi Wi-Fi `Internet Tube` `.136` connected, ethernet `.128` plugged.
  - Note `/api/status` requires sign-in (no plaintext owner passphrase in repo) → measure capture continuity without password via `arecord` process continuity (`pgrep -x arecord` PIDs — restart resets PID!), journal warnings/errors (`journalctl -u shoebill`), and read-only SQLite query of `events` table in `/var/lib/shoebill/shoebill.db` for any drop/gap events (`file:...?mode=ro`). If owner provides session cookie for S1, read `dropped_chunks` from `/api/status` too.
  - **S1:** `sudo /usr/sbin/rfkill unblock bluetooth` && `bluetoothctl power on` → run 60 s BLE scan (`bluetoothctl --timeout 60 scan on` or `btmgmt find -l` LE-only) while shoebill listens. Monitor gateway ping RTT from Pi, `arecord` PID unchanged, `dmesg` for `brcmf`/`hci` errors, `free -m` (keep ≥60 MiB `MemAvailable` — PRD S2 pass criterion). **Rollback immediately after test:** `bluetoothctl power off` && `sudo /usr/sbin/rfkill block bluetooth` and verify back to `Soft blocked: yes` / `Powered: no`.
  - **S2:** run a small BLE GATT connect/probe prototype helper (Python `bleak`? Check what's installed first — `python3 -c "import bleak"` on Pi, or `btmgmt`/`dbus-send`/`gdbus`/`busctl` — **ask owner before installing packages on Pi** per PRD §14!). Record peak RSS of helper while worker scoring, `MemAvailable` ≥ 60 MiB, no OOM kills, zero dropped chunks.

**Step 4 — Remaining S7 & S6 on hardware (before M4 release)**
- S7: test link OTA with (a) valid signed newer image accepted, (b) unsigned image and altered image refused by `esp_ota_end` without rebooting into them, (c) `espefuse summary` still byte-identical after updates. Also read Espressif Secure Boot guide + advisory **AR2026-006** links in PRD §11 (web fetch via SearXNG `https://sch.rtr.dev/search` or curl) and confirm documented rationale for RSA over ECDSA on C5 — we already observed Kconfig `SECURE_SIGNED_APPS_RSA_SCHEME` allows v6.1 RSA NO_SECURE_BOOT and `check_signature_on_update_check` requires initial signed app.
- S6: update to good signed image links & plays ≥10 s → stays; update to image built **never to link** reverts within 3 min → UI/log reports rollback; power cut mid-transfer leaves old image running (test carefully on bench birdcall with bench power, never bricking partition table — we have USB recovery path via `idf.py flash`).

**Step 5 — Milestones after M0 (branches + PRs/branch pushes to both remotes)**
- **M1 (Shoebill sources, no birdcall hardware needed):** `src/capture.rs` multi-source tasks (75 s ring per source = 7.2 MB each, own status/level/last-audio, command-source stall watchdog 10 s kill+restart SB-11 — current Pi `arecord` single source also benefits), `src/pipeline.rs` round-robin fair chunk scoring across sources with one Python worker unchanged, per-source falling-behind & `dropped_chunks` (status per-source counts + total), `src/rules.rs` cross-source merge SB-23 (same bird within one chunk length → extra hearer with its confidence, no second row/clip; first source owns clip; clip filename uniqueness SB-25) with unit tests; `src/db.rs` `shoebill.db` `sources` table + detection↔source link table keyed by `insert_detection` rowid + `source` columns on `rejections`/`events` via existing add-column-if-missing pattern + `sources.removed` soft-delete keeping old detection names + delete links on detection delete; `/api/sources` routes behind sign-in, `screens.rs` response structs (`cargo test` regenerates TS → commit TS), UI `Settings → Microphones` sub-page (immediate actions, source toggle Off frees `arecord`, sources `!` badge on any enabled source unheard >60 s), `/api/status.sources` added while `status.capture` keeps source 1 shape (SB-40), `shoebill sources` CLI and per-source `check`. S5: hour run of 2 command sources (`capture.command` test sources SB-5) with `dropped_chunks = 0` (measure on Pi on a staged test build with backups + rollback binary ready; PRD S5 gate: last_score_ms × sources < 80% of chunk length — currently 4.18 s/chunk → 2 sources ~8.4 s/30 s budget OK; 3 sources exceed limit). Never touch Python worker (`shoebill selftest` parity `0.9120, 0.9316, 0.8857` unchanged). Build & deploy Pi only via staged backups (document in `docs/HANDOFF.md`) and keep both git remotes synced.

### Key constraints summary for Shoebill M1+ Pi deploys
- Pi production service currently healthy. Before swapping binary: backup `/usr/local/bin/shoebill` + `/etc/shoebill/shoebill.toml` to `/var/backups/shoebill-before-<ver>-<ts>/` and replace binary **then immediately restart `shoebill`** (HANDOFF lesson: delayed restart once caused readiness timeout/rollback). Watch `arecord` running, `worker ready` log, `birds.shoes` 200, zero journal errors. Native build on `cooperator` (`aarch64`, `cargo build --release --locked` after `cd web && npm run build` when UI changed; if version in `Cargo.toml` bumped run `cargo update -p shoebill` first or `--locked` refuses and leaves old binary).
