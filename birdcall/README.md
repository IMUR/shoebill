# Birdcall firmware — satellite microphone for shoebill

A small, self-contained ESP32-C5 firmware with four jobs only: **capture, pair, stream, update**. Everything else (scoring, rules, storage, UI) stays on shoebill.

Status: **M0 scaffold and bring-up on bench** (protocol v1 spec and pure codec done, filter and framing desktop tests green, signed firmware builds, flashes and boots on frozen two-slot OTA layout with zero eFuse changes, raw PDM driver and stride duplication verified on hardware). Feature modules (`pair`, `link`, `ota`, full `capture` task loop) are built next on top of `PROTOCOL.md` v1.

## Hardware

- **Board:** Seeed XIAO ESP32-C5 (ESP32-C5 rev v1.2 measured on our bench board, Base MAC `44:bd:8d:ac:92:24`, 8 MiB flash, 8 MiB quad PSRAM).
- **Microphone:** Infineon IM73D122 on Teyleten Robot module — raw 1-bit PDM at 3.072 MHz clock → software decimated to 48 kHz / 16-bit PCM.
- **Pin map (BirdNETMic's known-working map):**

| Function | XIAO pad | Chip pin |
|---|---|---|
| Mic VCC (module pin 1) | `3V3` | — |
| Mic GND (module pin 2) | `GND` | — |
| Module pin 3 (NC) | not connected | — |
| Mic L/R select (module pin 4) | `GND` (left slot) | — |
| Mic CLOCK (module pin 5) | `D3` | GPIO7 |
| Mic DATA (module pin 6) | `D2` | GPIO25 |
| Boot button | on board | GPIO28 (strapping — read only after startup) |
| User LED (lit LOW) | on board | GPIO27 (strapping — leave default through reset) |
| Battery ADC / enable | on board pads | GPIO6 / GPIO26 |

**Diagnostic note (verified on hardware):** with clock running at 3.072 MHz and data pin reading constant `0`, PDM word density is `0.00%` (`mean_abs=0`). A connected IM73D122 has ~50% ones density even in quiet air. If `ones_pct` reads 0% or 100%, check module 3V3/GND power, L/R grounding, and DATA→D2 continuity before debugging software.

## Toolchain and version pin

- **ESP-IDF:** `v6.1`, exact commit **`fff9895c`** (installed on `cooperator` at `~/esp/esp-idf` with `IDF_TOOLS_PATH=~/.espressif`, `riscv32-esp-elf` 15.2.0 aarch64 toolchain and Python env `idf6.1_py3.14_env`).
- Build targets: `esp32c5`. CPU explicitly pinned to **160 MHz** (`CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ_160=y`) because IDF v6.1's C5 default is 240 MHz (FW-13).
- **Important IDF 6.1 `MINIMAL_BUILD` rule:** this project enables `idf_build_set_property(MINIMAL_BUILD ON)`. Under `MINIMAL_BUILD`, **Kconfig of components not in `main`'s `REQUIRES`/`PRIV_REQUIRES` is not loaded** — if `esp_psram` is omitted from `main/CMakeLists.txt`, `CONFIG_SPIRAM` silently vanishes from `sdkconfig`. Keep `esp_psram`, `esp_driver_gpio`, `esp_app_format` etc. in `main/CMakeLists.txt` requirements.

## Build, test and package

From the repository root:

```sh
make birdcall-test       # host desktop tests (no ESP-IDF needed) — PDM filter, framing, PCM gain, link proto, SHA/HMAC
make birdcall            # build signed esp32c5 firmware into birdcall/build/birdcall.bin
make birdcall-release    # build + verify signature with public key + write birdcall/dist/birdcall-<ver>.bin and manifest.json
```

- `cargo build`, `cargo test` and `make pi` never invoke or require ESP-IDF (FW-3). Verified with `cargo test`.
- `make birdcall` regenerates `birdcall/sdkconfig` from `sdkconfig.defaults` + a generated gitignored `birdcall/sdkconfig.key` holding `CONFIG_SECURE_BOOT_SIGNING_KEY` (so `sdkconfig.defaults` edits always apply reproducibly, and no key path is hardcoded in committed files). Compiler `TMPDIR` is kept inside `birdcall/build/.tmp` (avoids `/tmp` tmpfs exhaustion on machines where `/tmp` is small/full).

## Signing key and eFuse safety (FW-5, FW-42, S7)

- **Key location:** RSA-3072 key generated with ESP-IDF `espsecure generate-signing-key --version 2 --scheme rsa3072` at **`~/.shoebill-keys/birdcall-signing-rsa3072.pem`** on the build machine (`cooperator`), directory `0700`, key file `0600`, public key `birdcall-signing-rsa3072.pub.pem` beside it.
- **Never** stored in the repo (`*.pem` is gitignored globally), **never** copied to a shoebill Pi, **never** logged. Override path with `make birdcall BIRDCALL_SIGN_KEY=/path/to/key.pem`. Owner must keep an offline backup of `~/.shoebill-keys/birdcall-signing-rsa3072.pem` (losing it means no signed OTA updates for devices already trusting this key's public-key digest).
- **Signing scheme used:** `CONFIG_SECURE_SIGNED_APPS_NO_SECURE_BOOT=y` + `CONFIG_SECURE_SIGNED_APPS_RSA_SCHEME=y` + `CONFIG_SECURE_SIGNED_ON_UPDATE_NO_SECURE_BOOT=y` (`default y`). Hardware Secure Boot (`SECURE_BOOT=n`) and flash encryption are off.
  - `esp_ota_end()` verifies the new image's RSA-PSS signature block against the **running signed app's embedded public-key digest** (`secure_boot_signatures_app.c`: `secure_boot_num_blocks = 1` when `SECURE_SIGNED_ON_UPDATE_NO_SECURE_BOOT`) — not eFuse key digests.
  - Because `SECURE_SIGNED_ON_UPDATE_NO_SECURE_BOOT` checks on startup that the running app itself is signed (`check_signature_on_update_check` **aborts boot if unsigned**), **every image flashed to hardware — including the first USB flash — must be signed**. `make birdcall` guarantees signing.
  - Source audit of `components/efuse/src/esp_efuse_startup.c`: all `esp_efuse_write*` calls in `init_efuse_secure()` are behind separate off-by-default configs (`BOOTLOADER_APP_ANTI_ROLLBACK`, `SECURE_FLASH_ENC_ENABLED`, `SECURE_DISABLE_ROM_DL_MODE`, `SECURE_ENABLE_SECURE_ROM_DL_MODE`, `ESP32_DISABLE_BASIC_ROM_CONSOLE`) or ECDSA key-purpose eFuses (all `USER` in our setup). All are pinned `n` / off in `sdkconfig.defaults`.
  - S7 hardware verification so far: **full `espefuse summary` byte-for-byte identical before and after flashing and booting signed `0.1.0` with rollback + OTA signature check enabled** (and unsigned/altered `.bin` rejected by `espsecure verify-signature` in a negative test). Still to test in S7 on hardware via link OTA: OTA of an unsigned/altered image rejected by `esp_ota_end`, and power-cut rollback.

## Frozen partition layout (FW-40)

Two OTA slots, no factory slot, custom CSV at `birdcall/partitions.csv` (partition table at `0x8000`):

| Partition | Offset | Size | End |
|---|---|---|---|
| `nvs` | `0x009000` | `0x006000` (24 KiB) | `0x00f000` |
| `otadata` | `0x00f000` | `0x002000` (8 KiB) | `0x011000` |
| `phy_init` | `0x011000` | `0x001000` (4 KiB) | `0x012000` |
| `ota_0` | `0x020000` | `0x3c0000` (**3,840 KiB = 3.75 MiB**) | `0x3e0000` |
| `ota_1` | `0x3e0000` | `0x3c0000` (**3,840 KiB = 3.75 MiB**) | `0x7a0000` |

- Total flash = 8 MiB (`0x800000`); last partition ends at `0x7a0000`, leaving **384 KiB unallocated slack** at the top so offsets never need to move.
- Bring-up image `birdcall.bin` is **200,704 bytes (196 KiB)** — each slot is ~19× the first image size (well over the PRD's 2× requirement; full BLE+Wi-Fi+OTA app expected ~1.5–2 MiB, still comfortably under half a slot).
- **Never change this file once flashed/released.** `nvs` lives at `0x9000`; `otadata` at `0xf000`. Factory flashing via `idf.py -p PORT flash` writes bootloader `0x2000`, partition table `0x8000`, initial otadata `0xf000`, and `birdcall.bin` to `0x20000` (`ota_0`).

## Protocol

`birdcall/PROTOCOL.md` is the versioned single source of truth for the TCP link (protocol version `1`): 4-byte frames (`type`, `flags`, `len:u16le`, max payload 8192), fixed 56-byte `HELLO` / 50-byte `CHALLENGE` / 32-byte `PROOF`, HMAC-SHA-256 mutual proofs under the 32-byte pairing secret with domain-separated role strings, TLV-encoded `READY` / `STATUS` / `COMMAND` / `RESULT` (unknown tags/opcodes forward-compatible), `AUDIO` frames (≤1024 samples) with 32-bit modular sample indices (handles 24.86-hour wrap and marks gaps, never splices), 2 s PING / 6 s liveness close, and a 64 KiB-window firmware update flow with `next_offset` resync that pauses PDM/I2S clocks during flash writes and verifies SHA-256 + RSA signature before selecting the new slot.

Pure codec sources live in `birdcall/proto/` (`link_proto.*`, `sha256.*`) and compile on both Linux host (`-fno-exceptions -fno-rtti -Wall -Wextra -Werror`) and ESP-IDF with zero OS dependencies.

## Module layout (built on this skeleton)

- `proto/` — portable wire codec, TLV, SHA-256/HMAC, proofs (done + desktop tested)
- `pcm_scale.h` — filter int32 → gain → int16 PCM, exact Q20 integer math (done + desktop tested)
- `PdmFilter.h` / `PdmCapture.h` — vendored MIT filter and framing/stride detector (unchanged, tested)
- `main/capture/` — I2S raw PDM RX (GPIO7 clk / GPIO25 din), internal-SRAM decimator and read buffers, rate-based stride + bit-order detection, 160 MHz core, gain from NVS (no HPF beyond filter DC blocker), PSRAM ring (≥5 s = 480 KB) with overflow drop counter, DMA overrun reporting (zero overruns over 10 min target)
- `main/link/` — TCP client to shoebill `link.listen`, handshake, `AUDIO` streaming with sample indices, 5 s `STATUS`, `COMMAND` dispatch, `PING`/`PONG` + 6 s watchdog, backoff reconnect `1..30 s` with ±10% jitter after first retry
- `main/pair/` — BLE `network_provisioning` component + custom pairing endpoint (PR-1..10), 2-minute window on short Boot press while Fresh, steady light on `choose` before secret is sent, LED off when linked; button 10 s hold wipes NVS → Fresh
- `main/ota/` — `COMMAND`/`DATA` handler, pause capture/I2S clocks during flash writes, SHA-256 + signature check via `esp_ota_end`, rollback timer 3 min + 10 s linked-audio mark-good

## PRD deviations / choices recorded (owner delegated to agent: "take the PRD under advisement... you own this part", 2026-12-28)

1. **A1 firmware base version — ESP-IDF v6.1 (`fff9895c`) instead of 5.5.x.** Already installed and verified on the aarch64 build host. Per FW-2's own rule ("a newer release must be re-verified before it is adopted"), PDM driver behaviour is being verified on hardware:
   - Raw PDM RX compiles and runs at 3.072 MHz raw 16-bit left-slot with BirdNETMic's exact config macro names on v6.1 (`I2S_PDM_RX_SLOT_RAW_FMT_DEFAULT_CONFIG` on C5 where `SOC_I2S_SUPPORTS_PDM2PCM` is 0).
   - **Duplicated-word quirk confirmed on v6.1:** measured raw arrival rate **`384,000` words/s** (exactly 2× plain `192,000` words/s); `WordRateDetector` latches `stride = 2`, `q_ovf = 0` overruns.
   - Bit-order detection and clean-tone/10-minute capture (S3, agent Q4/Q5) run once IM73D122 module is wired (current bench board reads `0.00%` ones density → data pin all zeros, indicating mic module not connected/wired to data pin yet).
   - Signing-without-eFuses flags exist on v6.1 under the exact names above and are boot- and eFuse-verified on hardware.
2. **A9 / pairing:** keep PRD recommendation (`network_provisioning` BLE managed component on firmware, root helper `deploy/ble.py` on Pi) subject to S1/S2 measurements on Pi (`birdnet` radio lock sharing, memory budget, Wi-Fi coexistence). Fallback if Pi's shared Wi-Fi/BT chip cannot scan cleanly: dedicated USB BLE dongle on Pi or Wi-Fi portal fallback (owner approval requested before substituting hardware).
3. **Protocol concrete choices within PRD's "starting design" latitude (§9):** specified in `PROTOCOL.md` — fixed-size binary handshake payloads, TLV with `len:u16le` for extensible messages, Q8.8 gain (`gain_q8` = `gain × 256`, default `6144` = 24×), binary `device_id` = 6-byte base MAC, modular `(int32_t)` sample-gap arithmetic for uint32 wrap, 32 KiB update progress reports and 64 KiB sender window with `next_offset` resync, and 200 ms audio-arrival gap rule so pauses never produce seamless-spliced clips. Pure Rust side will use `ring::hmac` (already a shoebill dependency) and assert the same test vectors.
4. **PCM filter placement:** decimator struct (~4.4 KB) and PDM read buffers explicitly allocated with `MALLOC_CAP_INTERNAL` (and filter struct not placed via generic `malloc` which can spill into PSRAM), PCM ring allocated explicitly with `MALLOC_CAP_SPIRAM`.
