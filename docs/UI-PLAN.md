# The new UI: decisions, API and task list

**Update, 2026-12-24:** `gift-ui` implements the five sections (tasks 3–7) from the supplied phone and desktop designs on top of `github/ui-step2-foundation`. The placeholders are gone. See `HANDOFF.md` for the deployment and measurements. The numbered list below is the original plan. The gift build keeps the mockup's tinted silhouettes as the fallback and the existing notification settings; it does not add notes or a manual microphone restart. Local birds sends `starred: false` to `/api/birds/add` to preserve favorites and `on: false` to remove an addition.

**Update, 2026-12-25 (task 9, photographs):** built and deployed in 0.3.1. `src/photos.rs` fetches a bird's free lead picture from Wikipedia (metadata and licence from Commons) the first time it is asked, keeps the JPEG and a plain-text credit under `paths.data_dir/photos/`, and serves them from there. `GET /api/birds/photo?sci=` is `202` when a lookup starts, `204` while there is nothing to show, `200` with the image once saved; `&credit=1` answers with the credit. The `photo` event tells open pages. The device is the only thing that talks to Wikimedia; a phone only ever loads pictures from the device. A bird with no free picture keeps its silhouette. In the UI, `lib/photos.svelte.ts` holds one `SvelteMap` of object URLs (`$state(new Map())` does not notify a reader of a key that was missing when first read), `BirdPhoto` loads in an `$effect` and reads in a `$derived`, and the bird card's hero uses the `fill` prop with the credit under it.

This is the working plan for replacing shoebill's first UI (Today, Live, Settings, Activity) with the five-section design agreed on 2026-12-18. It is written so that someone with no other context can pick up the next task.

- **Source of truth for code:** `github.com/IMUR/shoebill`. Work on a branch, open a pull request.
- **UI work goes into the `new-ui` branch, not `main`.** Until every screen is built the UI is part old and part stand-in, so pull requests for tasks 3 to 10 target `new-ui`. It is merged into `main` once, after task 11. `main` keeps the first UI, complete and working.
- **Nothing here touches capture or scoring.** `src/capture.rs`, `src/pipeline.rs`, `src/worker.rs`, `src/rules.rs` and the Python worker stay as they are.
- **Nothing reaches the Pi from a pull request.** Deploying is a separate, staged step (see `docs/HANDOFF.md`).

## 1. Decisions

| Topic | Decision |
|---|---|
| Stack | Unchanged: Rust server, Svelte 5 UI embedded in it, Python scoring worker |
| UI language | TypeScript (the existing `.js` files get converted) |
| Existing views | Replaced, not patched |
| Photos | Wikipedia, fetched once per bird and cached on the device |
| Notifications | Not in the first build. The server-side ntfy/webhook setting stays as it is |
| Scope | All five sections |
| Mic error | A red `!` on the Settings menu item; Settings shows the problem and a Restart listening button |

Words used below: the **menu** is the main navigation (bottom bar on a phone, left drawer on a desktop). **Tabs** are the toggle row inside a page.

## 2. The screens

**Menu:** Species, Timeline, Collection, Stats, Settings. Collection carries a number when new birds wait to be confirmed. Settings carries a red `!` when the microphone is not being heard.

**Species** has three tabs: Activity (default), Live, Ignored.
- *Activity:* one row per bird across all days, most recently heard first. Controls on one slim row: a Sort dropdown (Recent, Most heard, A to Z) and a Favorites toggle. No date filter. A row shows, left to right: expand arrow, picture, common name with a small "last heard" time under it, then star and ignore buttons. Tapping anywhere but the two buttons expands the row. Expanded: the scientific name, the bird's newest detections (time, confidence bar, percent), and "Open bird card".
- *Live:* the scrolling spectrogram, the microphone level, and "what it is hearing" (the current scores, including ones below the cutoff). No state indicator.
- *Ignored:* birds you ignored, and birds heard but not expected here. A pin marks a bird on the local list, a plus marks one you added. Each has Unignore; for a bird not expected here, un-ignoring adds it to your birds.
- Tapping a detection opens the detection page: spectrogram, Play, Favorite, Open bird card, Delete.

