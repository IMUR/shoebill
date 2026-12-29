# Birdcall PRD: satellite microphones for shoebill

Dec 28, 2026 · @Fella

## 1. Summary

A birdcall is a small Wi-Fi microphone that pairs with a shoebill and streams audio to it, so one shoebill can listen from several spots. Shoebill stays the base: it scores the audio, stores detections and serves the UI. A birdcall only captures and sends.

This PRD asks for two pieces of work in the shoebill repo:

1. **Birdcall firmware.** A new, small firmware for the Seeed XIAO ESP32-C5 with an Infineon IM73D122 PDM microphone. It captures audio, converts it to 48 kHz PCM, pairs with a shoebill over Bluetooth, streams over Wi-Fi, and updates itself over the air.
2. **Shoebill changes.** Microphones become a list of sources. The built-in microphone becomes one source with an on/off toggle. Shoebill gains pairing, per-source capture and health, source-aware storage, a Microphones page, and firmware updates for its birdcalls.

The owner’s test for success: a new birdcall is powered on near a running shoebill, added from the shoebill web UI without typing a Wi-Fi password, carried outside, and its detections appear in the UI labelled with its name.

Nothing here has been built. Section 12 lists what must be proven on hardware before the rest is worth building.

## 2. Background

Shoebill 0.3.6 is live on a Raspberry Pi Zero 2 W and listens through one microphone. Everything below was read from `main` at `52a9e75` (2026-12-28) and from `docs/HANDOFF.md`.

### Shoebill today

| Area | How it works now | Why it matters here |
| --- | --- | --- |
| Capture | One child process (`arecord`, or `capture.command`) writes PCM to one 75-second ring buffer, `app.ring` | Everything assumes exactly one source |
| Scoring | `pipeline.rs` cuts 15 s chunks from that ring; one Python worker scores one chunk at a time | Scoring time is the budget for extra sources |
| Speed | 4.18 s per 15 s chunk with XNNPACK off (parity run, 2026-12-28) | About three sources in theory, two with margin |
| Memory | Worker 86 to 118 MB while scoring; about 143 MiB available of 415 | Anything new on the Pi must be small or short-lived |
| Storage | `birds.db` keeps BirdNET-Pi’s table layout; shoebill’s own tables are in `shoebill.db` | Source data cannot go in `birds.db` |
| Radio | One chip for Wi-Fi and Bluetooth. Wi-Fi is touched only by the root helper `deploy/wifi.py`, under a lock | Bluetooth needs the same discipline |
| Health | Capture restarts only when the child process exits. Nothing restarts a stream that stalls | A network source makes this gap serious |

### The birdcall hardware

