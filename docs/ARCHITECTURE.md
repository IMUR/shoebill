# Architecture

## Processes

**`shoebill`** (Rust, tokio) runs these tasks in one process:

| Task | File | Job |
|---|---|---|
| capture | `src/capture.rs` | Runs `arecord` as a child, reads raw PCM from its stdout, averages the channels to mono, pushes into the ring buffer, and (only while a browser is watching) low-pass filters and halves the rate for the live stream. Restarts the child if it ends. |
| pipeline | `src/pipeline.rs` | Cuts the ring into chunks, sends each to the worker, applies the rules, writes rows, clips, events and notifications. |
| species | `src/pipeline.rs` | Keeps the "expected here" list current for the place, threshold and week. |
| worker link | `src/worker.rs` | Owns the Python child; one request at a time; restarts it if it dies or hangs. |
| web | `src/web.rs` | API, SSE, WebSocket, clip files, embedded UI, login. |

**The worker** (`worker/shoebill_worker.py`) is deliberately dumb: it loads the two TFLite models and answers three requests over stdin/stdout. It imports only `numpy` and a TFLite runtime (`tflite_runtime`, then `ai_edge_litert`, then `tensorflow`), not librosa. Audio arrives as 48 kHz mono 16-bit, so no resampling is needed.

## Audio path

- Ring buffer: the last 75 s of mono 48 kHz audio in RAM, addressed by absolute sample number (`src/app.rs`).
- Chunks: `detection.chunk_seconds` (default 15), back to back. Inside a chunk the worker splits 3 s slices with `detection.overlap`, exactly as BirdNET-Pi's `splitSignal`.
- If scoring falls more than three chunks behind, the pipeline skips to now and counts the skipped chunks (`dropped_chunks` in `/api/status`).
- When capture restarts, a gap is marked so no chunk mixes audio from before and after it.
- Clips are cut from the ring around the slice (`clips.length_seconds`, default 6, centred), so unlike BirdNET-Pi they can reach across a chunk boundary. Written as wav directly, or mp3/ogg through `ffmpeg`.
- Live audio: 16-bit mono at 24 kHz over a WebSocket, about 384 kbit/s, no codec. The browser draws the spectrogram from those samples with its own FFT and can play them.

## The rule

`src/rules.rs`, applied to each of a slice's top ten scores:

1. below `detection.confidence` → not a detection
2. the slice, or the one before or after it, had a human voice near the top → dropped (BirdNET-Pi's privacy rule)
3. the bird is **ignored** → rejected, reason `ignored`
4. a location list exists, the bird is not on it, and it has not been **added** → rejected, reason `not_local`
5. otherwise → kept

Stars never affect what is kept. They filter the view and gate notifications.

Compared with BirdNET-Pi: its exclude list is *ignored*, its whitelist is *added*, and its include list ("only these") has no equivalent. Ignored beats added, as exclude beat whitelist.

The pipeline will not score anything until the location list has loaded, because an empty list would let every bird through.

## Storage

**`birds.db`** — detections, in BirdNET-Pi's exact layout, used in place:

```sql
CREATE TABLE detections (Date DATE, Time TIME, Sci_Name VARCHAR(100) NOT NULL, Com_Name VARCHAR(100) NOT NULL,
  Confidence FLOAT, Lat FLOAT, Lon FLOAT, Cutoff FLOAT, Week INT, Sens FLOAT, Overlap FLOAT, File_Name VARCHAR(100) NOT NULL);
```

When shoebill is the writer it switches the file to WAL (turn off with `storage.wal = false`). In web-only mode it never changes the journal mode. Rows are addressed by `rowid`.

**`shoebill.db`** (in `paths.data_dir`) — what the old layout has no room for:

```sql
birds(sci PRIMARY KEY, starred, ignored, added, updated)   -- only birds you have touched
rejections(id, date, time, sci, com, confidence, reason)   -- pruned after 30 days
events(id, ts, kind, text, detail)                         -- the Activity log, last 2000
```

**Clips** — `<clips_dir>/By_Date/<date>/<Common_Name>/<Common_Name>-<pct>-<date>-birdnet-<time>.<ext>`, the same naming BirdNET-Pi uses. shoebill does not write the `.png` spectrograms the old UI shows; the new UI draws them from the audio.

**Config** — `shoebill.toml`. The Settings page rewrites it (atomically, mode 0600). Place, threshold, cutoff, sensitivity, overlap and chunk length apply without restarting anything.

## API

All JSON. With `auth.password` set, every route needs HTTP Basic; a successful login also sets a session cookie so WebSockets work in browsers that do not send Basic credentials on them.

HTTPS (`src/tls.rs`) is optional: with `server.https_listen`, `tls_cert` and `tls_key` set, the same router is served over TLS (rustls) on that address, the certificate files are re-read when they change, the session cookie is marked `Secure`, and the plain-HTTP listener answers with a 307 to `server.public_url` unless `server.redirect_http` is false. If HTTPS cannot start, plain HTTP keeps serving.

| Route | |
|---|---|
| `GET /api/status` | mode, whether it is listening, the current problem if not, counts |
| `GET /api/day?date=YYYY-MM-DD` | one day: `species`, `detections`, `ignored`, neighbours for paging |
| `GET /api/days` | days that have detections |
| `GET /api/birds/search?q=` | autocomplete over every bird the model knows; expected and touched birds first |
| `POST /api/birds/star` `{sci,on}` | |
| `POST /api/birds/ignore` `{sci,on}` | `on:false` on a bird not expected here also marks it added |
| `POST /api/birds/add` `{sci}` | add (if not expected here) and star |
| `PUT /api/birds/state` `{sci,starred,ignored,added}` | set exactly; used for Undo |
| `DELETE /api/detections/{rowid}` | removes the row and its clip |
| `GET/PUT /api/settings` | the editable settings; PUT validates, saves and applies |
| `GET /api/location/preview?lat&lon&threshold` | how many birds would be expected |
| `GET /api/activity` | log entries merged with recent detections |
| `GET /api/system` | memory, disk, temperature, load, paths |
| `GET /api/hearing` | the last scored chunk (also pushed as an event) |
| `GET /api/events` | SSE: `detection`, `rejection`, `hearing`, `birds`, `settings`, `activity` |
| `GET /api/live` | WebSocket: one JSON hello (`{rate,format,channels}`), then binary PCM frames |
| `GET /clips/...` | clip files, with Range support |

## Worker protocol

One JSON line in, optionally followed by raw audio; one JSON line out.

```
{"op":"hello"}                                   -> {"ok":true,"runtime":"...","labels":6522,"xnnpack":true,"xnnpack_requested":true}
{"op":"warm"}                                    -> {"ok":true}            (load the main model now)
{"op":"species","lat":..,"lon":..,"week":..}     -> {"ok":true,"species":[["Sci name",0.95],...]}
{"op":"score","samples":N,"overlap":0,"sensitivity":1.25,"top":10,"privacy_threshold":0}
   + N*2 bytes s16le mono 48 kHz                 -> {"ok":true,"ms":..,"peak_mb":..,"slices":[{"start":0,"end":3,"human":false,"top":[["Sci name",0.91],...]}]}
```

`xnnpack` in the hello is what is actually in effect; `peak_mb` is the most memory the worker process has held.

Parity check: `shoebill selftest file.wav [--expect "Pica pica:0.9120,0.9316,0.8857"]` runs the worker once with the configured Python, model and XNNPACK setting and prints the scores, peak memory and time per 15 s of audio. It exits non-zero if the expected scores do not match (to within 0.002) or if XNNPACK was asked off and could not be turned off.

## Week numbers

`location.week_scale = "iso"` (default) passes the ISO calendar week to the location model, as BirdNET-Pi does. That model was trained on a 48-week year, and on this model weeks 49 to 53 return the same list as "no season" (246 species at the Santa Monica coordinates, against 133 to 163 in weeks 1 to 48). `"birdnet48"` maps the date to four weeks per month instead. It is off by default so results match the installation being replaced; whether it is the better choice has not been tested in the field.