**Timeline** has Day, Week, Month.
- *Day:* a grid, one row per bird, one column per hour, shaded by count. Tapping a cell shows the bird, hour and count, with a link to its card. Previous and next day.
- *Week:* seven columns, each a stack of that day's birds, most heard first (six, then "+n").
- *Month:* a calendar shaded by how busy each day was, with the day's top bird. Tapping a day opens it in Day.

**Collection:** every saved bird as a card, grey until you mark it seen, then in colour. Above the cards, the queue of new birds, each with "Seen" and "Later". A bird's card page: picture, names, seen toggle, first heard, times heard, best match, last heard, hours it is heard, best recording, Favorite, Ignore.

**Stats:** a 7 / 30 / 60 day range, three tiles (detections, species, busiest hour) and three charts: when each bird is heard (heat rows), most heard (bars), new birds over time (bars, with the list of arrivals).

**Settings:** as today, plus a "Local birds" entry ("View the list or add a bird") that slides to a sub-page: a search box over the list of birds expected here. Typing a bird that is not on the list offers Add. Device details and the event log sit under Settings (the old Activity view).

## 3. Rules the server follows

- An ignored bird is left out of every list and count, except the Ignored tab and its own card.
- The new-birds queue holds every bird first heard on or after the day this version first ran (`meta.queue_since` in `shoebill.db`), until you mark it seen or tap Later. An existing database therefore does not start with every bird in the queue.
- `birds.db` keeps BirdNET-Pi's table layout. Seen and Later live in `shoebill.db` (`birds.seen`, `birds.skipped`). An older shoebill binary still works with these columns present, so rolling back is safe.
- Star, ignore, add, seen and Later apply at once and are undone by sending `before` back to `PUT /api/birds/state`. Settings are edited as a working copy and saved.

## 4. The API for the new screens

All of it is in `src/web/screens.rs`. Every response is a Rust struct with a doc comment, and `cargo test` writes the same types as TypeScript to `web/src/lib/api/`. **Do not edit those files by hand**; change the struct, run `cargo test`, commit both.

| Call | For | TypeScript type |
|---|---|---|
| `GET /api/species` | Activity tab | `SpeciesList` |
| `GET /api/species/ignored` | Ignored tab | `IgnoredList` |
| `GET /api/birds/detections?sci=&limit=&offset=` | expanded row, card | `BirdDetections` |
| `GET /api/birds/card?sci=` | bird card | `BirdCard` |
| `GET /api/timeline/day?date=` | Day | `TimelineDay` |
| `GET /api/timeline/week?end=` | Week | `TimelineWeek` |
| `GET /api/timeline/month?month=YYYY-MM` | Month | `TimelineMonth` |
| `GET /api/collection` | Collection and its queue | `Collection` |
| `GET /api/stats?days=` | Stats | `Stats` |
| `GET /api/birds/local` | Settings > Local birds | `LocalBirds` |
| `POST /api/birds/seen {sci, on}` | Seen | `BirdChange` |
| `POST /api/birds/skip {sci, on}` | Later | `BirdChange` |
| `GET /api/detections/{id}` | a detection page opened from a link | `Detection` |
| `GET /api/status` → `queue` | the number on Collection | `Status` in `lib/types.ts` (by hand) |

Already there from the first UI and still used: `/api/status`, `/api/birds/star`, `/api/birds/ignore`, `/api/birds/add`, `/api/birds/search`, `/api/birds/state`, `/api/detections/{id}` (DELETE), `/api/settings`, `/api/location/preview`, `/api/system`, `/api/activity`, `/api/hearing`, `/api/events` (server-sent events), `/api/live` (WebSocket audio). These answer with untyped JSON. Their TypeScript types are written by hand in `web/src/lib/types.ts`, by whichever task first needs them (`Status` and the search result are there already).

