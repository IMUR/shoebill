# Shoebill feature & control map

**Purpose.** A complete inventory of what the old BirdNET-Pi system exposes (pages, levers, signals, actions), what the new shoebill build implements today, and how the pieces connect — so that retiring the old UI is a decision made against a list, not from memory.

**Sources.** BirdNET-Pi commit `88985a3a` (`homepage/views.php`, `scripts/*.php`, `birdnet.conf`, systemd units) and shoebill `2196ab2` (`src/web.rs`, `src/config.rs`, `src/rules.rs`, `web/src/`). Device state as of 2026‑12‑17 evening (stage 2 running).

**Legend.** ✅ in shoebill · ⚠ partial / different · ❌ absent · 🚫 retired by stage 2 (backend gone)

---

## 1. Pages (old UI) → shoebill

| Old page / view | What it did | Shoebill | Notes |
|---|---|---|---|
| **Overview** | Today's species with photos, counts, last-heard, recent detections | ✅ **Today** | No photos. Species list + detections + paging by day. |
| **Today's Detections** | Chronological list, play clip, spectrogram | ✅ **Today → Detail** | Spectrogram drawn in-browser from audio (no PNG). |
| **Recordings** | Browsable folder of all extracted clips | ✅ via `/clips/` | File browsing per day/species through the UI. |
| **Spectrogram** | Live scrolling spectrogram + "what it's hearing" | ✅ **Live** | WebSocket PCM, FFT in browser. Needs a browser open. |
| **Streamlit / Species Stats / Daily Charts** | Charts: species over time, daily counts, best recordings | ❌ | Streamlit service was off on this device. |
| **Weekly Report** | Apprise summary | ❌ | |
| **Tools → Settings** | Core detection settings | ✅ **Settings** | See §3. |
| **Tools → Advanced** | ~35 more settings | ⚠ | Subset in Settings; rest in `shoebill.toml` only. |
| **Tools → Services** | Start/stop/disable each service | ❌ | Shoebill is one service; the model is internal. |
| **Tools → System Controls** | Reboot, shutdown, update, clear all data | ❌ | Deliberately not in the UI. |
| **Tools → System Info** | phpSysInfo | ⚠ | `/api/system`: memory, disk, temp, load — in Activity → Device details. |
| **Tools → View Log** | Live log tail (gotty) | ⚠ | Activity tab: events + detections, not raw logs. `journalctl` still works. |
| **Tools → Web Terminal** | Browser shell | ❌ | Security choice. |
| **Tools → File Manager** | Browser file manager | ❌ | |
| **Tools → Database Maintenance** | Adminer | ❌ | `birds.db` is plain SQLite; use `sqlite3`. |
| **Tools → Species Management** | Combined exclude / whitelist / include / custom | ⚠ | Star / Ignore / Add per bird. **No include list** (see §4). |
| **Tools → Excluded Species List** | Text list | ✅ Ignore | |
| **Tools → Whitelist Species List** | Text list | ✅ Add | |
| **Tools → Included / Custom Species List** | "Only these birds" | ❌ | Imported as favorites; not a filter. |
| **Tools → Backup & Restore** | DB + clips archive | ❌ | `backup_data.sh` still on disk but its UI is gone with PHP. |
| **Kiosk** | Full-screen display view | ❌ | Relevant to the Whisplay LCD goal. |
| **Live Audio Stream** | Icecast stream of the mic | ⚠ | Replaced by WebSocket PCM (`/api/live`), no Icecast. |

---

## 2. Signals — what the system observes

| Signal | Old | Shoebill | Where it surfaces |
|---|---|---|---|
| Raw mic audio | arecord → WAV files on disk | arecord → **RAM ring buffer (75 s)**, no files | Live tab, clip cutting |
| Per-3 s-slice species scores | Python, top-10 | Python worker, top-10, **identical values** | `/api/hearing`, Live |
| Confidence per slice | `CONFIDENCE` cutoff | `detection.confidence` | Saved vs dropped |
| Human-voice presence | privacy rule | **same rule**, neighbours too | Drops slice |
| Expected-here list | location model, 246 species here | same, `/api/location/preview` | `not_local` rejections |
| Mic level | none | `level_db`, `silent_seconds` | Activity → Device details |
| Scoring latency | none | `last_score_ms`, `peak_mb` | Device details |
| Dropped chunks | none | `dropped_chunks` | `/api/status` |
| **Rejected hits** | **not stored** | ✅ **stored 30 days with reason** | Ignored tab |
| Capture gaps | none | marked; no chunk straddles a gap | internal |

