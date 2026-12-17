#!/usr/bin/env bash
# Measure the scoring worker on this device, with XNNPACK on and then off.
#
# Prints, for each: whether the scores match BirdNET-Pi's, peak memory, and
# the time to score 15 seconds of audio. Use it to choose worker.xnnpack
# before stage 2. Needs stage 1 done (the config must exist).
#
# BirdNET-Pi's analysis is stopped while this runs (a minute or two) so two
# copies of the model are never loaded at once, then started again if it was
# running. Recording continues; BirdNET-Pi works through what it missed.
#
#   sudo ./measure-worker.sh
. "$(dirname "$0")/common.sh"
need_root

if [ ! -f "$CONFIG" ]; then
  echo "$CONFIG is missing. Run stage1-web-only.sh first." >&2
  exit 1
fi
if [ ! -f "$REFERENCE_WAV" ]; then
  echo "$REFERENCE_WAV is not there; set REFERENCE_WAV to a 48 kHz recording." >&2
  exit 1
fi
PYTHON="$(grep -m1 '^python' "$CONFIG" | cut -d'"' -f2)"
MODEL_DIR="$(grep -m1 '^model_dir' "$CONFIG" | cut -d'"' -f2)"

WAS_ACTIVE="$(systemctl is-active birdnet_analysis 2>/dev/null || true)"
restore() {
  if [ "$WAS_ACTIVE" = "active" ]; then
    systemctl start birdnet_analysis || echo "could not restart birdnet_analysis" >&2
  fi
}
trap restore EXIT
if [ "$WAS_ACTIVE" = "active" ]; then
  say "Stopping birdnet_analysis for the measurement"
  systemctl stop birdnet_analysis
  sleep 3
fi

say "Memory before"
free -m

# `shoebill selftest` writes the worker script into the data folder; after that it can be run directly.
say "XNNPACK as configured"
as_user /usr/local/bin/shoebill selftest "$REFERENCE_WAV" --expect "$REFERENCE_SCORES" --config "$CONFIG" || true

say "XNNPACK on"
as_user env TF_CPP_MIN_LOG_LEVEL=3 "$PYTHON" -u "$DATA_DIR/shoebill_worker.py" --model-dir "$MODEL_DIR" \
  --selftest "$REFERENCE_WAV" --expect "$REFERENCE_SCORES" || true

say "XNNPACK off"
as_user env TF_CPP_MIN_LOG_LEVEL=3 "$PYTHON" -u "$DATA_DIR/shoebill_worker.py" --model-dir "$MODEL_DIR" --no-xnnpack \
  --selftest "$REFERENCE_WAV" --expect "$REFERENCE_SCORES" || true

say "Done"
echo "Compare the 'peak memory' and 'time per 15 s of audio' lines. Scoring must stay well under the"
echo "chunk length (15 s by default). To choose: sudo -u $RUN_AS shoebill set worker.xnnpack=false --config $CONFIG"
if [ "$WAS_ACTIVE" = "active" ]; then
  echo "Restarting birdnet_analysis."
fi
