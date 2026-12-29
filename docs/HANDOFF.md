# Handoff: moving the shoebill device from BirdNET-Pi to this build

## Birdcall satellite microphones — M0 progress log (in progress, branch `birdcall/m0-scaffold`)

Owner direction (2026-12-28): take `"Birdcall PRD satellite microphones for shoebill.md"` as advisory and agent owns execution and technical choices within project safety rules (**no eFuses without explicit owner sign-off, signing key never in repo or on a shoebill Pi, worker and parity `0.9120, 0.9316, 0.8857` untouched, `birds.db` layout untouched, production Pi network/Bluetooth changes only with rollback and owner watching**).

**Bench hardware on `cooperator`:** XIAO ESP32-C5 attached to `cooperator` at `/dev/ttyACM0` (by-id `/dev/serial/by-id/usb-Espressif_USB_JTAG_serial_debug_unit_44:BD:8D:AC:92:24-if00`, Base MAC `44:bd:8d:ac:92:24`, USB `303a:1001`). Chip rev **v1.2**, flash **8 MiB** confirmed (`esptool flash_id`), PSRAM **8,388,608 bytes** confirmed in heap pool. (There is also a separate `303a:4012` `ESP-KVM` HID gadget on USB — never target it; always use `/dev/ttyACM0` / the `44:BD:8D:AC:92:24` by-id path.)