---

## 3. Levers — settings and where they live

### Detection

| Lever | Old (`birdnet.conf`) | Shoebill | UI? |
|---|---|---|---|
| Confidence cutoff | `CONFIDENCE` 0.7 | `detection.confidence` | ✅ Settings |
| Sensitivity | `SENSITIVITY` 1.25 | `detection.sensitivity` | ✅ |
| Overlap | `OVERLAP` 0.0 | `detection.overlap` | ✅ |
| Chunk length | `RECORDING_LENGTH` 15 | `detection.chunk_seconds` 15 | ✅ (applies live) |
| Privacy threshold | `PRIVACY_THRESHOLD` 0 | `detection.privacy_threshold` | ✅ |
| Model | `MODEL` V2.4 FP16 | fixed to V2.4 FP16 | — |
| Location | `LATITUDE`/`LONGITUDE` | `location.latitude/longitude` | ✅ |
| Place name | none | `location.name` | ✅ |
| Occurrence threshold | `SF_THRESH` 0.03 | `location.threshold` | ✅ |
| Meta model version | `DATA_MODEL_VERSION` 1 | `location.meta_model_version` | toml |
| Week mapping | ISO (implicit) | `location.week_scale` iso / birdnet48 | toml — **decision pending** |
| Species occurrence UI | `RARE_SPECIES_THRESHOLD` etc. | — | ❌ |
| Language | `DATABASE_LANG` | `site.language` | toml |

### Capture

| Lever | Old | Shoebill | UI? |
|---|---|---|---|
| Device | `REC_CARD` whisplaysound | `capture.device` | toml |
| Channels | `CHANNELS` 2 | `capture.channels` | toml |
| Capture command | — | `capture.command` (test hook) | toml |
| RTSP stream(s) | `RTSP_STREAM` | — | ❌ |

### Worker (new in shoebill — no old equivalent)

| Lever | Shoebill | UI? |
|---|---|---|
| XNNPACK | `worker.xnnpack` (**false** on this device) | toml |
| Threads | `worker.threads` 0 (auto) | toml |
| Python | `worker.python` → BirdNET-Pi venv | toml |

### Clips

| Lever | Old | Shoebill | UI? |
|---|---|---|---|
| Format | `AUDIOFMT` mp3 | `clips.format` mp3 (ffmpeg) | toml |
| Length | `EXTRACTION_LENGTH` 6 | `clips.length_seconds` 6 | toml |
| Mono/stereo | stereo file | **mono**, cut from RAM across boundaries | — |
| Spectrogram PNG | written by sox | **not written** (drawn in UI) | — |
| Frequency shift | `FREQSHIFT_*` (bat mode) | — | ❌ |

### Storage

| Lever | Old | Shoebill | UI? |
|---|---|---|---|
| DB path | `~/BirdNET-Pi/scripts/birds.db` | `paths.birds_db` **same file** | — |
| Clips dir | `EXTRACTED` | `paths.clips_dir` **same** | — |
| Journal mode | delete | `storage.wal` true → **WAL** | toml |
| Disk purge | `FULL_DISK` / `PURGE_THRESHOLD` | — | ❌ **gap** (470 GB, 2% used) |
| Max files per species | `MAX_FILES_SPECIES` | — | ❌ |

### Web / auth

| Lever | Old | Shoebill | UI? |
|---|---|---|---|
| Port | Caddy :80 | `server.listen` :8090 | toml |
| HTTPS | — | `server.https_listen` :443, cert/key paths | toml |
| Public URL | `BIRDNETPI_URL` | `server.public_url` https://birds.shoes | toml |
| HTTP→HTTPS redirect | — | `server.redirect_http` true | toml |
| Password | `CADDY_PWD` (Caddy bcrypt + PHP compare) | `auth.password` **plaintext**, 0600 | ❌ no UI |
| Colour scheme / custom image | `COLOR_SCHEME`, `CUSTOM_IMAGE` | — | ❌ |

### Notifications

| Lever | Old (Apprise, 90+ targets) | Shoebill | UI? |
|---|---|---|---|
| Provider | Apprise | one **ntfy / webhook URL** | ✅ Settings |
| Per detection / new species / daily | 3 flags | `favorites_only` | ✅ |
| Min seconds between (per species) | ✅ | `min_seconds_between` (global) | ✅ |
| Weekly report | ✅ | — | ❌ |

### External sharing