The `birds` event (on `/api/events`) carries the bird's new choices: `{ sci, state }`. The shared store listens to it, so a change made on another phone shows up here too.

The microphone state for the Settings `!` is already in `/api/status`: `listening`, `problem`, and `capture.silent_seconds`.

**Speed.** Reads limited to a range of days use the Date index. The one read of the whole table (a line per bird) is kept in memory and updated in place when a detection is saved; see `SummaryCache` in `src/db/rollups.rs`. All of these run on a blocking thread and, when `birds.db` is in WAL mode, on their own read-only connection, so no page load can make the pipeline wait. Measured on a desktop with 315,000 rows: the whole-table read 0.2 s warm, a card for a bird with 75,000 rows 0.1 s, everything else a few milliseconds. **Not yet measured on the Pi** (task 8).

## 5. Working without a Pi

```sh
cargo build
target/debug/shoebill seed-demo --data-dir demo-data      # 60 days of made-up birds, recordings and a config
target/debug/shoebill run --config demo-data/shoebill.toml
cd web && npm ci && SHOEBILL=http://127.0.0.1:8090 npm run dev   # the UI with hot reload
```

The demo has every kind of row: favorites, seen and unseen birds, two birds in the queue, ignored birds of each kind, birds on the local list that were never heard, and birds that can be added. Recordings for the last three days play and draw a spectrogram. There is no microphone, so Live shows nothing.

`npm run check` type-checks the UI; `npm run build` runs it first and fails on any error. TypeScript is held at 5.9: `svelte-check` only has experimental support for TypeScript 7.

## 5a. How the UI is put together

Read these before building a screen. Each file starts with a comment saying how to use it.

