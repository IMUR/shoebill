# Birdcall link protocol (version 1)

This document is the single source of truth for the TCP link between a birdcall and shoebill. Both sides must follow it byte for byte. Where the PRD said "starting design", this file is the concrete v1 wire format.

- **Transport:** one TCP connection per birdcall, started by the birdcall to shoebill's `link.listen` address (default `0.0.0.0:8092`, reachable on shoebill's LAN/hotspot address — never proxied by Caddy). Audio is 48,000 Hz signed 16-bit little-endian mono. TLS/audio encryption is out of scope in v1 (PRD non-goal); possession of the 32-byte pairing secret is proven with HMAC-SHA-256 and never sent on the wire.
- **Protocol version:** `1` (`u16` little-endian). Increment `kProtocolVersion` only if `HELLO`, `CHALLENGE`, or `PROOF` bytes or proof math change incompatibly.
- **Byte order:** all multi-byte integers are little-endian unless stated. Strings are UTF-8 without a trailing NUL unless stated.
- **Max sizes:** frame payload `len` must be `<= 8192` (`kMaxPayload`). A frame length above 8192 is a protocol error: the receiver closes TCP immediately without trying to resynchronise. Frame types unknown to a receiver and within `kMaxPayload` are ignored cleanly (readers skip by `len`), so additive features never break old peers.
- **Allocation:** both sides may decode using fixed buffers. `FrameDecoder` holds at most one max frame; callers must drain `next()` until `kNeedMore` before each `feed()` of new socket bytes.

## 1. Frame header

Every frame starts with a 4-byte header, then `len` payload bytes:

| Offset | Size | Type | Meaning |
|---|---|---|---|
| 0 | 1 | `u8` | `type` (frame type below) |
| 1 | 1 | `u8` | `flags` (0 for all v1 frames; senders set 0, receivers ignore) |
| 2 | 2 | `u16le` | `len` — number of payload bytes (0 allowed for PING/PONG) |

Frame types:

| Value | Name | Sent by |
|---|---|---|
| 1 | `HELLO` | birdcall |
| 2 | `CHALLENGE` | shoebill |
| 3 | `PROOF` | birdcall |
| 4 | `READY` | shoebill |
| 5 | `AUDIO` | birdcall |
| 6 | `STATUS` | birdcall |
| 7 | `COMMAND` | shoebill |
| 8 | `DATA` | shoebill |
| 9 | `RESULT` | birdcall |
| 10 | `PING` | either |
| 11 | `PONG` | either |

## 2. Connection, proof and settings

All strings in proofs are exact ASCII without quotes or NUL except the single `0x00` separator byte after the role word. `device_id` is the 6-byte base MAC in raw binary order (e.g. `44 bd 8d ac 92 24`).

### Fixed-size handshake payloads

