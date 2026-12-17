#!/usr/bin/env bash
# Run shoebill on a desktop from the development snapshot, without a Pi.
#
#   dev/demo.sh web  /path/to/snapshot   UI over a copy of the sample database
#   dev/demo.sh full /path/to/snapshot   whole pipeline, with a test recording
#                                        looped as the "microphone"
#
# "full" needs ffmpeg and a Python with numpy and a TFLite runtime:
#   python3 -m venv .venv && .venv/bin/pip install numpy ai-edge-litert
#   PYTHON=.venv/bin/python dev/demo.sh full /path/to/snapshot
#
# Everything is written under ./demo-data. The snapshot is only read.
set -euo pipefail

MODE="${1:-}"
SNAP="${2:-}"
if [ -z "$SNAP" ] || { [ "$MODE" != "web" ] && [ "$MODE" != "full" ]; }; then
  sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
  exit 1
fi
SNAP="$(cd "$SNAP" && pwd)"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${SHOEBILL_BIN:-$ROOT/target/debug/shoebill}"
PORT="${PORT:-8090}"
PYTHON="${PYTHON:-python3}"
DATA="$ROOT/demo-data"

if [ ! -x "$BIN" ]; then
  echo "Build first: (cd web && npm ci && npm run build) && cargo build" >&2
  exit 1
fi

mkdir -p "$DATA/clips"
if [ ! -f "$DATA/birds.db" ]; then
  cp "$SNAP/sample-state/BirdNET-Pi/scripts/birds.db" "$DATA/birds.db"
  chmod u+w "$DATA/birds.db"
  cp -R "$SNAP/sample-state/BirdSongs/Extracted/By_Date" "$DATA/clips/"
  chmod -R u+w "$DATA/clips"
fi

FULL=false
COMMAND=""
if [ "$MODE" = "full" ]; then
  FULL=true
  COMMAND="exec ffmpeg -hide_banner -loglevel error -re -stream_loop -1 -i '$SNAP/assets/test-audio/known-bird-magpie-audible.wav' -f s16le -ac 2 -ar 48000 -"
fi

cat > "$DATA/shoebill.toml" <<TOML
[site]
name = "shoebill (demo)"
[server]
listen = "127.0.0.1:$PORT"
[paths]
data_dir = "$DATA"
birds_db = "$DATA/birds.db"
clips_dir = "$DATA/clips"
model_dir = "$SNAP/source/BirdNET-Pi/model"
[capture]
enabled = $FULL
device = "test recording"
channels = 2
command = "$COMMAND"
[worker]
enabled = $FULL
python = "$PYTHON"
[location]
name = "Santa Monica, CA 90402"
latitude = 34.0349
longitude = -118.503
TOML

echo "http://127.0.0.1:$PORT  (Ctrl-C to stop)"
exec "$BIN" run --config "$DATA/shoebill.toml"