| File | What it gives you |
|---|---|
| `lib/router.svelte.ts` | The address after `#` decides the page (`#/species/live`, `#/bird/<sci>`, `#/detection/<id>`, `#/settings/local-birds`). `route.parts`, `href()`, `navigate()`, `replace()` for tabs, `back()`. Plain `<a href={href(...)}>` links work. The browser's Back button works. |
| `lib/state.svelte.ts` | `app.status`, `app.today` (the device's date), `app.queue`, `app.alert`; `notify()` for the toast; `choice(sci, base)` for a bird's current choices; `setStarred`, `ignore`, `unignore`, `setSeen`, `setAside`, `addBird`, `deleteDetection`. All of them apply at once and offer Undo. |
| `lib/load.svelte.ts` | `useLoad(() => get<T>(url), { on: [...] })`: loads, reloads when its inputs or the named server events change, keeps old data on screen meanwhile. Use it for every screen's data. |
| `lib/api.ts` | `get/post/put/del`, the event stream, and the wording helpers: `pct`, `niceTime`, `niceDate`, `shortDate`, `lastHeard`, `niceWhen`, `hourLabel`. Use these so dates read the same everywhere. |
| `lib/api/*.ts` | The response types, written by `cargo test`. |
| `lib/*.svelte` | The shared components: `Tabs`, `SortMenu`, `Toast`, `Badge`, `BackButton`, `Card`, `Field`, `BirdPhoto`, `HeatGrid`, `ConfidenceBar`, `DetectionRow`, `FavoriteButton`, `IgnoreButton`, `Spectrogram`, `Icon`. |
| `views/dev/Gallery.svelte` | Every shared component on one page at `#/dev`, only under `npm run dev`. Add to it when you add a component. |

Rules for screens:

- **Never keep your own copy of a bird's star, ignored or seen state.** Pass what your list said to `choice(sci, base)` or to `FavoriteButton`, and they follow every later change. A row for an ignored bird hides itself with `choice(sci).ignored`.
- **Never call the star, ignore or seen addresses yourself.** Use the functions in `state.svelte.ts`.
- **A screen's parts are direct children of the page**, stacked with the page's own gap. Do not wrap a screen in one outer `<div>` unless it needs its own layout (the desktop two-column Species).
- **Tabs change the address with `replace()`**, pages you go *into* use a link or `navigate()`.
- Screens marked `FOUNDATION STAND-IN` or `FOUNDATION VERSION` at the top are placeholders from task 2. The task named in that comment replaces them.

## 6. Task list

One task per pull request. A task is done when its check passes and `cargo test` and `npm run build` are clean.

1. **Server: data for the new screens.** *Done in the pull request that added this file.* Check: `cargo test` (73 tests).
2. **UI foundation.** *Done.* TypeScript, the menu shell with the Collection number and the Settings `!`, the router, the shared store, the loader and the shared components (section 5a). The old views still run inside the new shell where no new screen exists yet.
3. **Species.** `views/species/`: `Species.svelte` (tabs, already there), `ActivityList.svelte`, `SpeciesRow.svelte`, `Ignored.svelte`; convert `Live.svelte` to TypeScript and drop its web-only wording for a plain "nothing to show"; rework `views/DetectionPage.svelte` to use `Spectrogram`, `FavoriteButton` and an "Open bird card" link, then delete `views/Detail.svelte` and `views/species/Today.svelte`. On a wide screen the detection shows beside the list instead of on its own page. Check: section 2 "Species", line by line, against the demo, at 390 px and 1280 px wide.
4. **Settings.** `views/settings/`: convert `Settings.svelte` and `Device.svelte` (the old Activity view, already renamed) to TypeScript and fold `SettingsLinks.svelte` into the Settings screen; build `LocalBirds.svelte`. Keep the existing notification fields; the mockup's two notification switches are not built. Adding a bird from Local birds must not also star it: `POST /api/birds/add` does today, so give it a way not to. Check: add a bird from Local birds and see it in the list with a plus; Save still works as before.
5. **Timeline.** `views/timeline/`: `Timeline.svelte`, `Day.svelte`, `Week.svelte`, `Month.svelte`. Check: section 2 "Timeline" against the demo; a month with no data draws an empty calendar.
6. **Collection and the bird card.** `views/collection/`: `Collection.svelte`, `ConfirmQueue.svelte`, `BirdCard.svelte`. Check: Seen and Later each remove a bird from the queue and the menu number drops; Undo restores it.
7. **Stats.** `views/stats/`: `Stats.svelte`, `TimeOfDay.svelte`, `TopBirds.svelte`, `NewBirds.svelte`. Check: the three tiles and charts agree with `GET /api/stats` for 7, 30 and 60 days.
8. **Measure on the Pi.** Through the on-device agent, on the real database: time each call in section 4, and confirm zero dropped chunks while a browser clicks through every screen. Needs a strong reviewer.
9. **Photos.** `src/photos.rs`: `GET /api/birds/photo?sci=` fetches the bird's picture from Wikipedia on first use, saves it under the data folder, and serves the saved file afterwards. A slow or failed fetch must answer quickly with "no photo" and never hold a blocking thread for long; record the picture's credit and licence with it. `BirdPhoto` then shows it. Needs a strong reviewer.
10. **Restart listening.** `POST /api/capture/restart` (`App::restart_capture` already exists and `capture.rs` waits on it). Confirm on a desktop with `dev/demo.sh full` that the ring buffer and pipeline recover, then wire the button. Touches capture: needs a strong reviewer and the Pi test in task 8 repeated.
11. **Final review before the Pi.** One pass over everything by a strong model: every screen against section 2, every rule in section 3, the real-bird test from `docs/HANDOFF.md`, then the staged deploy.

## 7. Open points

- The mockup is a private design file, not in this repository. Section 2 is its written form. Screenshots of each screen should be added under `docs/mockup/`; until then, a task that builds a screen needs someone who has seen the mockup to review it.
- The Species row shows a small "last heard" time and no count. This was left as "good enough for now".
- Text search over detections, per-detection notes, and a "best recordings" page exist in BirdNET-Pi and are not in this design (see `docs/FEATURE-MAP.md`).