| Lever | Old | Shoebill |
|---|---|---|
| BirdWeather upload | `BIRDWEATHER_ID` | ❌ (off in both) |
| Heartbeat ping | `HEARTBEAT_URL` | ❌ |
| Flickr photos | `FLICKR_API_KEY` | ❌ |
| Auto-update | `AUTOMATIC_UPDATE` | ❌ |

### Operational (old UI buttons with no shoebill UI)

Reboot · Shutdown · Update BirdNET · Clear all data · Dump logs · Restart/stop services · Backup · Restore. All still possible over SSH; none from the browser.

---

## 4. Rules — how a sound becomes a row

**Both systems, same order:**

1. slice score < confidence → not a detection
2. human voice in slice or neighbour → dropped
3. bird **ignored** → rejected
4. bird **not expected here** and not **added** → rejected
5. else → **kept** → row in `birds.db` + clip

**Precedence:** ignored beats added (old: exclude beat whitelist).

**Difference:** the old **include list** ("only these birds") has no equivalent. Imported include entries become favorites; favorites **filter the view and gate notifications, never what is kept**.

**Difference:** shoebill **will not score anything until the location list has loaded**; the old system treated an empty list as "keep everything".

**Difference:** rejected hits are **recorded** (30 days) in shoebill and visible under Ignored; the old UI had no record of what it dropped.

---

## 5. Actions — what a person can do from the UI

| Action | Old | Shoebill |
|---|---|---|
| Play a clip | ✅ | ✅ (Range requests) |
| See a spectrogram | ✅ PNG | ✅ canvas |
| Star / favorite a species | — | ✅ |
| Ignore a species | text list | ✅ with Undo |
| Add a non-local species | text list | ✅ with Undo |
| Delete a detection | Adminer | ✅ (removes row + clip) |
| Change settings | form → `birdnet.conf` | form → `shoebill.toml`, applies live |
| Live spectrogram | ✅ | ✅ |
| Live audio | Icecast | WebSocket PCM |
| Browse by day | ✅ | ✅ |
| Search / add bird | text | ✅ autocomplete |
| Use current location | — | ✅ (HTTPS only) |
| Everything in "Operational" above | ✅ buttons | ❌ SSH only |

---

## 6. Process / service map

| Component | Old | Shoebill |
|---|---|---|
| Capture | `birdnet_recording.service` → arecord → files | inside `shoebill` → arecord → RAM |
| Analysis | `birdnet_analysis.service` (Python, librosa) | `shoebill_worker.py` child (numpy + tflite only) |
| Web | Caddy + PHP-FPM | axum inside `shoebill` (Rust) |
| Live audio | Icecast + livestream.sh | WebSocket inside `shoebill` |
| Charts | Streamlit | — |
| Log viewer | gotty | — |
| Terminal | gotty | — |
| DB | SQLite `birds.db` | **same file**, + `shoebill.db` (stars, ignores, rejections, events) |

**On the device now (stage 2):** `shoebill` active+enabled; `birdnet_recording`/`birdnet_analysis`/`icecast2` stopped+disabled; `caddy` active+enabled (old UI, port 80) until stage 3.

---

## 7. Gaps before retiring the old UI

Ordered by what actually loses capability the moment Caddy stops:

1. **Backup & restore** — no replacement at all. `birds.db` + clips are the only copy.
2. **Disk purge** — clips accumulate forever. Not urgent (470 GB), but unbounded.
3. **Species stats / charts** — historical views gone.
4. **Operational buttons** (reboot, services, logs) — SSH only.
5. **Include list** — a real filtering mode with no equivalent.
6. **Weekly report** — gone.
7. **PNG spectrograms** — old recordings keep theirs; new ones have none on disk.
8. **Password change from UI** — toml only.
9. **Kiosk** — matters for the Whisplay LCD direction.

Everything else in §1 either has a direct replacement or was already off on this device.

---

## 8. API quick reference (shoebill)

```
GET  /api/status              mode, listening, problem, counts, worker, pipeline
GET  /api/day?date=           species, detections, ignored, prev/next
GET  /api/days                days with detections
GET  /api/birds/search?q=     autocomplete
POST /api/birds/star|ignore|add   {sci, on}
PUT  /api/birds/state         exact set (Undo)
DELETE /api/detections/{id}   row + clip
GET/PUT /api/settings         editable settings
GET  /api/location/preview    expected count for coords
GET  /api/activity            events merged with detections
GET  /api/system              memory, disk, temp, load
GET  /api/hearing             last scored chunk
GET  /api/events              SSE stream
GET  /api/live                WebSocket PCM
GET  /clips/…                 clip files
```

Auth: HTTP Basic (`birdnet`), session cookie after login; all routes 401 without it.