**`HELLO` (56 bytes):**
| Offset | Size | Field |
|---|---|---|
| 0 | 2 | `ver` (`u16le`, sender's protocol version = `1`) |
| 2 | 6 | `device_id` (6-byte base MAC) |
| 8 | 32 | `fw_version` — UTF-8 semver NUL-padded to 32 bytes (max 31 non-NUL bytes) |
| 40 | 16 | `nonce_c` — birdcall random bytes |

**`CHALLENGE` (50 bytes):**
| Offset | Size | Field |
|---|---|---|
| 0 | 2 | `ver` (`u16le`, protocol version selected by shoebill = `1`) |
| 2 | 16 | `nonce_s` — shoebill random bytes |
| 18 | 32 | `server_proof` |

**`PROOF` (32 bytes):** `birdcall_proof` (32 bytes).

### Proof formulas

`K` is the 32-byte pairing secret. Both proofs are `HMAC-SHA256` under key `K`:

- `server_proof = HMAC_SHA256(K, "shoebill" || 0x00 || nonce_c || nonce_s || device_id)`
- `birdcall_proof = HMAC_SHA256(K, "birdcall" || 0x00 || nonce_s || nonce_c || device_id)`

Compare with constant-time equality. Sequence:

1. Birdcall connects and sends `HELLO` within 5 s or shoebill closes socket.
2. Shoebill looks up `device_id` in `shoebill.db` sources. Unknown or removed birdcall: close TCP (no `CHALLENGE`; log one deduplicated event per address/device per minute, never log the secret).
3. Shoebill checks its version matches `ver == 1` (v1 peers refuse mismatched version by closing cleanly); generates `nonce_s`, computes `server_proof`, sends `CHALLENGE`.
4. Birdcall verifies `server_proof` (constant-time) within 5 s. Failure: close TCP without sending `PROOF`, do not retry faster than normal backoff. Shoebill must also verify birdcall's proof and close on failure without sending `READY`.
5. Birdcall sends `PROOF`. Shoebill verifies `birdcall_proof`. On success shoebill sends `READY`. A new proven connection from a device replaces any old connection for that device (old socket closed).
6. No `AUDIO` may be sent before `READY`; shoebill ignores or drops audio before `READY`.

### Extensible TLV messages (`READY`, `STATUS`, `COMMAND`, `RESULT`)

Payload is a sequence of records: `[tag:u8][len:u16le][value:len bytes]` (3-byte TLV header, little-endian length). Receivers **must** ignore unknown tags and malformed trailing/truncated TLV records must be rejected without reading past `len`. Tags are scoped per message type below.

#### `READY` (shoebill → birdcall)
| Tag | Field | Value encoding |
|---|---|---|
| 1 | `name` | UTF-8 birdcall display name (0–32 bytes) |
| 2 | `gain_q8` | `u16le` — digital gain in Q8.8 (`gain = gain_q8 / 256`). Default `6144` = 24.0 |

`READY` applies saved settings immediately and acknowledges pairing is complete (birdcall turns BLE off permanently until Removed).

#### `STATUS` (birdcall → shoebill)
Sent on connect after `READY`, then **at least every 5 seconds** (independent of audio flowing so a stalled mic still reports health):

| Tag | Field | Value encoding |
|---|---|---|
| 1 | `rssi_dbm` | `int8` Wi-Fi RSSI in dBm (two's complement byte) |
| 2 | `uptime_s` | `u32le` seconds since boot |
| 3 | `free_heap` | `u32le` free internal heap bytes (`MALLOC_CAP_INTERNAL`) |
| 4 | `overruns` | `u32le` DMA overrun count since boot |
| 5 | `dropped_samples` | `u32le` PCM samples lost to ring overflow since boot |
| 6 | `fw_version` | UTF-8 semver (1–32 bytes) |
| 7 | `reset_reason` | `u8` raw ESP-IDF `esp_reset_reason_t` value from last reset |
| 8 | `battery_mv` | `u16le` battery millivolts, or `0xFFFF` = on power / no battery attached |

`battery_mv` values above `65000` other than `0xFFFF` are ignored as invalid. Shoebill computes "Strong / OK / Weak" from `rssi_dbm` (`>= -60` Strong, `-75..-61` OK, `< -75` Weak — display thresholds, plain words on UI).

#### `COMMAND` (shoebill → birdcall)

Tag `1` is always present (`u8` opcode); optional parameter tags follow:

| Opcode | Name | Parameters | Behaviour |
|---|---|---|---|
| 1 | `find` | tag 2 `duration_s` (`u8`, default 10 if 0) | Blink LED rapidly for `duration_s` seconds; does not interrupt streaming |
| 2 | `set_name` | tag 3 `name` (UTF-8 ≤ 32) | Save name to NVS and acknowledge |
| 3 | `set_gain` | tag 4 `gain_q8` (`u16le`, valid `256..=16384` = 1×..64×) | Apply and save gain to NVS; clamp reject outside range |
| 4 | `restart` | none | Save NVS, reply `RESULT` `ok`, flush TCP then restart after 500 ms |
| 5 | `forget` | none | Reply `RESULT` `ok`, flush TCP, erase birdcall NVS namespace (Wi-Fi ssid/psk, secret, shoebill addresses, name, gain), close link and restart into Fresh. Shoebill marks source removed (kept for past detections' names) |
| 6 | `begin_update` | tag 5 `size` (`u32le` image bytes), tag 6 `sha256` (32 raw bytes), tag 7 `version` (UTF-8 ≤ 32) | Begin signed OTA flow below |

Unknown `cmd` opcode: reply `RESULT` with `status = kResUnsupported (3)`, echoing the unknown `cmd` byte, and **keep the connection open** (LK-15).

#### `RESULT` (birdcall → shoebill)
| Tag | Field | Value encoding |
|---|---|---|
| 1 | `cmd` | `u8` command opcode this answers (or last update command for progress) |
| 2 | `status` | `u8` below |
| 3 | `next_offset` | `u32le` next expected DATA byte offset during update (0 otherwise) |
| 4 | `progress_permille` | `u16le` 0..1000 update progress (`0` outside update) |
| 5 | `detail` | UTF-8 short reason (≤ 96 bytes; logs only — UI uses its own plain words) |

`status` codes: `0` = `ok`, `1` = `error`, `2` = `progress`, `3` = `unsupported`, `4` = `ready_to_reboot` (update verified and boot partition selected; birdcall is about to restart).

### `AUDIO` (birdcall → shoebill)
| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `first_sample` (`u32le`, index of first sample in this frame) |
| 4 | `2*N` | `N` signed 16-bit little-endian samples, `1 <= N <= 1024` (payload `6..2052` bytes) |

- `first_sample` counts **every PDM-derived PCM sample produced since birdcall boot**, starting at `0`, including samples dropped from the ring (so gaps are visible, never hidden). `uint32` wraps modulo `2^32` naturally (wrap period is `2^32 / 48000 = 89478.4 s`, about **24.86 hours**).
- Receiver tracks `expected_next` starting from the first frame's `first_sample` (so starting mid-ring is allowed). For each frame compute modular signed delta `diff = (int32_t)(first_sample - expected_next)`:
  - `diff == 0`: contiguous; push all `N` samples into that source's ring and advance `expected_next = first_sample + N`.
  - `diff > 0`: a gap of `diff` lost samples (overrun, Wi-Fi hiccup, buffer drop); mark a **gap** in that source's ring so no scored chunk or saved clip spans the missing audio (same gap mechanism as capture restart), push the `N` samples, set `expected_next = first_sample + N`, and add `diff` to per-source gap/loss counters.
  - `diff < 0`: stale/duplicate frame from before `expected_next` (e.g. from a retransmission or replaced socket); **drop** the frame, count it, do not advance `expected_next`. (Because watchdog closes idle links after 6 s, a true forward jump can never approach `2^31` samples ≈ 12.4 hours, so signed modular difference is unambiguous.)
- Shoebill pushes valid samples into that source's ring stamped on shoebill's arrival clock (`app.ring` per source). Audio frames never block health/PING handling.

### `DATA` (shoebill → birdcall)
| Offset | Size | Field |
|---|---|---|
| 0 | 4 | `offset` (`u32le` byte offset in the image stream) |
| 4 | `N` | `N` firmware bytes; `N` must be `1..4096` (payload `5..4100` bytes) |

## 3. Keep-alive and liveness

- Any side that has sent nothing for **2 seconds** sends `PING` (0-byte payload).
- Receiver of `PING` replies `PONG` (0-byte payload) promptly.
- Any side that has received **no bytes at all** (any frame type) for **6 seconds** closes the TCP connection (LK-12). Birdcall reconnects with backoff `1, 2, 4, 8, 16, 30` seconds (capped at 30 s), forever while powered, with ±10% random jitter after first retry so a shoebill restart doesn't synchronise all birdcalls.
- When birdcall is in `link` connected state but not yet `READY`, audio stays buffered briefly (up to ring capacity) or is not sent until `READY`; sample indices never reset mid-boot.

## 4. Firmware update flow (over the same open TCP connection)

Invariants (LK-7, LK-14, FW-40..44, BirdNETMic flash-write lesson):

1. Shoebill sends `COMMAND` `begin_update` `{size, sha256, version}`. `size` is the byte size of the complete **signed** `.bin` file (including IDF's appended signature block). Birdcall checks:
   - target idle OTA partition (`esp_ota_get_next_update_partition(NULL)`) exists and `size <= partition->size`, and `size` at least fits a valid image header;
   - not currently updating (`RESULT` `error` if already updating);
   - if battery attached (`battery_mv != 0xFFFF`) and battery is low (threshold documented in firmware config, below 3.5 V for Li-ion 3.7 V nominal — confirm threshold in code constants), refuse with `RESULT` `error` (FW-44).
2. On accept: birdcall sets `updating = true` (stops feeding `AUDIO` into link — **TCP link stays up**), **stops and disables the I2S PDM channel so PDM clocks stop before flash erase/write** (prevents flash-write stalls and DMA overruns), and calls `esp_ota_begin(part, size, &handle)`. On failure replies `RESULT` `error` with reason and restarts audio capture cleanly (old image untouched in its partition — FW-44).
3. On accept replies `RESULT` `{cmd: kCmdBeginUpdate, status: kResOk (0), next_offset: 0, progress_permille: 0}`.
4. Shoebill streams `DATA` `{offset, bytes}` in order. Birdcall accepts only `offset == bytes_written_so_far`:
   - writes via `esp_ota_write` and computes running SHA-256 (IDF `sha256` / mbedTLS / `birdcall::sha256` streaming — use `esp_ota_write` plus our own streaming digest or compute after from flash; computing streaming digest during `esp_ota_write` or reading back is fine as long as running SHA-256 is exact over all `size` bytes written);
   - on mismatch (`offset != next_offset`) does **not** write flash; replies `RESULT` `status=progress, next_offset=bytes_written_so_far` so shoebill resumes from `next_offset`;
   - sends `RESULT` `status=progress` with `next_offset` and `progress_permille` every **32 KiB** written and after final byte.
5. Shoebill keeps at most **64 KiB** unacknowledged ahead of the last `next_offset` reported by birdcall. After sending final byte shoebill waits for `RESULT` with `next_offset == size` or terminal status (timeout 30 s).
6. Birdcall completes once `bytes_written_so_far == size`:
   - verifies running SHA-256 over the written image equals announced `sha256` (our own check);
   - calls `esp_ota_end(handle)` — with `CONFIG_SECURE_SIGNED_ON_UPDATE_NO_SECURE_BOOT=y` this verifies the **RSA-PSS signature block against the running signed app's embedded public-key digest** (`esp_secure_boot_verify_sbv2_signature_block` path, **zero eFuses read or written for key trust**). If `esp_ota_end` fails (bad hash or bad signature), call `esp_ota_abort(handle)`, erase/leave idle slot unusable, reply `RESULT` `status=error, detail="signature or hash rejected"`, resume old audio capture and keep old firmware running. `esp_ota_set_boot_partition` is never called on failure.
   - on success calls `esp_ota_set_boot_partition(part)`, replies `RESULT` `{cmd: kCmdBeginUpdate, status: kResReadyToReboot (4), next_offset: size, progress_permille: 1000}`.
7. After sending `ready_to_reboot`, birdcall gracefully closes TCP (`shutdown(fd, SHUT_WR)` and waits up to 2 s to drain) before calling `esp_restart()` so shoebill never mistakes an unflushed reboot for a link drop. Shoebill shows `Updating` until birdcall reconnects or fails.
8. Birdcall keeps no audio captured across `begin_update`: on success reboot new image resumes from a fresh boot sample counter `0`; shoebill resets `expected_next` on each new proven connection (first `AUDIO` after `READY` sets baseline). On a refused or aborted update, birdcall restarts capture without rebooting. To ensure no chunk ever treats an audio pause as seamless audio, shoebill also marks a ring gap whenever no `AUDIO` bytes arrive from a source for **more than 200 ms** while that source is supposed to be streaming, in addition to `first_sample` gap handling.

## 5. Rollback after boot into new image (FW-43)

Build with `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE=y` and `CONFIG_BOOTLOADER_APP_ANTI_ROLLBACK=n` (the anti-rollback option writes eFuse secure version — **always off**). With `BOOTLOADER_APP_ROLLBACK_ENABLE`, new `ota` images boot in `ESP_OTA_IMG_PENDING_VERIFY` state; if the app crashes, panics, aborts (including the unsigned-image abort above) or watchdog-resets before `esp_ota_mark_app_valid_cancel_rollback()`, the bootloader boots the previous slot automatically.

Application rule:
- On every boot while running in a slot whose OTA image state is `ESP_OTA_IMG_PENDING_VERIFY`, birdcall starts a **3-minute rollback timer** (from boot). Only after: (a) link established (`READY` received after valid proof), and (b) 10 continuous seconds of `AUDIO` frames delivered without link drop, may birdcall call `esp_ota_mark_app_valid_cancel_rollback()` (and record `"last boot good"` event/log). If the 3-minute deadline passes first, birdcall calls `esp_ota_mark_app_invalid_rollback_and_reboot()` explicitly. Builds that do not link never call mark-valid and revert within 3 minutes.

## 6. Test vectors (verified against Python `hmac`/`hashlib`)

Inputs:
- `K` = hex `00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff`
- `nonce_c` = hex `ffeeddccbbaa99887766554433221100`
- `nonce_s` = hex `0123456789abcdeffedcba9876543210`
- `device_id` = hex `44bd8dac9224`

Expected outputs:
- `server_proof` = hex `0f2fe9dfaf8339d3bf470b83567aa006bd7307da87e4db8841e7b05e8b38b5c3`
- `birdcall_proof` = hex `e88fd6000e662a76bdf9d28b70286a6b1d3eb279f207134127a72750e71085bb`

SHA-256/HMAC implementation also passes FIPS vectors and RFC 4231 cases 1, 2 and 6 in `birdcall/tests/link_proto_test.cpp`. Rust tests in shoebill should assert the exact same two proof hex strings using `ring::hmac` (already a shoebill dependency) so the two implementations are pinned to one another.

## 7. Compatibility rules (LK-7)

- `HELLO` (56 B), `CHALLENGE` (50 B), `PROOF` (32 B), and `begin_update` `COMMAND` tags `1`/`5`/`6`/`7` never change meaning or offsets under `protocol = 1`. `DATA` header (`offset:u32le` + bytes) never changes.
- New features add TLV tags, `STATUS` fields, or new `COMMAND` opcodes (unknown opcodes must return `kResUnsupported` rather than disconnecting).
- Increment `kProtocolVersion` only for an incompatible change to handshake framing or proof formulas; shoebill refuses mismatched major versions cleanly without wiping the birdcall.