**Decisions taken:**
- **ESP-IDF pinned to `v6.1` commit `fff9895c`** (`~/esp/esp-idf`, already installed with aarch64 RISC-V 15.2 tools) rather than 5.5.x — owner's go-ahead to own PRD choices. PDM driver behaviour verified on 6.1 (see measured below); fallback to 5.5 only if a v6.1 hardware blocker appears.
- **Owner RSA-3072 signing key** generated on `cooperator` outside repo at `~/.shoebill-keys/birdcall-signing-rsa3072.pem` (`0700` dir, `0600` key; `.pub.pem` beside it; `*.pem` gitignored). Never on a shoebill Pi. Uses `SECURE_SIGNED_APPS_NO_SECURE_BOOT` + `SECURE_SIGNED_APPS_RSA_SCHEME` + `SECURE_SIGNED_ON_UPDATE_NO_SECURE_BOOT` (verified in IDF v6.1 source: `esp_ota_end` → `ota_verify_partition` → `esp_image_verify` checks RSA-PSS against running app's embedded public-key digest, `secure_boot_num_blocks=1`, not eFuse digests). `BOOTLOADER_APP_ROLLBACK_ENABLE=y` and `BOOTLOADER_APP_ANTI_ROLLBACK=n` (software rollback, no eFuse secure version).

**Verified so far on `cooperator` and C5 hardware:**
1. **Toolchain build (M0 bullet):** blank `hello_world` for `esp32c5` built with IDF v6.1 on aarch64 (`rc=0`); full `birdcall` signed `esp32c5` project built via `make birdcall` (`rc=0`). Gotcha learned: `MINIMAL_BUILD ON` skips Kconfig of components absent from `PRIV_REQUIRES` — must list `esp_psram` and `esp_driver_gpio`/`esp_app_format` explicitly in `main/CMakeLists.txt`.
2. **Host tests:** `make birdcall-test` passes all suites (`-Wall -Wextra -Werror -fno-exceptions -fno-rtti`): BirdNETMic PDM filter desktop test (73.7 dB SINAD @ -6 dBFS, 39.2 dB @ -40 dBFS, bit-order detector 0 wrong cases), `PdmCapture.h` `WordFramer`/`WordRateDetector` tests, exact BirdNETMic Q20 non-HPF PCM gain match, and `birdcall/proto/` frame/TLV codec + self-contained SHA-256/HMAC passing FIPS, RFC 4231 and Python `hmac` proof vectors. `PROTOCOL.md` v1 wire spec and `THIRD_PARTY.md` written.
3. **Signed firmware build & release:** `make birdcall-release` outputs `birdcall/dist/birdcall-0.1.0.bin` (**200,704 bytes** vs 3.75 MiB slots — ~19× slot headroom) and verified `manifest.json`; public-key `espsecure verify-signature` passes on original (`rc=0`) and **rejects a 1-byte tampered copy** (`rc=2`).
4. **On-hardware boot & eFuse safety (part of S7 proven):** flashed signed bring-up `0.1.0` via `idf.py flash` onto `/dev/ttyACM0`; booted cleanly at **160 MHz**, partition `ota_0` at `0x20000` (`0x3c0000`), PSRAM pool **8,192K**, on-chip self-check (HMAC vector + PDM filter) **PASS**. Full `espefuse summary` **byte-for-byte identical** before and after flash + boot (`SECURE_BOOT_EN=False`, `SPI_BOOT_CRYPT_CNT=Disable`, `KEY_PURPOSE_*=USER` all untouched). Frozen partition layout recorded in `birdcall/README.md`.
5. **PDM capture probe on IDF v6.1 (bench diagnostic, since reflashed back to repo `0.1.0`):** raw PDM RX at 3.072 MHz, 16-bit raw left slot (`I2S_PDM_SLOT_LEFT`, `dma_desc_num=8`, `dma_frame_num=1024`, GPIO7 clk / GPIO25 din) runs cleanly on v6.1. Measured raw word rate **384,000 words/s** (exact 2× plain rate) → **duplicated-word quirk still present on v6.1**, `WordRateDetector` latched `stride=2` cleanly, **0 queue overruns (`q_ovf=0`)**. However `ones_pct = 0.00%` and PCM `mean_abs = 0` continuously → **data pin GPIO25 reads all zeros: IM73D122 microphone module is not connected to the board (or DATA/power/L-R wiring missing)**, so bit-order and S3 clean-tone test require wiring the module first (pin map in `birdcall/README.md`).

**Pi notes for Birdcall S1/S2 (not started — need owner watching):**
- Pi currently healthy: Wi-Fi `Internet Tube` `.136` connected (`shoebill-Internet_Tube` active), `birds.shoes` 200, also ethernet `.128` plugged in. Built-in `WiFi` app and hotspot popup scan list fixed and working (owner confirmed flow works).
- Pi Bluetooth adapter present (`B8:27:EB:8E:F0:CD`), `bluetooth.service` active/enabled, currently **Powered: no / PowerState: off-blocked** (rfkill soft-blocked; note `rfkill` binary is in `/usr/sbin/rfkill`, outside non-root PATH). S1 (unblock + 60 s BLE scan while listening, watching `dropped_chunks`/Wi-Fi/`dmesg` `brcmf` errors, rollback `bluetoothctl power off` + `rfkill block bluetooth`) and S2 (memory budget) to run with owner watching.
- Repo `/tmp` on `cooperator` is an 8 GB tmpfs that another process filled to ~98% (`vice-housekeeping-venv314` 6.8 GB — not ours, do not delete). `Makefile` `birdcall` target now keeps compiler `TMPDIR` inside `birdcall/build/.tmp` on `/` (785 GB free). BirdNETMic reference clone kept in `~/.cache/shoebill-bench/birdnetmic-ref` (exact `v2.08` commit `702a18de47cd2599dd0c2ff7cd3bb33a847ddd0b`).

---

## Live device — `0.3.7` (deployed 2026-12-28, 17:44 PST over ethernet)

**Deployed binary: `shoebill 0.3.7`** (sha256 `df01b605c47be914c3169e06f37ae448e756bb31460d9dd481b111ab8f074562`). Self-contained paths from `0.3.6` unchanged (all `/var/lib/shoebill`). Rollback backup (0.3.6 binary and previous `wifi_app.py`): `/var/backups/shoebill-before-037-20261228-174448/`.

- **Whisplay built-in `WiFi` screen model (final, per owner): NO available-Wi-Fi list on the device.** Exactly three screens:
  1. Main list = `Back`, `Hotspot setup`, and **registered (saved) client networks only**. Saved network actions: `Back` / `Join` (stored key via helper `connect UUID`, pre-selected when not active) / `Forget` (`forget UUID`, never pre-selected, removes SSID from the in-memory list immediately).
  2. Saved-network actions list (`Back` / `Join` / `Forget`).
  3. **`Hotspot setup` starts the hotspot immediately** (`POST /api/setup/start` with `{}`, no target lock from device) and shows `Code: <8 digits>` on a **single-row screen** (`title` = code, `meta` = `Hold select to stop hotspot`). Because it has one row, short clicks keep selection on it and **long-press always stops hotspot via `/api/setup/stop` and returns to main list**.
  - **The available Wi-Fi list is ONLY on the phone's captive-portal popup**: started with no target, portal `init()` sees `ssid: null` from `/api/setup/target` and calls `loadNetworks()` (shows nearby scan list automatically). Portal `s-pass` also states plainly what joining a network does (if it joins, hotspot turns off and device connects to that Wi-Fi; if it fails, it returns to `shoebill`). The server-side target lock (`Session.target`) remains supported if started via `/api/setup/start` with `{"ssid": ...}`.
- **Root cause of "holding long-press did nothing on Back" (`0.3.5`) fixed and structurally prevented:** `0.3.5` `refresh_async()` spawned nonexistent `self._refresh_avail` (real method was `_load_available`) on daemon `tick`, setting `busy=True` then dying in `AttributeError` so `busy` stayed `True` forever; `if busy: return` sat before `Back` (short clicks still moved the cursor). Now:
  - `avail` screen and `_refresh_avail`/`_load_available` no longer exist.
  - **`Back` is checked strictly before `if busy: return`.**
  - `_refresh_saved` releases `busy` inside **`finally`** so no exception can stick `busy`.
  - **`exit_gesture="quad_click"`** on `whisplay-wifi` (`builtin_app()`): 4 rapid button clicks trigger `_request_exit` at daemon level (releases internal app focus straight back to desktop), never touching app code.
- **Verified on device over ethernet:** `cargo test` 96 pass; local structural tests passed (forced `_collect_saved` exception still clears `busy`; Back works even with `busy=True`; 20 short clicks on hotspot screen keep index 0 and long-press stops hotspot). Daemon restarted and `app.launch` on `whisplay-wifi` held **26 s** (past 20 s `tick` refresh interval) with **zero `AttributeError`**, exited to desktop cleanly; `app.list` reports `exit_gesture: quad_click`.
- **Current Wi-Fi state right now:** `Internet Tube` is **not registered** on the Pi (the owner's earlier physical `Forget` test deleted it, and the broken `Available Wi-Fi` screen then prevented re-adding it before reboot). So Pi booted on ethernet only (`eth0` `192.168.254.128`, `wlan0` disconnected, hotspot off). Ready for the real hand test from zero saved Wi-Fi via the screen.
- **Hotspot popup network list (`wifi.py` `hotspot` + `scan`, deployed after `0.3.7` without binary rebuild):** why only one or two SSIDs showed on the popup — in AP mode the kernel `cfg80211` BSS cache expires non-home-channel networks after **~15 s**, and `brcmfmac` AP mode only refreshes beacons it hears passively (so strong channel-5 `Internet Tube` bled into channel 6 and stayed, while others vanished; in-AP firmware rescans cause `brcmf_escan_timeout`). Fix:
  - In `hotspot()` before switching the radio to AP (still in STA mode), run one real `nmcli device wifi rescan ifname wlan0`, wait 4 s, save parsed unique results to `/run/shoebill-wifi-scan.json` (`SCAN_SNAPSHOT`, tmpfs, `0644`).
  - `scan()` merges that snapshot with current `nmcli ... device wifi list --rescan no` results (dedup by SSID, keep stronger signal, exclude own `shoebill` SSID and hidden). Instant (~0.2 s), zero in-AP firmware scans, never expires during setup.
  - `stop()` and non-hotspot `join()` clear the snapshot file.
  - Verified on device over ethernet: `hotspot` start took 7.9 s; portal `/api/setup/scan` returned 4 networks (`Internet Tube`, `motofoxx`, `NTGRBH_E0C250F7F189`, `HiSmart-01-ca2c4fac0943`) immediately **and still all 4 after 35 s** (merged live signal updates on top). Clean `/api/setup/stop` removed both nft table and snapshot.

## Live device — self-contained paths on `0.3.6` (cut over 2026-12-28, 16:35 PST / 2026-12-29 00:35 UTC)

**Shoebill now runs with ZERO runtime dependency on BirdNET-Pi paths.** Binary is unchanged: `shoebill 0.3.6`, sha256 `f8d9e856d67bce5bc325858d4a57fc4176df6ded600be36646e559d23806c302` (backup copy in `/var/backups/shoebill-before-selfcontained-20261229-003514/shoebill`). `birdnet` has passwordless sudo. Pi reachable on Wi-Fi `192.168.254.136` only (ethernet unplugged); Caddy still terminates HTTPS for `https://birds.shoes` (HTTP 200) and proxies to `127.0.0.1:8090`.

### Config paths (all four moved under `/var/lib/shoebill`)

`/etc/shoebill/shoebill.toml` is `birdnet:birdnet` mode `600`. Edited via `sudo -u birdnet /usr/local/bin/shoebill set --config /etc/shoebill/shoebill.toml ...` (never run `shoebill set` as root — it writes `0600` owned by root and the service then cannot read it). `Config::save` also wrote the explicit default `trusted_proxy = false` (no behaviour change). `worker.xnnpack = false`, `worker.threads = 0`, `clips.format = "mp3"` are unchanged.

| Setting | Before | Now |
|---|---|---|
| `paths.data_dir` | `/var/lib/shoebill` | `/var/lib/shoebill` (unchanged; holds `shoebill.db` and `shoebill_worker.py`) |
| `paths.birds_db` | `/home/birdnet/BirdNET-Pi/scripts/birds.db` | `/var/lib/shoebill/birds.db` (`birdnet:birdnet` `664`, WAL, copied via SQLite online backup after clean stop: `integrity_check=ok`, 46 rows) |
| `paths.clips_dir` | `/home/birdnet/BirdSongs/Extracted` | `/var/lib/shoebill/clips` (`By_Date` copied with `cp -a`) |
| `paths.model_dir` | `/home/birdnet/BirdNET-Pi/model` | `/var/lib/shoebill/model` (full model folder; the pre-existing broken `labels_flickr.txt` symlink in the source was removed from the copy) |
| `worker.python` | `/home/birdnet/BirdNET-Pi/birdnet/bin/python3` | `/var/lib/shoebill/venv/bin/python3` (system Python 3.13.5 venv, offline wheels `numpy==2.5.5` + `tflite_runtime==2.17.1`, owned `birdnet:birdnet`) |

Reference parity recording is also independent at `/var/lib/shoebill/testdata/Pica pica_30s.wav`.

### BirdNET-Pi folders removed from live paths and stashed (done 2026-12-28, 16:59 PST)

Rather than leaving the old folders in place for a soak, they were **moved off their live paths into a root-only stash on the same filesystem** (instant atomic rename, zero file copying, and Shoebill's `shoebill`/`arecord`/worker PIDs all stayed running — **zero capture interruption**):

- Stash location (mode `0700` root): **`/var/backups/birdnet-pi-retired-20261228-165902/`**, containing `BirdNET-Pi/`, `BirdSongs/`, `phpsysinfo/`, `etc-birdnet/`, `home-hidden/.gotty` and `etc-avahi-http.service`. Contents are complete and unmodified.
- Before moving, verified **all 46 DB rows' audio clips exist in `/var/lib/shoebill/clips`** using the server's exact path rule (`By_Date/<date>/<names::safe(com)>/<File_Name>` where `names::safe` strips `'` and replaces spaces with `_`, see `src/names.rs:54`).
- `birdnet`'s `/home/birdnet/.bashrc` (previously a symlink into `BirdNET-Pi/templates/bashrc`) was materialized as a regular `birdnet:birdnet` `0644` file. The broken `~/.gotty` symlink was moved into the stash.
- `/etc/avahi/services/http.service` (Bonjour advertisement label `BirdNET-Pi %h`) was moved into the stash and `avahi-daemon` restarted: `shoebill.local` still resolves to `192.168.254.136` from LAN and Pi.
- `/var/lib/shoebill/wheels/` now holds `tflite_runtime-2.17.1-*.whl` alongside the installed `/var/lib/shoebill/venv`, so rebuilding the venv never needs BirdNET-Pi files either.
- Verified afterwards: **zero symlinks anywhere in `/home/birdnet`, `/etc`, `/var/lib/shoebill` point to retired BirdNET paths**; zero open fds / mapped `.so` files in `shoebill` or worker reference them; `https://birds.shoes/` is 200; zero new journal warnings/errors.
- **What this means:** `/home/birdnet/BirdNET-Pi`, `/home/birdnet/BirdSongs`, `/home/birdnet/phpsysinfo` and `/etc/birdnet` **no longer exist at those paths** — any leftover script or check expecting BirdNET-Pi in its old home will now fail cleanly rather than finding stale files. If ever needed, restore a folder instantly with `sudo mv /var/backups/birdnet-pi-retired-20261228-165902/<folder> /home/birdnet/` (or `/etc/birdnet` for `etc-birdnet`). Note `deploy/import-birdnet` (`/etc/birdnet/birdnet.conf` default path) is a one-time legacy migration tool and is expected not to find `/etc/birdnet` now.

- **Parity gate (run while service was stopped):** `Pica pica` scores `0.9120, 0.9316, 0.8857` (`parity: PASS`), `XNNPACK: off`, `peak memory: 171.6 MB`, `time per 15 s of audio: 4.18 s`, model loaded in 0.36 s.
- **Cutover downtime:** stop issued 16:35:33.47 PST → `arecord` + `shoebill 0.3.6 (listening)` at 16:35:51.09 PST (**17.6 s** downtime to listening) → `worker ready (tflite_runtime 2.17.1 (no XNNPACK))` at 16:35:53.05 PST (**19.6 s** to worker ready).
- **Zero BirdNET-Pi open files:** `/proc/<shoebill>/fd` shows only `/var/lib/shoebill/birds.db*` and `shoebill.db*`; worker cmdline is `/var/lib/shoebill/venv/bin/python3 ... --model-dir /var/lib/shoebill/model`; worker open model fds and all loaded Python extension `.so` files come from `/var/lib/shoebill/venv/lib/python3.13/site-packages/...` and `/var/lib/shoebill/model/...`. Note `shoebill` spawns `worker.python` directly without sourcing venv activation scripts, so `VIRTUAL_ENV` is **not** set in worker env — venv selection is proven by `pyvenv.cfg` next to `venv/bin/python3` and the `site-packages` `.so` paths in `/proc/<worker>/maps`.
- **RAM (steady state):** ~97 MiB free / ~143 MiB available of 415 MiB; worker RSS ~86–118 MB while scoring, shoebill RSS ~15 MB.

### Legacy BirdNET-Pi prune (done 2026-12-28 16:38 PST)

All removed files/symlinks were preserved with `cp -a --parents` under `/var/backups/shoebill-before-selfcontained-20261229-003514/legacy/` (plus `manifest.txt` and `symlinks-before.txt`). OS packages were **not** removed (`dpkg` untouched).

- `php8.4-fpm` disabled and stopped (`inactive` / `disabled`; socket no longer active). `phpsessionclean.timer` and PHP packages left installed.
- The 10 BirdNET-Pi unit symlinks (`birdnet_analysis`, `birdnet_recording`, `birdnet_log`, `birdnet_stats`, `chart_viewer`, `custom_recording`, `spectrogram_viewer`, `web_terminal`, `livestream`, `home-birdnet-BirdSongs-StreamData.mount`) were **symlinks in `/lib/systemd/system/`** (same dir as `/usr/lib/systemd/system/`) into `~/BirdNET-Pi/templates/`, not `/etc/systemd/system/`. All removed after verifying `inactive`/`disabled`; `systemctl list-unit-files` now lists none of them. `/etc/init.d/icecast2` and its `rc*.d` links moved to backup (`icecast2` was already `inactive`/`disabled`).
- `avahi-alias@shoebill.local.service` disabled and removed, plus `/etc/systemd/system/multi-user.target.wants/avahi-alias@shoebill.local.service` and the template symlink `/lib/systemd/system/avahi-alias@.service` (its `ExecStart` ran `avahi-publish -a -R %I $(hostname -I | cut -d' ' -f1)` and was pinning `shoebill.local` to `10.99.99.1`). After `systemctl restart avahi-daemon`, `shoebill.local` resolves to `192.168.254.136` from both the Pi and LAN (`cooperator`). No NetworkManager / Wi-Fi settings were touched.
- `/etc/caddy/Caddyfile`: legacy `http:// { ... }` block (basicauth + BirdNET PHP/stream reverse proxies) replaced with `http:// { redir https://birds.shoes{uri} 307 }`. `http://birds.shoes` and `https://birds.shoes` blocks are byte-identical. Verified `caddy validate` clean, `systemctl reload caddy`, `https://birds.shoes/` = 200, arbitrary Host on `http://192.168.254.136/` = `307` with `Location: https://birds.shoes/` and **no `WWW-Authenticate`**.
- `deploy/rollback.sh` in the repo now **refuses to run** (exit 1) so it can never hand capture back to BirdNET-Pi. Do not run `stage2-takeover.sh` or `stage3-port80.sh` either — stages 1–3 are historical.

### What still remains on disk — DO NOT DELETE YET (pending owner-confirmed soak)

- `/home/birdnet/BirdNET-Pi/` — entire folder, including original `scripts/birds.db` (+ `-wal`/`-shm` if recreated), `birdnet/` old venv, `model/`, `templates/`. Leave originals untouched during the soak pass as the ultimate safety net. (Note: after cutover, `/home/birdnet/BirdNET-Pi/scripts/birds.db` no longer receives new rows.)
- `/home/birdnet/BirdSongs/` — `Extracted/By_Date` original clips, `StreamData/`, and PHP `.php`/image symlinks in `Extracted/` (the `.php` symlinks and `favicon.ico` inside `Extracted/` point into `~/BirdNET-Pi`, unused by Shoebill now).
- `/etc/birdnet/` (`birdnet.conf`), `/home/birdnet/phpsysinfo`, `/etc/avahi/services/http.service` (still advertises `_http._tcp` service name `BirdNET-Pi %h` on port 80; left in place intentionally, backed up at `$BK/avahi-http.service`), PHP OS packages, and root's `/tmp` copies if any.
- Baseline note: `birds.db` had 46 detections (latest 2026-12-25) before cutover and 46 after; Shoebill has been capturing and scoring continuously with zero worker/chunk warnings.

### Exact rollback from `/var/backups/shoebill-before-selfcontained-20261229-003514/` (`$BK`)

**A. Roll back only the self-contained paths (back to BirdNET-Pi DB/venv/model/clips in place):**
1. Check whether Shoebill wrote new rows after cutover: `sudo sqlite3 /var/lib/shoebill/birds.db 'SELECT COUNT(*) FROM detections'` (or python3 `sqlite3`) vs the old DB's count. If new rows/clips exist, copy them back first — rolling back the path reverts the DB view to the old file (cutover had 46 == 46).
2. `sudo systemctl stop shoebill` and confirm `pgrep -x shoebill` and `pgrep -f '[s]hoebill_worker.py'` are empty.
3. `sudo cp -a "$BK/shoebill.toml" /etc/shoebill/shoebill.toml && sudo chown birdnet:birdnet /etc/shoebill/shoebill.toml && sudo chmod 600 /etc/shoebill/shoebill.toml` (verify `stat -c '%U:%G %a'` = `birdnet:birdnet 600`). Originals at `~/BirdNET-Pi` and `~/BirdSongs` were never modified, so the old paths are already there.
4. `sudo systemctl start shoebill`, confirm `worker ready` in journal and `curl -s -o /dev/null -w '%{http_code}' https://birds.shoes/` = 200.

**B. Roll back the legacy prune too (only if needed; never restart `birdnet_recording`/`birdnet_analysis` while Shoebill captures):**
1. Restore preserved unit symlinks and icecast2 init/rc files: `sudo cp -a "$BK/legacy/lib/systemd/system/"* /lib/systemd/system/`, `sudo cp -a "$BK/legacy/etc/init.d/icecast2" /etc/init.d/icecast2` (ensure `0755`), `sudo cp -a "$BK/legacy/etc/rc0.d/"* /etc/rc0.d/` (and `rc1.d`–`rc6.d` from `$BK/legacy/etc/`).
2. `avahi-alias@shoebill.local.service` (`/etc/systemd/system/` and `multi-user.target.wants/` symlinks) and `php8.4-fpm.service` `.wants` symlink were removed by `systemctl disable` (exact targets in `$BK/legacy/symlinks-before.txt`); recreate with `sudo ln -s /home/birdnet/BirdNET-Pi/templates/avahi-alias@.service /etc/systemd/system/avahi-alias@shoebill.local.service` (if wanted) or simply `sudo systemctl enable --now php8.4-fpm` if restoring PHP.
3. Restore Caddy: `sudo cp -a "$BK/Caddyfile" /etc/caddy/Caddyfile && sudo caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile && sudo systemctl reload caddy`.
4. `sudo systemctl daemon-reload`.

**Binary-only rollback (unrelated to paths):** `/usr/local/bin/shoebill` is unchanged (`0.3.6`); earlier binary backups are listed in the sections below.

## Live device — `0.3.6` (deployed 2026-12-28, 00:16 PST / 16:16 UTC)

**Already deployed: 0.3.6, full mode. This is the production system.** Captures and scores (`arecord` running, Wi-Fi on `Internet Tube` `.136`, `birds.shoes` HTTPS 200). Binary sha256 `f8d9e856d67bce5bc325858d4a57fc4176df6ded600be36646e559d23806c302`. Rollback backup (0.3.5 binary): `/var/backups/shoebill-before-036-20261228-161644/`.

- **Fix: native browser Basic-auth modal over the HTML sign-in page (`0.3.6`).** Shoebill's `auth` middleware (`src/web.rs`) used to send `401` with `WWW-Authenticate: Basic realm="shoebill"`, and `startApp()` polled `/api/status` on load and every 5 s while signed out — so browsers popped their native Basic login modal repeatedly on top of `<Signin />`. Now:
  - `auth` returns plain `401` with **no `WWW-Authenticate` header** (regression-tested on all protected routes, plus wrong Basic credentials return 401 without it). Scripts sending `Authorization: Basic ...` still work (`bearer()` unchanged; Basic never mints a session cookie).
  - `web/src/lib/state.svelte.ts`: `refreshStatus()` and its 5 s timer skip when `app.signedOut`, and `startFresh()` only fetches status after a valid session.
  - `web` rebuilt (`npm run build` type-check + bundle clean), binary rebuilt and deployed over Wi-Fi without radio changes; verified `https://birds.shoes/` is `200` `cache-control: no-cache` serving `assets/index-BVzvJQOQ.js` and `/api/status`, `/api/day`, `/api/events` all return `401` with no `WWW-Authenticate`.
  - Note: Caddy's legacy `http://` wildcard block on port 80 still has BirdNET-Pi's old `basicauth` (`birdnet` user) for requests with hosts other than `birds.shoes` (e.g. `http://192.168.254.136/`). Opening `http://birds.shoes` or `https://birds.shoes` goes straight to Shoebill without that fallback login.

## Live device — `0.3.5` and one-button WiFi flow (deployed 2026-12-28, 00:13 PST / 16:13 UTC)

**0.3.5 was the production build from 16:13 UTC to 16:16 UTC.** Captures and scores (`arecord` + worker running, `birds.shoes` HTTPS 200). Binary sha256 `252cd83e5de1eaeaf036424120ff1d36c6d436c1c24ece138b6aae41e63a255a`. Rollback backup (0.3.4 binary and previous WiFi app): `/var/backups/shoebill-before-035-20261228-161255/`.

On top of 0.3.4 (everything in the 0.3.4 section below still applies to hotspot plumbing and `wifi.py`):
- **Join race fixed earlier in `be2a703`:** `wifi.py join` creates candidate profiles with `autoconnect=no` and enables autoconnect only after verifying an IP. Proven 4.0 s join with zero `new-activation` restarts.
- **Target-locked hotspot setup (`src/setup.rs`, `web/setup/`):** `POST /api/setup/start` accepts optional `{"ssid": "...", "protected": true|false}`. When a target SSID is set, `Session.target` locks setup to it: `GET /api/setup/target` (on the portal router) tells the page the target, the page opens **directly on that network's password field** (no scan list, no back link; retry returns to the same password box), and `POST /api/setup/join` on the portal **returns `403` for any other SSID**. Starting while already active updates the target if given. `status_api` also reports `target_ssid`. Without a target, the page shows the network scan list as before.
- **Built-in `WiFi` screen model (`deploy/wifi_app.py`, installed at `~/Whisplay/daemon/internal_apps/wifi_app.py`):**
  - Main list = `Back`, `Hotspot setup`, then **registered (saved) networks only** (saved profiles from NetworkManager, enriched with scan signal/IP; saved networks not currently in range still appear with `Saved · not in range` so they can be joined or forgotten). Non-saved scan results never appear on the main list.
  - Saved network → `Back` / `Join` (pre-selected when not active; uses stored password via helper `connect UUID`) / `Forget`. Already-connected saved network → `Back` / `Forget` (Back pre-selected).
  - **Forget removes the SSID from the in-memory list immediately**, before the helper call, and keeps it off on the refresh (`skip_ssids`), so the SSID visibly leaves the list.
  - **`Hotspot setup`** opens an `Available Wi-Fi` screen (`Back`, `Not listed?`, then a fresh scan of nearby SSIDs excluding our own `shoebill` hotspot). Picking an available network starts hotspot with `{"ssid", "protected"}` (locked target); `Not listed?` starts hotspot without a target (phone picks from scan list — for hidden SSIDs). Hotspot screen shows `Code: <8 digits>` and `Wi-Fi pw for: <target>` in the status box; its `Stop hotspot` row stops it and returns to main list.
  - `cargo test`: 96 pass. Deployed while Pi was reachable over Wi-Fi only (ethernet unplugged) with no radio switch; unit checks and live `app.launch`/`app.exit.request` passed. Target-locked flow on a real phone from the screen is next to verify.

## Live device — Wi-Fi setup fixes deployed 2026-12-27, 21:35 PST (`0.3.4`)

**0.3.4 was the production build from 2026-12-27 21:35 PST until 0.3.5.** (Captures and scores normally; `birds.shoes` HTTPS 200, Caddy unchanged in production role.)

- **Rollback for 0.3.4:** `/var/backups/shoebill-before-034-20261227-211442/` holds the previous 0.3.3 binary, old `wifi.py` helper, wrapper, Caddyfile, screen app and config. Restore binary to `/usr/local/bin/shoebill` and `systemctl restart shoebill` to revert just the app.
- **Hotspot setup now works without Caddy and without touching a live AP.** Two earlier configurations failed association for real clients: bare `key-mgmt=wpa-psk` without `proto` gave `wpa_supplicant` `key_mgmt=NONE` (WPA1/open), and `proto=rsn` with default PMF gave `key_mgmt=WPA-PSK WPA-PSK-SHA256 SAE` + `ieee80211w=3` where clients timed out associating on this `brcmfmac` chip. The working profile uses `proto=rsn`, `pairwise/group=ccmp` **and `pmf=disable`**: NM 1.52 then sends `key_mgmt=WPA-PSK WPA-PSK-SHA256` (no SAE) and `ieee80211w=0`. Password is the 8-digit code on the screen, no spaces.
- **Portal plumbing lives in the helper and `src/setup.rs`, not Caddy or hand-placed files.** `/etc/caddy/Caddyfile` is back to the clean production config (no portal block; Caddy is not involved on the hotspot). `deploy/wifi.py` (`/usr/local/lib/shoebill-wifi.py`) writes `/etc/NetworkManager/dnsmasq-shared.d/shoebill-captive.conf` (`address=/#/10.99.99.1`, read only by NM's shared-mode dnsmasq) and maintains an isolated nftables table `inet shoebill-setup` redirecting TCP port 80 arriving on `wlan0` to the portal on `10.99.99.1:8091` (only bound on that address). Every Host header reaches the page, so iOS and Android probes never fall into legacy `basicauth`. `wifi.py` removes that nft table on `stop` and at the start of `join`.
- **Radio safety rules in `wifi.py`:**
  - An `flock` (`/run/shoebill-wifi.lock`) serializes `hotspot`/`join`/`stop` so two helper processes never transition NetworkManager at once.
  - Never modify or bounce a live hotspot profile; bring client Wi-Fi down once, build profile fresh, bring it up once.
  - `scan` uses `nmcli device wifi list --rescan no` (cached list, ~0.6 s, no `brcmf_escan_timeout` firmware stalls).
  - `stop()` brings down Wi-Fi connections, explicitly brings up the highest-priority **client-mode** registered profile (`registered_clients` excludes AP-mode profiles), and returns the address. Manual `connection down` blocks NM autoconnect on that connection, so `stop` must `up` it explicitly.
  - `join()` creates the candidate client profile with **`connection.autoconnect=no`** and brings it up **once** after the hotspot is fully down (plus a 2 s AP→STA firmware settle). It only flips `connection.autoconnect=yes` after an IP is verified. Previously the profile had `autoconnect=yes`, so NM's autoconnect started joining the moment the hotspot dropped and our explicit `nmcli connection up` 1.5 s later **canceled its 4-way handshake** (`reason 'new-activation'`) and restarted it. With the race removed, joining `Internet Tube` through the real portal `/api/setup/join` path (from zero saved Wi-Fi after boot) completes in **~4.0 s** with zero `new-activation` restarts and `/api/setup/done` reporting `joined:true`.
  - Failed `join` deletes only the failed new profile and brings the hotspot back with the **same** code and the nft redirect restored.
- **`src/setup.rs` state is explicit and in-memory** (`hotspot` / `joining` / `failed` / `joined` / `ended`), never read from `recent_events`. `end()` is idempotent, serialized with `join` on one radio mutex, and awaits teardown in its own spawned task so a disconnecting caller cannot abort it. `/api/setup/done` exists on **both** the main router and the portal router, with `Access-Control-Allow-Origin: *` and `Cache-Control: no-store`. `web/setup/setup.js` polls both relative `/api/setup/done` (on the hotspot) and `https://birds.shoes/api/setup/done` (once the phone reaches home Wi-Fi). Page calls `loadNetworks()` on load (previously never called, list started blank).
- **Screen app** (`deploy/whisplay-wifi-setup.py` → `~/.whisplay-daemon/app/shoebill-wifi-setup.py`, mode 0755 `birdnet:birdnet`): long-press exit, focus revocation and `SIGTERM` now call `POST /api/setup/stop` and show `Turning the hotspot off…` until teardown returns (up to 45 s), so the hotspot and server session do not outlive the screen. Shows `Joining your Wi-Fi…` while a join attempt is in flight; tolerates up to 4 failed status polls before leaving; if another app holds the screen it asks the daemon (`app.exit.request`) for it to leave.
- **Verified on 0.3.4 (no phone used yet):**
  - `cargo test`: 95 pass.
  - Independent Wi-Fi client (`cooperator` `brcmfmac` `wlan0`, plain `key-mgmt=wpa-psk` profile, default client PMF) joined `shoebill` in ~7 s and got DHCP `10.99.99.120`. Portal `GET /` returned 200 HTML for `captive.apple.com` and arbitrary hosts; `/generate_204` with `Host: www.google.com` returned `303` to `http://10.99.99.1/`; `/api/setup/scan` returned networks in 0.66 s with zero new `brcmf_escan_timeout`; `/api/setup/done` returned JSON.
  - Join to a nonexistent SSID failed cleanly in ~14 s and brought the hotspot back in ~18 s total with the **same code** and `/api/setup/done` `state:"failed", retry:true`; client rejoined with the same code in 5.6 s.
  - Whisplay daemon `app.launch` (`shoebill-wifi-setup`) acquired the screen and started hotspot in 6.2 s; `app.exit.request` (same callback as long-press) stopped hotspot and returned `wlan0` to `Internet Tube` (`.136`), with server `active:false` and foreground released.
- **Not yet verified on 0.3.4:** a physical button long-press (tested via daemon `app.exit.request`, same `on_exit_request` callback) and **an iOS phone joining with the screen's code, the captive sheet popping up by itself, picking Internet Tube and completing the handoff**. Radio has worked cleanly in all tests since 21:27 PST without a reboot.

### Built-in Whisplay `WiFi` page replaced (2026-12-27, 22:35 PST)

The regular **`WiFi`** item on the Whisplay desktop (`whisplay-wifi`) is now **our one-button Wi-Fi app** (`deploy/wifi_app.py` → `/home/birdnet/Whisplay/daemon/internal_apps/wifi_app.py`, owner `birdnet:birdnet`, mode 0664). It replaces `WifiInternalApp` in place: `manager.py` and `whisplay_daemon.py` are unmodified. It only ever renders `kind: "list"` views (short click = next row, long press = select) and never enters the password keyboard:

- Main list: `Back`, `Hotspot setup`, then nearby networks (active first, then signal; our own `shoebill` SSID is hidden). Never scans in AP mode (`--rescan` is never forced while hotspot is up).
- Saved network → **Join** (uses stored password via helper `connect UUID`, never asks again; pre-selected) or **Forget** (deletes profile by UUID via helper `forget UUID`; never pre-selected). Already-connected network offers `Back` / `Forget`.
- Open network → **Join** directly with empty password.
- New protected network → **Join with phone**: starts the hotspot via `/api/setup/start` and shows `Code: <8 digits>` on the native WiFi page; hotspot screen's `Stop hotspot` row (or a single long press on it) stops it via `/api/setup/stop` and refreshes the list. If a hotspot session is already running when WiFi opens, it opens straight to the code screen.
- `wifi.py` gained `connect UUID` (join an existing client profile using stored key) and `forget UUID` (delete client profile by UUID); both reject non-Wi-Fi and AP-mode profiles and run under `flock`. `join()` only restores the hotspot on failure when a hotspot was already running (`was_hotspot`); otherwise it calls `stop()`.
- **Separate `Wi-Fi Setup` desktop entry stashed** (moved to `~/.whisplay-daemon/app-removed-20261227-223158/`) so there is one WiFi item on the menu. To restore it, move `shoebill-wifi-setup.py` and `.json` back into `~/.whisplay-daemon/app/` and restart `whisplay-daemon`.
- **Revert to vendor `wifi_app.py`:** copy `/var/backups/shoebill-wifiapp-20261227-223158/wifi_app.py.vendor-orig` back to `~/Whisplay/daemon/internal_apps/wifi_app.py` (or `git checkout -- daemon/internal_apps/wifi_app.py` in `~/Whisplay`) and `sudo systemctl restart whisplay-daemon`.
- **Verified on device:** unit checks on `WifiInternalApp` with stubbed server/helper (all row sets, default selections, never `keyboard` view, connect/forget helper calls, hotspot code and stop flow); real un-stubbed `activate()` + scan populated `Internet Tube` as connected and released `busy`; helper `connect`/`forget` refused ethernet UUIDs and `connect` on already-connected `Internet Tube` returned OK without bouncing; daemon restarted cleanly and `app.launch` → `app.exit.request` on `whisplay-wifi` entered/left foreground with zero `AttributeError`.
- **Not yet verified:** walking these screens by hand on the physical button and the `Forget` → zero-Wi-Fi → re-add via hotspot sequence. Also note `birdnet` has passwordless sudo on this Pi (`(ALL) NOPASSWD: ALL` in sudoers); the helper calls explicitly use `sudo -n` with its own allow-list path.

## Live device — 2026-12-25, 03:40 PST (superseded by 0.3.3 and 0.3.4 above; kept as record)

**0.3.2, full mode was the production build as of 2026-12-25.** GitHub `IMUR/shoebill` `main` is the source of truth and holds exactly the deployed code; the staging branches were merged into it by fast-forward and deleted. **Live test, 2026-12-25 05:15:** four minutes of test audio produced 22 saved detections of 16 species, every one with its recording; 15 of the 16 photographs were fetched by the device on first sight of the bird; two non-local species (Swinhoe's White-eye at 0.978, Tropical Mockingbird) were heard and correctly not saved; zero dropped chunks, zero restarts, 1 h 47 m uptime. The original migration plan below describes the Dec 17 starting point, **not** the current installation. Do not rerun stages 1–3 on this device.

- `https://birds.shoes` → Caddy → Shoebill on `127.0.0.1:8090`. HTTP for that hostname redirects to HTTPS. Caddy sets `Secure` on the session cookie. Keep Caddy running: native TLS is off. The old generic HTTP site remains as a fallback. Do not use the original stage 3 script: it would stop HTTPS.
- Shoebill owns capture and scoring; XNNPACK is off. Keep the revised `deploy/shoebill.service`: ordering it after Whisplay warmup caused systemd to drop the start job at boot. The corrected unit passed a reboot with 0.2.0 and was left unchanged since. Before the 0.3.2 upgrade: 374 chunks, zero drops, no service restarts.
- Built natively on `crtr` (aarch64, glibc 2.41, same as Pi): `cd web && npm ci && npm run build`, then `cargo build --release --locked` from the repo root. After a version bump, run `cargo update -p shoebill` first or `--locked` refuses to build and the old binary stays in `target/release`. `dist/shoebill-aarch64-0.3.2` and `/usr/local/bin/shoebill` both SHA-256 `ca0adbfb13bff99e5f8b244071833bd14c791f3dbc8fc338b5ca587417d4264f`. The original `~/shoebill-deploy` bundle is older.
- 77 Rust tests passed. On the real device after the upgrade: all eight detections retained, clip playback over HTTPS, both species photographed from the device's own cache, and the bird card measured at 390 and 1280 px. Listening resumed in 10.2 s; after warm-up 3.39 s per 15 s chunk, worker peak 200.9 MB, 114 MiB available, 36 MiB swap. Still check a fresh bird detection, the recipient's phone/network, longer operation and certificate renewal through Caddy.
- **0.3.2 changes only the bird card** (`web/src/views/collection/BirdCard.svelte`, plus `Card` now accepts a `class`). The photograph sits in a square: 112 px on a phone beside the names, then three equal buttons (Favorite, Ignore, Seen); 320 px in a left rail on a desktop at the existing 860 px breakpoint, with the names and the two cards to its right at 12 px gaps, the pair centred. Seen always reads "Seen", exposes `aria-pressed`, and when on has an amber border and text on a dark amber ground. Unignore takes Ignore's slot so the row keeps its shape. The silhouette sits in the square when there is no photo.
- **Photographs (0.3.1, UI plan task 9).** `src/photos.rs`: `GET /api/birds/photo?sci=` serves the saved picture, `&credit=1` the saved credit, `202` when a lookup was started and `204` when there is none yet; the `photo` event on `/api/events` announces a saved picture. Lookups use `curl` to Wikipedia and Commons only, one at a time, 6 s budget, 1 MB cap, 15-minute back-off after a miss. A photo is accepted when it has a licence; a missing author is shown as "Wikimedia Commons". Nothing in the capture or scoring path changed.
- **Binary rollback only:** the Pi's root-only `/var/backups/shoebill-before-032-20261225-033333-az2l2dq8/` holds 0.3.1 (executable, unit, config, Caddyfile, verified SQLite snapshots); `/var/backups/shoebill-before-031-20261225-015941-yne9msoq/` holds 0.3.0; `/var/backups/shoebill-before-030-20261224-233407-9a0nxcjo/` holds 0.2.0. Install the wanted `shoebill` over `/usr/local/bin/shoebill` (0755) and restart `shoebill` to revert the app. Leave live databases and `/var/lib/shoebill/photos` in place; both are additive. Do not use `deploy/rollback.sh` for a UI rollback: it hands capture back to BirdNET-Pi.
- **Upgrade scripts:** restart the service immediately after replacing the binary. The 0.3.1 attempt rolled back on its own because the script did not, and the readiness wait timed out against the still-running old version.

## 1. Summary

**Status (2026-12-25): done, and this is the production system.** All three stages below were carried out on the device, in order, and verified. Shoebill owns capture, scoring, storage, the API, the UI and HTTPS; BirdNET-Pi's recording, analysis, livestream, Icecast, PHP and sox are stopped. Sections 5 to 8 are kept as the record of how each step was done and what it measured: **they are not a to-do list, and must not be rerun on this device.** Section 2 says what is verified where. What remains is in "Decisions waiting for Fella".

**Goal.** Replace the BirdNET-Pi installation on shoebill (Raspberry Pi Zero 2 W, PiSugar Whisplay, Raspberry Pi OS Trixie arm64) with this build: one Rust server that owns capture, decisions, storage, the API and the new UI, plus a small Python worker that only scores audio.

**What is kept from BirdNET-Pi:** its Python environment (`~/BirdNET-Pi/birdnet`), its model folder (`~/BirdNET-Pi/model`), its database file and clip folder (used in place, same formats), and `ffmpeg`, `arecord`, `curl`.

**What is replaced:** `birdnet_recording`, `birdnet_analysis`, `livestream`, Icecast, Caddy, PHP-FPM, the PHP pages, sox spectrograms, `birdnet.conf` and the three species list files.

**How.** In stages, each reversible, each with a check:

| Stage | What changes on the device | Risk |
|---|---|---|
| 1. Frontend only | shoebill runs beside BirdNET-Pi on port 8090 and reads its database. Nothing of BirdNET-Pi's is touched. | Low. Can be done right away. |
| 2. Takeover | BirdNET-Pi's recording and analysis stop; shoebill captures and scores. Old UI still on port 80. | Medium. This is where the unverified parts run for the first time. |
| 3. Port 80 | Caddy and PHP-FPM stop; shoebill serves on port 80. | Low once stage 2 is stable. |

`deploy/rollback.sh` used to return from stage 2 or 3 to the state before stage 2; it is now disabled and refuses to run (see the top Live section).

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
| Unit tests | 20 pass (`cargo test`): rules, ring buffer, rate halving filter, config, import, databases, HTTPS redirect targets. |
| aarch64 binary | Cross-compiled, static (musl), 5.8 MB with HTTPS. Run in web-only mode on `crtr` (Debian trixie aarch64); see section 4. |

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
- **The map picker.** Settings has place name, coordinates and "Use current location". Browsers only share a location with HTTPS pages, so the button appears only there; section 8 sets HTTPS up.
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
| `shoebill-aarch64-0.2.0` | 0.2.0 (adds HTTPS, section 8) | `97cf4adfa5fe8c62c8f23ce6b8f3593ab505f0a03e965db0e9ee60a4b4276ec6` | Yes, web-only on `crtr`, over HTTPS with a self-signed certificate: `check`, login, API, redirect, using 16 MB |
| `shoebill-aarch64-0.1.1` | 0.1.1 (adds `selftest`, the XNNPACK check, worker peak memory) | `81a1209a41c7b262d79459a406c7344d8c5edfff44bcbdd879b1f7eebb4f3c93` | Yes, web-only on `crtr`: `version`, `check`, API and UI |
| `shoebill-aarch64` | 0.1.0, commit `7b14b1f` | `778e747406f94664616a96231e84e583444dc9b3ba963c31fc458e8aa0d51e4e` | Yes, web-only on `crtr`: `version`, `check`, API, UI and a clip, using 15 MB |

None has been run in full mode on aarch64. `measure-worker.sh` and stage 2's parity gate need 0.1.1 or later; HTTPS needs 0.2.0. To move an installed device to a newer binary: `sudo install -m 0755 shoebill-aarch64-0.2.0 /usr/local/bin/shoebill && sudo systemctl restart shoebill`; the config file carries over.

## 5. Stage 1: frontend only (done 2026-12-17)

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

## 6. Stage 2: shoebill takes over capture and scoring (done 2026-12-17)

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

## 7. Stage 3: retire the old web server (done 2026-12-17; superseded by Caddy, see the live section)

```sh
sudo ./stage3-port80.sh
```

Stops and disables Caddy and PHP-FPM and moves shoebill to port 80. Check `http://shoebill.local/`. Undo with `rollback.sh`.

After that, at leisure: enable-at-boot is already set for shoebill by stage 1; reboot once and confirm it comes back listening (BirdNET-Pi's recording and analysis were never enabled at boot on this device, so this is the first time listening survives a reboot). Uninstalling Caddy, PHP, Icecast and the BirdNET-Pi services is optional and not scripted. **Do not delete `~/BirdNET-Pi/birdnet` or `~/BirdNET-Pi/model`**: the worker runs from them.

## 8. HTTPS on `birds.shoes` (done 2026-12-24; superseded by Caddy, see the live section)

**Why.** Browsers only offer "Use current location" to HTTPS pages, and HTTPS keeps the login off the network in clear text. The domain `birds.shoes` is dedicated to this device and is used bare, with no prefix.

**Shape.** The public DNS name points at the Pi's private address. Nothing is exposed to the internet and no port is forwarded: the name only resolves to something reachable from inside the LAN. The certificate is a normal Let's Encrypt one, proven through a DNS record (DNS-01), so the Pi never has to be reachable from outside. shoebill serves HTTPS itself on port 443 and turns its plain-HTTP port into a redirect.

**Steps.**

1. **Pin the address.** Reserve `192.168.254.136` for the Pi in the router's DHCP settings.
2. **DNS.** Replace the apex `A` record of `birds.shoes` (currently GoDaddy's "Parked") with `192.168.254.136`. The existing `www` CNAME to `@` can stay.
3. **Certificate.** On `crtr`, where the GoDaddy token already lives, obtain a certificate for `birds.shoes` (and `www.birds.shoes` if wanted) with an ACME client using the DNS-01 challenge. **Do not copy the token to the Pi**; it has account-wide DNS scope. The token expires 2026-12-21: the first certificate is good for 90 days regardless, but automatic renewal needs the rotated token, so rotate before relying on it.
4. **Install on the Pi.** Copy the full chain and the private key to `/etc/shoebill/tls/fullchain.pem` and `/etc/shoebill/tls/privkey.pem`, owned by `birdnet`, key mode 0600. Make the renewal on `crtr` repeat this copy. shoebill notices changed files within about a minute and reloads them; no restart.
5. **Turn it on.**

   ```sh
   sudo -u birdnet shoebill set server.https_listen=0.0.0.0:443 \
     server.tls_cert=/etc/shoebill/tls/fullchain.pem server.tls_key=/etc/shoebill/tls/privkey.pem \
     server.public_url=https://birds.shoes
   sudo -u birdnet shoebill check        # https lines: certificate loads, expiry, covers birds.shoes, port free
   sudo systemctl restart shoebill
   ```

**Check.**

- `journalctl -u shoebill` shows `HTTPS on 0.0.0.0:443 (https://birds.shoes)` and `plain HTTP on … now redirects to HTTPS`.
- From a machine on the LAN: `curl -sI https://birds.shoes/` answers `401` with no certificate complaint; `curl -sI http://192.168.254.136:8090/` answers `307` with `location: https://birds.shoes/`.
- In a browser at `https://birds.shoes`: no warning; Settings shows **Use current location** and it fills in the coordinates; the Live tab still connects (in web-only mode it says it is unavailable, as before).

**Things that can go wrong.**

- **The name does not resolve on the LAN.** Some routers and DNS filters drop public names that point at private addresses ("DNS rebinding protection"). Allow `birds.shoes` in that setting, or add a local DNS entry.
- **Port 443 is taken.** BirdNET-Pi's Caddyfile only declares `http://`, so 443 should be free; `shoebill check` and `ss -ltn` say for sure.
- **HTTPS fails to start** (bad files, port taken): shoebill logs `HTTPS is off: …`, adds a line to Activity, and keeps serving plain HTTP without redirecting. It never refuses to start over this.
- **Visiting by IP address** now lands on `https://birds.shoes`. To keep plain HTTP serving the UI as well, `shoebill set server.redirect_http=false`.

**What is public.** The DNS record (a private address, useless from outside) and, through certificate transparency logs, the fact that a certificate for `birds.shoes` exists.

**Verified here:** with a self-signed certificate for `birds.shoes` on x86: login, the `Secure` session cookie, the API, the UI, live audio over `wss`, the redirect, reload after replacing the files, and in headless Chrome the location button filling in coordinates (certificate errors ignored, location mocked). **Not verified:** a real Let's Encrypt certificate, Safari, and anything on the Pi.

**Undo:** `sudo -u birdnet shoebill set server.https_listen=` and restart; put the DNS record back if wanted.

## 9. Behaviour that differs from BirdNET-Pi

- **The include list is gone.** "Only these birds" has no equivalent; imported include entries become favorites. Exclude → ignored, whitelist → added, with the same precedence (ignored wins).
- **Nothing is scored until the location list has loaded.** BirdNET-Pi treats an empty list as "keep everything".
- **Clips** are mono, and are cut from memory around the detection, so they can reach past a 15 s boundary. Default length 6 s as before.
- **No recordings are written to the SD card** on their way to the model.
- **Not written any more:** `BirdDB.txt`, the per-recording `.json` files in `StreamData`, `IdentifiedSoFar.txt`, PNG spectrograms.
- **Rejected hits are stored** (30 days) with the reason.
- **Settings apply without restarts**, including chunk length.
- **Week number:** unchanged by default. See "Week numbers" in ARCHITECTURE.md for the `birdnet48` option and why it exists.

## 10. Decisions waiting for the owner

1. Whether favorites should be the only notification trigger (it is the default: notifications off, "only for my favorites" on).
2. `location.week_scale`: stay with BirdNET-Pi's behaviour, or switch to the 48-week mapping (fewer birds expected in December: roughly 150 instead of 246 at this location).
3. Whether to keep mp3 clips (needs ffmpeg per detection) or move to wav (larger, written directly).
4. What to build next from the "not built" list. The map picker, disk purge and the LCD are the ones the earlier design discussion touched.

## 11. Layout of this repository

```
src/            the server: main (CLI), config, app (shared state, ring buffer), capture, worker (link),
                pipeline, rules, db, clips, notify, import, check, tls (HTTPS), web (API + UI serving)
worker/         shoebill_worker.py, the Python scoring worker (embedded into the binary at build)
web/            the Svelte UI; `npm run build` writes web/dist, which the binary embeds
deploy/         shoebill.service, stage1/2/3 scripts, measure-worker.sh, rollback.sh, common.sh
dev/demo.sh     run on a desktop from the snapshot
docs/           this file and ARCHITECTURE.md
```