- **Board:** Seeed XIAO ESP32-C5. One RISC-V core up to 240 MHz, 8 MB flash, 8 MB PSRAM, dual-band Wi-Fi 6, Bluetooth 5 LE, a U.FL antenna connector, a user LED, a Boot button and a battery charger ([Seeed wiki](https://wiki.seeedstudio.com/xiao_esp32c5_getting_started/)).
- **Microphone:** Teyleten Robot module carrying an Infineon IM73D122. Digital PDM output, 73 dB(A) signal-to-noise, IP57, with its headline figures at a 3.072 MHz clock ([datasheet](https://www.infineon.com/assets/row/public/documents/30/49/infineon-im73d122-datasheet-en.pdf)).
- **The catch:** the C5’s audio port reads raw PDM only. It has no hardware converter to PCM, so the firmware must filter in software ([Espressif I2S guide](https://docs.espressif.com/projects/esp-idf/en/stable/esp32c5/api-reference/peripherals/i2s.html)).

### What BirdNETMic already proved

[BirdNETMic](https://github.com/Sukecz/esp32-birdnet-mic) is an MIT-licensed firmware that runs this exact board and microphone. Version 2.08 (commit `702a18d`) was read for this PRD.

- It is about 12,800 lines of C++. Most of it is a web UI, an RTSP server, SD recording, MQTT and multi-board support that a birdcall does not need.
- Its software PDM filter, `PdmFilter.h`, is 320 lines of integer-only C++ with no Arduino dependencies and a desktop test. Its header estimates 10 to 15% of the core at 160 MHz.
- It found two quirks on this chip family under ESP-IDF 5.5: the driver returns every raw word twice, and the bit order must be detected at runtime.
- Its README reports 78 to 95 mA while recording with Wi-Fi on, at 80 MHz.

Birdcall takes the filter and those findings, and nothing else.

## 3. Goals and non-goals

### Goals

1. **Add from the web UI.** A birdcall is added from shoebill’s Settings. When shoebill is on Wi-Fi, the user types no Wi-Fi password.
2. **Pair near, then place.** Pairing needs the birdcall within Bluetooth range of shoebill. After that it can be moved anywhere the Wi-Fi reaches.
3. **It comes back by itself.** A birdcall reconnects without help after it loses power, moves, or shoebill restarts.
4. **Microphones are a list.** The built-in microphone becomes one source with an on/off toggle. Birdcalls are the other sources.
5. **Detections know their source.** Every saved detection records which microphone heard it.
6. **Silence is noticed.** A source that stops delivering audio is flagged within 10 seconds and shown in plain words.
7. **Updates over the air.** Shoebill updates its birdcalls. A bad update rolls back by itself.
8. **No change for single-mic installs.** An existing shoebill upgrades with no action and behaves as before.
9. **Fits the Pi Zero 2 W.** Two enabled sources score in real time with no dropped chunks.

### Non-goals for this version

- Running BirdNET on the birdcall.
- Compatibility with BirdNET-Go or BirdNET-Pi (RTSP), a web page on the birdcall, MQTT, or SD recording.
- A firmware in embedded Rust.
- Sleep schedules and solar power management. The firmware must not block them; see Open questions.
- Per-source location, confidence or sensitivity. All sources share shoebill’s settings.
- Encrypting the audio link beyond what the Wi-Fi network already does.
- A phone app, or pairing from the Whisplay screen.
- Moving shoebill off the Pi Zero, or more than two enabled sources on it.
- Direction finding or any use of two microphones together.

## 4. Decisions

Six things are decided. Nine more are defaults this PRD assumes so the work can be specified; the owner has not confirmed them.

### Decided by the owner

| Topic | Decision |
| --- | --- |
| Names | The satellite device and its firmware are both called **birdcall**. Shoebill is the base |
| Hardware | Seeed XIAO ESP32-C5 with the Teyleten Robot IM73D122 module |
| Firmware approach | A small firmware of our own. Not embedded Rust, and not a fork of BirdNETMic; only its filter is reused |
| Onboarding | Done from shoebill’s web UI. First contact uses a short-range radio, because an unconfigured birdcall has no network |
| Sources | Shoebill keeps a list of audio sources. The built-in microphone becomes a toggle |
| Updates | Over-the-air updates are critical and are in from the first flash |

### Assumed here, to be confirmed by the owner

| # | Topic | Default in this PRD | Alternative |
| --- | --- | --- | --- |
| A1 | Firmware base | C++ on Espressif’s ESP-IDF, pinned to one 5.5.x release | Rust on ESP-IDF |
| A2 | Where the firmware lives | A `birdcall/` folder in the shoebill repo | A separate `birdcall` repo |
| A3 | Who connects | The birdcall calls shoebill and keeps the connection open | Shoebill calls the birdcall |
| A4 | Host | Shoebill stays on the Pi Zero 2 W, limited to two enabled sources | Move shoebill to a larger machine |
| A5 | Same bird, two microphones | One detection, with every microphone that heard it recorded | One detection per microphone |
| A6 | Listening hours | A birdcall streams whenever it has power | A schedule with deep sleep |
| A7 | Link security | Paired devices prove themselves with a shared secret; firmware is signed; audio is not separately encrypted | Encrypt the link (TLS) |
| A8 | Location | Every source uses shoebill’s one location | A location per source |
| A9 | Short-range radio | Bluetooth LE, the only radio both boards have | Thread or Zigbee with a USB dongle on the Pi |

Why A3: shoebill has a stable name and address, while a birdcall moves, reboots and may later sleep. Letting the birdcall call in also means one connection carries audio, health, commands and firmware.

Why A5: BirdNET-Pi’s `detections` table has no source column, and “times heard” should not double because two microphones caught the same song.

## 5. System overview

Shoebill does all the thinking and a birdcall only captures and sends. They talk over two links: Bluetooth once, for pairing, and Wi-Fi from then on.

### Parts

| Part | Runs on | Job |
| --- | --- | --- |
| shoebill | Pi Zero 2 W | Scores audio, applies the rules, stores detections and clips, serves the UI, pairs and updates birdcalls |
| Scoring worker | Same | Unchanged. Scores one chunk at a time |
| Pairing helper | Same, as root, short-lived | The only code that touches Bluetooth. Runs only while pairing |
| birdcall | XIAO ESP32-C5 with IM73D122 | Captures, filters to PCM, sends. Stores no audio |

### Links

| Link | Who starts it | When | Carries |
| --- | --- | --- | --- |
| Bluetooth LE | Shoebill connects to the birdcall | Only during pairing | Wi-Fi name and password, shoebill’s address, a pairing secret |
| Audio link (TCP over Wi-Fi) | The birdcall connects to shoebill | Whenever the birdcall is paired and powered | Audio and health one way; commands and firmware the other |

### Life of a birdcall

1. **Fresh.** No Wi-Fi and no pairing. The LED blinks slowly. Bluetooth is off until the button is pressed.
2. **Pairing.** A button press opens a two-minute window. Shoebill finds it over Bluetooth and hands it the Wi-Fi details, shoebill’s address and a secret.
3. **Joining.** The birdcall joins Wi-Fi, calls shoebill and proves it holds the secret. Shoebill adds it as a source. Bluetooth turns off.
4. **Linked.** It streams audio and reports health. Shoebill scores it like any other source.
5. **Lost.** If the link drops, the birdcall retries with growing pauses, for as long as it has power. Shoebill shows when it was last heard.
6. **Updating.** Shoebill sends new firmware over the link. The birdcall restarts into it and keeps it only if it can link again.
7. **Removed.** Shoebill tells it to forget everything, or the user holds the button for 10 seconds. It returns to Fresh.

## 6. User experience

Everything about microphones lives on one new page under Settings. Wording below is a proposal in the project’s plain style; the agent may refine it, but must keep service and protocol names out of the UI.

### The Microphones page

- Settings gains one entry, **Microphones**, with the subtitle “This device’s microphone and your birdcalls”. It opens a sub-page, the same way Local birds does.
- The page lists every source, one row each: its name and one status line. An **Add a birdcall** button sits below the list.
- The built-in microphone is the first row, named “This device’s microphone”, with an on/off toggle.
- Actions on this page apply at once. They are device actions, like Wi-Fi setup, and are not part of the Settings working copy that waits for Save.

| State of a source | Status line |
| --- | --- |
| Delivering audio | Listening |
| Turned off | Off |
| On, but no audio for 10 seconds or more | Not heard for 3 minutes |
| Being updated | Updating |
| Battery reported low | Battery low |

### Adding a birdcall

| Step | What the user does and sees | What happens |
| --- | --- | --- |
| 1 | Taps **Add a birdcall**. Reads: “Plug in your birdcall near this device, then press its button.” | Shoebill starts looking over Bluetooth |
| 2 | Presses the button. The birdcall’s light blinks fast. It appears in a list as “New birdcall” | The pairing window is open for two minutes |
| 3 | Taps it. Its light turns steady and shoebill asks “Is your birdcall’s light on steadily?” Taps Yes, then types a name such as “Back fence” | Shoebill sends the Wi-Fi details and a secret over Bluetooth |
| 4 | Sees “Connecting”, then “Back fence is listening” with a moving level meter | The birdcall joins Wi-Fi and links to shoebill |
| 5 | Reads: “You can carry it to its spot now.” Sees signal strength and level update live | Placement mode, described below |

If shoebill is on a wired network, step 3 also asks for the Wi-Fi name and password the birdcall should use.

| What went wrong | What the user reads |
| --- | --- |
| Nothing found after 60 seconds | “No birdcall found. Move it closer and press its button again.” |
| Bluetooth is missing or off on shoebill | “This device can’t use Bluetooth, so it can’t add a birdcall.” |
| The birdcall could not join Wi-Fi | “It couldn’t join Wi-Fi. It may be too far from your router.” |
| It joined Wi-Fi but never reached shoebill | “It joined Wi-Fi but couldn’t reach this device.” |
| Two sources are already on (Pi Zero limit) | “This device can listen to two microphones at once. Turn one off to use this one.” |

After any failure the birdcall returns to Fresh and the user can try again.

### Placing it

- Placement mode is the page shown after pairing, and it can be reopened from the birdcall’s own page.
- It shows a live level meter and Wi-Fi strength as Strong, OK or Weak, updating about once a second.
- It is meant to be watched on a phone while walking the birdcall to its spot.

### A birdcall’s page

- Tapping a birdcall’s row opens its page: name (editable), listening on/off, signal, power (“On power” or a battery percentage), version and last heard.
- Buttons: **Find it** (blinks the birdcall’s light for 10 seconds), **Update** (only when a newer version is available) and **Remove**.
- Update asks for confirmation, shows progress, and ends with either “Updated” or “The update didn’t take. It’s back on the old version.”
- Remove asks for confirmation. Past detections keep the birdcall’s name.

### Elsewhere in the UI

- **Live tab:** a source picker, shown only when more than one source is on.
- **Detection page:** a line reading “Heard by Back fence”, or several names.
- **Species, Activity tab:** a Microphone filter, shown only when more than one source exists.
- **Settings badge:** the red `!` now appears when any source that is on has not been heard for 60 seconds. The Microphones page says which one.
- **Nothing on:** if every source is off, the Species page says “Nothing is listening” with a link to Microphones.

## 7. Birdcall firmware requirements

The firmware has four jobs: capture, pair, stream and update. Anything outside those four needs the owner’s agreement first.

### Platform and layout

- **FW-1.** Target the Seeed XIAO ESP32-C5 with the IM73D122 wired as in section 14. No other board or microphone is supported.
- **FW-2.** Build with ESP-IDF, pinned to one 5.5.x release and recorded in the repo. BirdNETMic’s capture quirks were observed on 5.5; a newer release must be re-verified before it is adopted.
- **FW-3.** Source lives in `birdcall/`. `make birdcall` builds it and `make birdcall-test` runs its desktop tests. `cargo build` and `make pi` must not need the ESP-IDF toolchain.
- **FW-4.** The firmware reports a version (semver) and the link protocol version it speaks.
- **FW-5.** Never burn eFuses. Hardware Secure Boot and flash encryption stay off; both are irreversible and need the owner’s explicit decision.

### Capture

- **FW-10.** Read raw PDM through the I2S driver’s PDM receive mode at 3.072 MHz, mono. BirdNETMic’s working settings are a 16-bit raw slot format, left slot, and 1024-frame DMA buffers (`AudioCapture.cpp`, near line 697).
- **FW-11.** Convert to 48 kHz, 16-bit, mono PCM using BirdNETMic’s `PdmFilter.h`, unchanged in behaviour. Keep its MIT notice and its credit line in the file.
- **FW-12.** Handle both quirks BirdNETMic found: duplicated raw words (stride detection by arrival rate) and bit order detection. `PdmCapture.h` shows how.
- **FW-13.** Run the core at 160 MHz while capturing, as BirdNETMic does for software PDM, unless measurement shows a lower setting has no overruns.
- **FW-14.** Apply a fixed digital gain before reducing to 16 bits. Start from BirdNETMic’s PDM default (gain 24 in its `MicrophoneProfiles.h`). The gain is changeable from shoebill and saved.
- **FW-15.** Add no high-pass filter beyond the filter’s own DC blocker. BirdNETMic defaults to 500 Hz, which would remove owls and doves.
- **FW-16.** Count DMA overruns and report them. Ten minutes of streaming must show zero.
- **FW-17.** Port the filter’s desktop test (`tests/pdm_filter_test.cpp`) so the filter is checked without hardware.

### Buffering and streaming

- **FW-20.** Keep at least 5 seconds of PCM in a ring in PSRAM, so a short Wi-Fi hiccup loses nothing.
- **FW-21.** When the ring overflows, drop the oldest audio and count the loss. The sample counter keeps running so shoebill sees a gap, never a splice.
- **FW-22.** Speak the link protocol in section 9. From power-on to the first audio frame at shoebill: under 15 seconds when already paired.
- **FW-23.** Wi-Fi and link loss never need a button press. Retry with pauses growing from 1 to 30 seconds.
- **FW-24.** Turn Bluetooth off completely once paired, to free memory for Wi-Fi and audio.

### Button and light

| Input or state | Behaviour |
| --- | --- |
| Boot button, short press, while Fresh | Open the pairing window for two minutes |
| Boot button, held 10 seconds | Forget Wi-Fi, pairing and settings; return to Fresh |
| Light: slow blink | Fresh, waiting for a button press |
| Light: fast blink | Pairing window open, or joining |
| Light: off | Linked and streaming (no light at night in the garden) |
| Light: two blinks every 5 seconds | Paired but not linked |
| Light: rapid for 10 seconds | Find it |

A steady light means shoebill has chosen this birdcall and is waiting for the user to confirm. The Boot button is GPIO28 and the user LED is GPIO27, lit when driven low. Both are boot-strapping pins: read the button only after start-up, and leave the LED pin in its default state through reset.

### Stored on the device

- **FW-30.** Wi-Fi name and password, the pairing secret, shoebill’s addresses, the birdcall’s name and its gain. Nothing else.
- **FW-31.** Secrets never appear in serial logs.

### Updates

- **FW-40.** The flash holds two firmware slots from the first release, each at least twice the size of the first image. The layout is documented and never changes after release.
- **FW-41.** New firmware arrives over the link, is written to the idle slot, and is checked against the SHA-256 shoebill announced.
- **FW-42.** The image’s signature is verified on the device before it is accepted. The signing key is created by the owner and never stored on a shoebill.
- **FW-43.** After restarting into new firmware, the birdcall marks it good only after it has linked to shoebill and sent 10 seconds of audio. If that has not happened within 3 minutes, it restarts into the previous firmware.
- **FW-44.** An update is refused when a battery is attached and reads low. A power cut during an update leaves the running firmware untouched.

### Health reporting

- **FW-50.** Every 5 seconds, report: Wi-Fi signal, uptime, free memory, overruns, dropped audio, firmware version, and the reason for the last restart.
- **FW-51.** Report battery voltage when a battery is attached (ADC on GPIO6, measurement enabled by GPIO26), otherwise report “on power”.

### Power

- **FW-60.** This version streams whenever powered. Measure and record average current at 5 V while linked.
- **FW-61.** Keep capture, link and power control in separate modules, so a later sleep schedule can stop and restart capture cleanly.

## 8. Pairing over Bluetooth

Pairing hands the birdcall three things over Bluetooth: the Wi-Fi details, where to find shoebill, and a secret both sides keep.

### Requirements

- **PR-1.** A birdcall is visible over Bluetooth only while Fresh, and only for two minutes after a button press. It advertises as `birdcall-` plus four characters from its hardware address.
- **PR-2.** The exchange is encrypted with a key agreed during the exchange. The Wi-Fi password never crosses in the clear.
- **PR-3.** Before any secret is sent, shoebill tells the chosen device to show a steady light and asks the user to confirm they see it. This stops a nearby impostor from collecting the Wi-Fi password.
- **PR-4.** Shoebill sends: Wi-Fi name and password, its current address, its network name, the link port, a 32-byte random secret, and the name the user chose.
- **PR-5.** The birdcall answers with a device ID derived from its hardware address, its firmware version and its protocol version.
- **PR-6.** Pairing is complete only when the birdcall has linked over Wi-Fi and proved it holds the secret (section 9). If that has not happened 60 seconds after the details were sent, both sides discard the secret and the birdcall returns to Fresh.
- **PR-7.** On shoebill, the root helper reads the Wi-Fi password from the system and sends it. The web server process never holds it. When the user types Wi-Fi details instead, the server passes them straight to the helper and keeps no copy.
- **PR-8.** One pairing at a time, and never while the Wi-Fi setup hotspot is up: both use the one radio chip. Take the same lock `wifi.py` uses.
- **PR-9.** Supported networks are WPA2 and WPA3 personal, and open networks. Enterprise Wi-Fi is out of scope.
- **PR-10.** A paired birdcall ignores every other shoebill. Pairing it elsewhere needs Remove or the 10-second button hold.

### Recommended implementation

- **On the birdcall:** Espressif’s [`network_provisioning`](https://components.espressif.com/components/espressif/network_provisioning) component over Bluetooth LE, with an encrypted security scheme and one custom endpoint for the pairing data. It is the successor to `wifi_provisioning` and can be added to a 5.x project as a managed component ([migration guide](https://docs.espressif.com/projects/esp-idf/en/v6.0/esp32/migration-guides/release-6.x/6.0/provisioning.html)).
- **On shoebill:** a root helper modelled on Espressif’s `esp_prov` tool, which speaks this protocol over Bluetooth on Linux.
- **Helper shape:** follow `deploy/wifi.py`. Source in `deploy/ble.py`, installed as `/usr/local/lib/shoebill-ble.py` behind a `/usr/local/bin/shoebill-ble` wrapper, run with `sudo -n`, answering in JSON, logging with `logger -t shoebill-ble`.
- **Helper commands:** `status`, `scan`, `choose ADDRESS` (steady light), `pair ADDRESS` (pairing data on standard input) and `cancel`.
- **Proof of possession:** the scheme’s proof value may be a fixed, documented string in this version. The button press, the steady-light check and Bluetooth range are the real gate.

The agent may pick a different mechanism if the first spike shows this one is too heavy for the Pi, provided PR-1 to PR-10 still hold. Record the choice and the reason in `docs/HANDOFF.md`.

### What pairing does not protect against

Someone running their own shoebill within Bluetooth range, during the two-minute window, could adopt the birdcall before the owner does. They would give it their Wi-Fi; they would not learn the owner’s. The fix is the 10-second button hold.

## 9. The audio link

One TCP connection per birdcall carries everything after pairing: audio, health, commands and firmware. What follows is the starting design. The final wire format is written up in `birdcall/PROTOCOL.md` and carries a version number.

### Connection

- **LK-1.** Shoebill listens on its own port: a new setting `link.listen`, default `0.0.0.0:8092`. The listener is open only while at least one birdcall is paired or being paired. Caddy does not proxy it.
- **LK-2.** A birdcall looks for shoebill in this order: the last address that worked, the address given at pairing, a lookup of the network name given at pairing, then a search for shoebill’s advertised link service.
- **LK-3.** Shoebill advertises that service through Avahi. The deploy scripts install the service file.
- **LK-4.** Both sides prove they hold the pairing secret before any audio flows. Each sends a random value; each answers with an HMAC-SHA256 over its role, the other’s value and the device ID.
- **LK-5.** A failed proof closes the connection with a reason. Repeated failures from one address are recorded as one event, not one per attempt.
- **LK-6.** A new proven connection from a device replaces that device’s old one.
- **LK-7.** The opening exchange and the firmware-transfer frames never change incompatibly. Shoebill must always be able to update an old birdcall, whatever else has changed.

### Frames

Every frame is a 1-byte type, 1 byte of flags, a 2-byte payload length, then the payload. Integers are little-endian.

| Frame | Sent by | Carries |
| --- | --- | --- |
| HELLO | Birdcall | Protocol version, device ID, firmware version, random value |
| CHALLENGE | Shoebill | Random value, shoebill’s proof |
| PROOF | Birdcall | The birdcall’s proof |
| READY | Shoebill | Current settings: name and gain |
| AUDIO | Birdcall | 4-byte index of the first sample, then up to 1024 samples |
| STATUS | Birdcall | The health fields in FW-50 and FW-51 |
| COMMAND | Shoebill | Find it, set name, set gain, restart, forget, begin update (version, size, SHA-256) |
| DATA | Shoebill | Firmware bytes during an update |
| RESULT | Birdcall | Outcome of a command, and update progress |
| PING, PONG | Either | Keep-alive |

### Rules

- **LK-10.** Audio is 48 kHz, signed 16-bit little-endian, mono: about 770 kbit/s. Frames hold at most 1024 samples, about 21 ms.
- **LK-11.** The sample index counts every sample captured, including any the birdcall had to drop. Shoebill treats a jump as a gap and marks it in that source’s ring, so no chunk or clip spans it.
- **LK-12.** A side that has sent nothing for 2 seconds sends PING. A side that has received nothing for 6 seconds closes the connection. This is the stall watchdog.
- **LK-13.** Shoebill stamps audio with its own clock on arrival. A birdcall needs no clock.
- **LK-14.** Audio pauses during an update. Shoebill shows Updating and does not raise “not heard”.
- **LK-15.** An unknown command gets a RESULT saying so, not a disconnect.
- **LK-16.** A Rust test drives the listener with a fake birdcall: handshake, audio from a WAV file, a gap, a stall and a wrong secret. The firmware has a desktop test for encoding and decoding frames.

## 10. Shoebill requirements

Shoebill changes in seven places: the source model, capture, scoring, storage, the API, the UI, and new plumbing for Bluetooth and firmware.

`docs/UI-PLAN.md` says capture, pipeline, worker and rules stay untouched. That rule was for the UI rebuild. This work changes `capture.rs`, `pipeline.rs` and `rules.rs` on purpose. The Python worker and its protocol do not change.

### Sources

- **SB-1.** A source has an ID, a kind (built-in or birdcall), a name and an on/off state. A birdcall also has a device ID, a pairing secret, its last address, its firmware version and its last health report.
- **SB-2.** Sources live in `shoebill.db`. The pairing secret is readable only by the shoebill user and is never returned by the API.
- **SB-3.** On first start after the upgrade, shoebill creates source 1, the built-in microphone, from today’s `capture.device`, `capture.channels` and `capture.command`.
- **SB-4.** `capture.enabled = false` still means web-only mode: no source runs at all.
- **SB-5.** Extra command sources can be declared in the config file for testing, each with a name, a command and a channel count. They are how this work is developed and tested without hardware.
- **SB-6.** A new setting, `detection.max_sources`, defaults to 2. Turning on one more is refused with the message in section 6.

### Capture

- **SB-10.** Each source that is on has its own task, its own 75-second ring (7.2 MB each) and its own status: working or not, last error, last audio, level.
- **SB-11.** Command sources gain a stall watchdog. If no audio arrives for 10 seconds, the child is killed and restarted. This closes the gap that exists today.
- **SB-12.** Birdcall sources are fed by the link listener in section 9.
- **SB-13.** Turning a source off stops its task and frees its ring. For the built-in microphone, the `arecord` child exits and the device is released.
- **SB-14.** `/api/live` takes a source. Audio is prepared only for the source someone is watching.

### Scoring

- **SB-20.** One worker, as now. The pipeline takes the next ready chunk from each source in turn, so no source starves.
- **SB-21.** The falling-behind rule applies per source: skip to now and count what was skipped. `dropped_chunks` in status stays as the total, with a count per source beside it.
- **SB-22.** When the last scoring time multiplied by the number of sources passes 80% of the chunk length, record an event and show “This device is struggling to keep up” on the Microphones page.
- **SB-23.** Cross-source merging lives in `src/rules.rs`, with tests. When a bird is saved from one source, a hit for the same bird from another source within one chunk length is recorded as an extra hearer. It creates no second row and no second clip.
- **SB-24.** The first source to be saved owns the row and the clip. The clip is cut from that source’s ring.
- **SB-25.** Clip file names stay unique. Today’s pattern is name, confidence, date and time, so two rows in the same second must not collide.
- **SB-26.** Rejections and “what it’s hearing” are kept per source.

### Storage

- **SB-30.** `birds.db` is not changed in any way.
- **SB-31.** `shoebill.db` gains a `sources` table and a table linking a detection to each source that heard it, with that source’s confidence. It refers to a detection the same way the rest of shoebill does: by the row ID `insert_detection` returns.
- **SB-32.** A detection with no link is treated as heard by source 1.
- **SB-33.** `rejections` and `events` gain an optional source column, added with the add-column-if-missing pattern already in `src/db.rs`.
- **SB-34.** A removed source is kept and marked removed, so old detections still show its name.
- **SB-35.** Deleting a detection deletes its links.

### API

New routes sit behind sign-in like the others. Response types go in `src/web/screens.rs` so the TypeScript is generated.

| Route | Purpose |
| --- | --- |
| `GET /api/sources` | Every source with its status |
| `PUT /api/sources/{id}` | Rename, turn on or off, set gain |
| `DELETE /api/sources/{id}` | Remove. Tells a linked birdcall to forget |
| `POST /api/sources/{id}/find` | Blink its light |
| `POST /api/sources/{id}/update` | Start a firmware update |
| `POST /api/sources/pair/start` | Begin looking for birdcalls |
| `GET /api/sources/pair` | Pairing state and birdcalls found |
| `POST /api/sources/pair/choose` | Pick one; it shows a steady light |
| `POST /api/sources/pair/confirm` | User saw the light; send name and details |
| `POST /api/sources/pair/cancel` | Stop |

- **SB-40.** `/api/status` gains a `sources` list. Its existing `capture` block keeps its shape and reports source 1, so nothing breaks part-way through the work.
- **SB-41.** `/api/events` gains a `source` event, sent whenever a source’s state changes.
- **SB-42.** Detection responses gain the list of sources that heard them. The species list accepts a source filter.

### UI

- **SB-50.** Build section 6. New views sit beside `LocalBirds.svelte` and use the same slide-in pattern.
- **SB-51.** `Live.svelte` and `Device.svelte` read `status.capture` today. Move them to the sources list.

### Bluetooth helper

- **SB-60.** Build the helper in section 8. Shoebill calls it the way `src/setup.rs` calls the Wi-Fi helper: off the async runtime, one operation at a time.
- **SB-61.** The deploy step adds a sudo rule for that one wrapper. Do not rely on the broad sudo access the `birdnet` user currently has on this Pi.
- **SB-62.** Test it against a fake, as `tests/wifi_test.py` does with `tests/fake-nmcli`.

### Firmware store and updates

- **SB-70.** Firmware images live in `paths.data_dir/firmware/` with a manifest: version, size, SHA-256 and protocol version. `shoebill firmware add FILE` installs one. Shoebill never downloads firmware from the internet.
- **SB-71.** An update is offered when the stored version is newer than the one a birdcall reports.
- **SB-72.** One birdcall updates at a time. The outcome, including a rollback, is recorded as an event and shown on its page.
- **SB-73.** `make birdcall-release` builds, signs and writes the manifest. The signing key stays on the build machine.

### Command line and docs

- **SB-80.** `shoebill check` prints PASS, WARN or FAIL lines per source. `shoebill sources` lists them.
- **SB-81.** `shoebill selftest` still passes with the same three values.
- **SB-82.** Update `docs/HANDOFF.md`, `docs/FEATURE-MAP.md`, `docs/UI-PLAN.md` and `README.md`. Add `birdcall/README.md` and `birdcall/PROTOCOL.md`.

## 11. Security and privacy

The design trusts the home network and adds three protections on top: a pairing secret, signed firmware, and a root helper that keeps Wi-Fi passwords away from the web server.

| Risk | Defence | What stays open |
| --- | --- | --- |
| The Wi-Fi password leaks during pairing | Encrypted Bluetooth exchange; the steady-light check; only the root helper handles the password | None known within this design |
| A stranger’s device feeds audio into shoebill | The link needs the pairing secret | A device already on the network that can hijack an open connection |
| Someone on the network commands a birdcall | A birdcall accepts no incoming connections, and checks shoebill’s proof before obeying | Same as above |
| Malicious firmware | Signature checked on the device; the key is never on a shoebill | Anyone holding the birdcall can reflash it over USB |
| Audio is overheard | The Wi-Fi network’s own encryption | Anyone already on the network can read the stream |
| A birdcall is stolen | Nothing in this version | Its flash holds the Wi-Fi password unencrypted |

- **Voices.** Microphones in a garden pick up people. Shoebill’s existing `privacy_threshold` applies to every source. A birdcall stores no audio; clips exist only on shoebill.
- **Stolen birdcall.** The Remove confirmation should say that a birdcall which is lost or stolen still knows the Wi-Fi password, and that changing the password is the fix.
- **No eFuses.** Hardware Secure Boot and flash encryption are off (FW-5). They would close the last two rows, but they are irreversible.
- **Signing scheme.** Espressif’s Secure Boot guide for the ESP32-C5 advises the RSA scheme over ECDSA because of a hardware issue ([Secure Boot v2](https://docs.espressif.com/projects/esp-idf/en/v6.0.3/esp32c5/security/secure-boot-v2.html), [advisory AR2026-006](https://documentation.espressif.com/AR2026-006_Security_Advisory_Concerning_ECDSA_Secure_Boot_Issue_in_ESP32-H2_ESP32-C5_ESP32-C61_ESP32-P4_EN.html)). ESP-IDF can check app signatures during an update without hardware Secure Boot (the CONFIG\_SECURE\_SIGNED\_APPS\_NO\_SECURE\_BOOT option); the first image must then be signed too. Confirming that this path writes no eFuses is part of S7. The agent must read both pages before choosing how FW-42 is met.

## 12. Verify first

Eight things must be shown on real hardware before the feature work is worth doing. They are ordered so the cheapest and most likely to change the design come first.

| # | Question | How to check | Pass |
| --- | --- | --- | --- |
| S1 | Does Bluetooth work on this Pi alongside listening? | `rfkill list`, `bluetoothctl show`, `systemctl is-active bluetooth`; then a 60-second Bluetooth scan while shoebill listens | Adapter present and unblocked; `dropped_chunks` stays 0; no new `brcmf` errors in `dmesg`; Wi-Fi stays connected |
| S2 | Does a pairing helper fit in memory? | Run a prototype that scans and connects while the worker is scoring | No out-of-memory kill; at least 60 MiB still available |
| S3 | Does the C5 capture cleanly while streaming? | Capture and filter on the bench, stream 10 minutes over Wi-Fi to a desktop | Zero overruns; a 1 kHz tone shows as one clean peak; no clicks by ear |
| S4 | Do Bluetooth pairing and Wi-Fi streaming fit in one image? | Pair, shut Bluetooth down, stream | Streams for 10 minutes; free internal memory recorded |
| S5 | Can the Pi Zero score two sources? | Add a second command source that plays a recording; run one hour | `dropped_chunks` 0; scoring time and memory recorded |
| S6 | Does update with rollback work? | Update to a good image, then to one built never to link | Good image stays; bad image reverts within 3 minutes |
| S7 | Which signing option works without eFuses? | Read the Secure Boot guide and advisory in section 11; test on the board | Altered image refused; no eFuse written |
| S8 | Does the link hold at the intended spot? | One hour at the spot the owner picks | Zero gaps; signal recorded |

### Risks

- **Scoring budget.** One chunk takes 4.18 s of every 15. Two sources use more than half the budget. If S5 fails, the levers are a longer chunk, XNNPACK on at a memory cost, or a larger host.
- **The Pi’s radio.** `docs/HANDOFF.md` records firmware scan stalls on this Wi-Fi chip. Bluetooth shares it. If S1 fails, pairing needs a USB Bluetooth adapter or the phone-hotspot fallback in Open questions.
- **Memory on the Pi.** About 143 MiB is available. Each extra ring costs 7.2 MB and a Python Bluetooth helper could cost tens more while it runs.
- **Build host.** The firmware toolchain has not been tried on the aarch64 build machine.
- **Reference drift.** BirdNETMic’s capture quirks were seen on ESP-IDF 5.5. A different release may behave differently, which is why FW-2 pins one.

## 13. Milestones

Six milestones, each merged by pull request and each with checks that can be run. Putting a build on the live Pi is a separate, staged step with a rollback, as `docs/HANDOFF.md` describes.

### M0. Prove the risky parts

No product code is merged. Results go in `docs/HANDOFF.md`.

- [ ] S1 and S2 run on the Pi, with the owner watching
- [ ] S3 and S4 run on a bench birdcall
- [ ] The firmware toolchain builds a blank project on the build machine
- [ ] Owner has confirmed or changed A1 to A9

### M1. Sources in shoebill, no birdcall needed

- [ ] An install with one microphone upgrades with no action, and detections continue
- [ ] `birds.db` has the same schema before and after
- [ ] The Microphones page lists the built-in microphone with a working toggle
- [ ] Off leaves no `arecord` process; on resumes listening within 5 seconds
- [ ] A second, test-only command source scores beside the first for one hour with `dropped_chunks` at 0 (S5)
- [ ] Freezing a command source’s child is flagged within 10 seconds, and it is restarted
- [ ] New detections show “Heard by”; old ones show the built-in microphone
- [ ] Merge-rule tests pass, `cargo test` passes, and the parity self-test values are unchanged

### M2. A birdcall streams

Wi-Fi details and the secret are set over the USB serial console. That path is for development and is compiled out of release builds.

- [ ] Ten minutes on the desk with zero overruns and zero gaps
- [ ] A recording of a local bird played near the birdcall is saved by shoebill and labelled with the birdcall’s name
- [ ] Pulling the birdcall’s power is flagged within 10 seconds
- [ ] Restoring power, or restarting shoebill, resumes audio with no one touching anything
- [ ] A wrong secret is refused and recorded once
- [ ] The fake-birdcall test runs in `cargo test`
- [ ] The filter’s desktop test passes

### M3. Pairing from the UI

- [ ] A Fresh birdcall is added from a phone browser, with no Wi-Fi typing, in under two minutes
- [ ] Every failure in section 6 has been caused on purpose, shows its message, and leaves the birdcall Fresh
- [ ] Remove returns the birdcall to Fresh; so does the 10-second hold
- [ ] Placement mode updates level and signal about once a second
- [ ] Pairing is refused cleanly while the Wi-Fi setup hotspot is up
- [ ] `dropped_chunks` stays 0 on the built-in microphone during pairing
- [ ] The helper test shows the web server never receives the system’s Wi-Fi password

### M4. Updates

- [ ] An update started from the UI installs a newer signed image, and audio resumes
- [ ] An image that cannot link rolls back by itself, and the UI says so (S6)
- [ ] An unsigned or altered image is refused (S7)
- [ ] Cutting power mid-update leaves the old firmware running
- [ ] The flash layout is documented and marked frozen

### M5. Finish

- [ ] Microphone filter on Species and source picker on Live
- [ ] 24 hours with two sources on: 0 dropped chunks, no restarts, gaps counted
- [ ] One hour at the owner’s chosen spot (S8)
- [ ] Current draw, CPU share, memory and scoring time are recorded
- [ ] All docs in SB-82 are updated

### After this PRD

Sleep schedules and solar power, link encryption, a gain control in the UI, statistics per microphone, and more sources on a larger host.

## 14. Working rules and reference

`AGENTS.md` and `docs/HANDOFF.md` still apply in full. The rules below are the ones this work is most likely to strain, plus a few new ones.

### Rules

- **The Pi is the production device.** Anything on it that touches Bluetooth or the radio is done while the owner can watch, with a rollback written down first.
- **`birds.db` keeps BirdNET-Pi’s layout.** Source data goes in `shoebill.db`.
- **Decisions live in `src/rules.rs`**, each with a test. That includes the cross-source merge.
- **The worker is untouched.** The parity values must not move.
- **UI text is for a non-developer.** No “BLE”, “TCP”, “OTA”, “provisioning” or “firmware slot” on screen.
- **API types go in `src/web/screens.rs`.** Commit the generated TypeScript; never edit it by hand.
- **Large reads run off-thread** through `Db::read`.
- **No eFuses, ever, without the owner’s written go-ahead.**
- **The signing key is never in the repo, on a shoebill, or in a log.**
- **Take from BirdNETMic only what the table below lists.** Keep its notices, and list it in `birdcall/THIRD_PARTY.md`.
- **Ask the owner before** adding packages to the Pi, opening a port other than `link.listen`, or departing from a default in the Decisions table.
- **Report measurements** in `docs/HANDOFF.md`, as earlier stages did.
- **Work on branches** and open pull requests against `main` in `IMUR/shoebill`.

### Wiring

| Module pin | Label | XIAO pad | Chip pin |
| --- | --- | --- | --- |
| 1 | 3.3V | 3V3 |  |
| 2 | GND | GND |  |
| 3 | NC | Not connected |  |
| 4 | L/R | GND (left slot) |  |
| 5 | CLOCK | D3 | GPIO7 |
| 6 | DATA | D2 | GPIO25 |

- This is BirdNETMic’s pin map, which is known to boot and capture with this microphone.
- GPIO7 and GPIO25 are boot-strapping pins on the ESP32-C5, as are GPIO26, GPIO27 and GPIO28 ([Espressif dev kit guide](https://documentation.espressif.com/esp-dev-kits/en/latest/esp32c5/esp32-c5-devkitc-1/user_guide.html)). If a board fails to start with the microphone attached, look here first.
- On the board: Boot button on GPIO28; user LED on GPIO27, lit when low; battery voltage on GPIO6, enabled by GPIO26.

### What to read in BirdNETMic

Repository: [Sukecz/esp32-birdnet-mic](https://github.com/Sukecz/esp32-birdnet-mic), version 2.08, commit `702a18d`, MIT licence. Paths are under `esp32-birdnet-mic/` unless noted.

| File | Use |
| --- | --- |
| `PdmFilter.h` | Take as is. Keep the licence notice and the credit in its first line |
| `PdmCapture.h` | Take: word framing and stride detection |
| `AudioCapture.cpp` | Read the PDM parts for the driver settings; do not take the file |
| `MicrophoneProfiles.h` | Read for the default gain and CPU speed |
| `tests/pdm_filter_test.cpp` (repo root) | Port as the filter’s desktop test |
| `CHANGELOG.md`, entries 1.30 to 1.36 | Read for the C5 memory findings |

### Sources

- [Seeed XIAO ESP32-C5 wiki](https://wiki.seeedstudio.com/xiao_esp32c5_getting_started/): board specification and pin map
- [Infineon IM73D122 datasheet](https://www.infineon.com/assets/row/public/documents/30/49/infineon-im73d122-datasheet-en.pdf): microphone
- [Espressif I2S guide for ESP32-C5](https://docs.espressif.com/projects/esp-idf/en/stable/esp32c5/api-reference/peripherals/i2s.html): raw PDM only on receive
- [Espressif provisioning migration guide](https://docs.espressif.com/projects/esp-idf/en/v6.0/esp32/migration-guides/release-6.x/6.0/provisioning.html) and the [`network_provisioning` component](https://components.espressif.com/components/espressif/network_provisioning)
- [Espressif Secure Boot v2 for ESP32-C5](https://docs.espressif.com/projects/esp-idf/en/v6.0.3/esp32c5/security/secure-boot-v2.html) and [advisory AR2026-006](https://documentation.espressif.com/AR2026-006_Security_Advisory_Concerning_ECDSA_Secure_Boot_Issue_in_ESP32-H2_ESP32-C5_ESP32-C61_ESP32-P4_EN.html)
- Shoebill: `AGENTS.md`, `docs/HANDOFF.md`, `docs/UI-PLAN.md`, `src/capture.rs`, `src/pipeline.rs`, `src/db.rs`, `src/setup.rs`, `deploy/wifi.py` at commit `52a9e75`

## 15. Open questions

Seven questions are for the owner and six are for the agent to answer with evidence.

### For the owner

1. Are defaults A1 to A9 in the Decisions table right? A1 (C++ on ESP-IDF), A3 (the birdcall calls shoebill) and A5 (one detection, many hearers) shape the most code.
2. Does a birdcall need to listen overnight? The answer sets how soon a sleep schedule matters and how large a solar setup must be.
3. Who creates and keeps the firmware signing key, and where is its backup?
4. Is two microphones at once enough on the Pi Zero, or should a move to a larger machine be planned now?
5. When the first birdcall is added, should the built-in microphone turn off by default?
6. Once a birdcall is mounted outdoors, will its button still be reachable? If not, pairing must always finish before mounting, and Remove from the UI becomes the only reset.
7. If Bluetooth on the Pi proves unusable (S1), which fallback is acceptable: a USB Bluetooth adapter, or pairing through a temporary Wi-Fi network raised by the birdcall and joined from a phone?

### For the agent

1. Is Bluetooth present, unblocked and stable on this Pi (S1)?
2. Does the pinned ESP-IDF release build on the aarch64 build machine?
3. Which firmware signing option works on the ESP32-C5 without writing eFuses (S7)?
4. Does the duplicated-raw-word quirk still occur on the pinned release?
5. What share of the core does the filter really use at 160 MHz? BirdNETMic’s figure comes from an emulator.
6. Can a birdcall find shoebill by name on the owner’s network, or only by address?
