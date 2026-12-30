// Hand-written types for the calls the server does not type yet. Each task
// that converts a view adds the ones it needs here (Settings, the device
// log, the live scores). The typed calls are in ./api/.

import type { SourceOut } from './api/SourceOut';

/** `GET /api/status`, asked every few seconds. */
export interface Status {
  site: string;
  version: string;
  /** `full`: shoebill listens and scores. `web-only`: it only shows a database another program fills. */
  mode: 'full' | 'web-only';
  /** True when audio is arriving, the bird model is up and the local list is built. */
  listening: boolean;
  /** Why it is not listening, in plain words; empty when all is well or in web-only mode. */
  problem: string;
  place: string;
  local_species: number;
  sources: SourceOut[];
  capture: {
    enabled: boolean;
    ok: boolean;
    device: string;
    error: string;
    /** Peak level of the last second, in dB below full scale. */
    level_db: number;
    silent_seconds: number | null;
  };
  worker: {
    enabled: boolean;
    ok: boolean;
    runtime: string;
    error: string;
    last_score_ms: number;
    peak_mb: number | null;
    xnnpack: boolean;
  };
  pipeline: {
    last_chunk: string;
    chunks: number;
    dropped_chunks: number;
    /** Skipped checks counted per microphone, beside the total. */
    dropped_by_source?: Record<string, number>;
    chunk_seconds: number;
  };
  /** Whether source 1 live audio is available (the original status meaning). */
  live: boolean;
  /** Whether any enabled source can provide live audio. */
  live_any: boolean;
  https: boolean;
  public_url: string;
  /** The device's own date, `YYYY-MM-DD`. Use this, not the browser's, for "today". */
  today: string;
  uptime_seconds: number;
  total_detections: number;
  /** New birds waiting to be confirmed. */
  queue: number;
}

/** One line of `GET /api/birds/search?q=`. */
export interface BirdMatch {
  sci: string;
  com: string;
  kind: import('./api/Kind').Kind;
  /** `new`: not expected here and not added, so adding it changes what is saved. */
  status: 'ignored' | 'new' | 'listening';
  starred: boolean;
}

export interface BirdSearch {
  matches: BirdMatch[];
}

export interface Settings {
  site_name: string;
  place: string;
  latitude: number;
  longitude: number;
  threshold: number;
  confidence: number;
  sensitivity: number;
  overlap: number;
  chunk_seconds: number;
  clip_format: string;
  clip_seconds: number;
  notify_enabled: boolean;
  notify_url: string;
  notify_favorites_only: boolean;
  notify_gap_seconds: number;
}

export interface SettingsResponse {
  settings: Settings;
  info: {
    local_species: number | null;
    ffmpeg: boolean;
    mode: Status['mode'];
    https: boolean;
    public_url: string;
  };
}

export interface Activity {
  items: { ts: string; kind: string; text: string; detail: string }[];
}

export interface DeviceInfo {
  memory: { total: number | null; available: number | null; swap_total: number | null; swap_free: number | null };
  disk: { total: number; free: number } | null;
  temperature_c: number | null;
  load: number | null;
  shoebill_rss: number | null;
}
