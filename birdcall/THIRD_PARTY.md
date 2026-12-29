# Third-party code and credits used by birdcall

## BirdNETMic (filter and PDM framing only)

- **Upstream:** `https://github.com/Sukecz/esp32-birdnet-mic`
- **Pinned commit:** `702a18de47cd2599dd0c2ff7cd3bb33a847ddd0b` (release tag `v2.08`, tag object `a8ff4ba1655ca02f83ec20711e53eb72651fb2f0`)
- **Licence:** MIT — full licence text verbatim in `LICENSE-BirdNETMic`.
- **Copyright:** Copyright (c) 2026 Sukecz.

### Files taken or adapted

| Our file | Upstream file | What we did |
|---|---|---|
| `birdcall/PdmFilter.h` | `esp32-birdnet-mic/PdmFilter.h` | Unchanged code and behaviour. Line 1 credit (`// Adapted from Dan Logue's PDM v15 contribution (October 2026).`) kept byte-identical as line 1; MIT copyright header comment inserted directly below line 1. |
| `birdcall/PdmCapture.h` | `esp32-birdnet-mic/PdmCapture.h` | Unchanged code (`WordRateDetector`, `WordFramer`); MIT header comment added above `#pragma once`. |
| `birdcall/tests/pdm_filter_test.cpp` | `tests/pdm_filter_test.cpp` | Ported desktop filter test with include path and build comment updated to our tree; logic unchanged. |
| `birdcall/pcm_scale.h` | Gain stage in `esp32-birdnet-mic/FixedAudio.h` (non-HPF branch of `processBlock`) | Clean-room equivalent written as an integer-only inline using `gain_q8 << 12` (exact Q20) so we do not need `<math.h>` float gain conversion on device. Verified bit-for-bit against `FixedAudio.h` in `birdcall/tests/pdm_framer_test.cpp`. |

### Facts read from BirdNETMic (settings and hardware quirks, not forked code)

- `esp32-birdnet-mic/AudioCapture.cpp` (PDM section around `setup_i2s_driver` and `readPdmSoftwareBlock`): raw PDM RX at `48000 * 64 = 3,072,000 Hz` clock, `I2S_DATA_BIT_WIDTH_16BIT` raw slot format (`I2S_PDM_RX_SLOT_RAW_FMT_DEFAULT_CONFIG`), mono, left slot (`I2S_PDM_SLOT_LEFT`), `dma_desc_num = 8`, `dma_frame_num = 1024`, word rate expectation `PDM_SAMPLE_RATE * kWordsPerSample = 192000` words/s, stride confirmed by arrival rate (not word equality for IM73D122), 4 chunks settle before bit-order detection and re-check every 32 chunks, bit order default MSB-first (`lsbFirst = false` default), `Decimator` and read buffers kept in **internal SRAM** (not PSRAM).
- `esp32-birdnet-mic/MicrophoneProfiles.h`: software PDM default gain `24` and CPU `160 MHz`.
- `esp32-birdnet-mic/CHANGELOG.md` entries 1.30–1.36: C5 internal-RAM headroom lessons (keep DMA/PDM/working buffers internal; large audio ring in PSRAM; keep Wi-Fi/TCP headroom; **stop audio capture and I2S/PDM clocks before flash writes during OTA**, restore capture on failed update and keep paused on reboot).

### Explicitly NOT taken

Nothing else from BirdNETMic is used: no Arduino code, no web UI, no RTSP, no SD recording, no MQTT, no multi-board profiles, no high-pass filter (PRD FW-15 — BirdNETMic's default 500 Hz HPF would remove owls/doves), and no NoiseShadow noise suppression.

### Credit chain

`PdmFilter.h` and `FixedAudio.h` in BirdNETMic carry BirdNETMic's own credit: *"Adapted from Dan Logue's PDM v15 (and v15.6) contribution (October 2026)."* Both credits (Dan Logue's PDM work and Sukecz's BirdNETMic adaptation) are preserved here and in the file headers.
