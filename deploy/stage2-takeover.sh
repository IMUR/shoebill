#!/usr/bin/env bash
# Stage 2: shoebill takes over the microphone and the model.
#
# Stops BirdNET-Pi's recording, analysis and live-stream services (and
# Icecast), then turns on shoebill's own capture and scoring. The old web UI
# on port 80 is left running. birds.db switches to write-ahead journaling.
# Before switching it runs `shoebill check` and scores BirdNET-Pi's reference
# recording; if either fails, everything is put back.
# To undo later: sudo ./rollback.sh
#
#   sudo ./stage2-takeover.sh
. "$(dirname "$0")/common.sh"
need_root

OLD_UNITS="birdnet_recording birdnet_analysis livestream icecast2"

if [ ! -f "$CONFIG" ]; then
  echo "$CONFIG is missing. Run stage1-web-only.sh first." >&2
  exit 1
fi

say "Stopping BirdNET-Pi's capture and analysis"
for unit in $OLD_UNITS; do
  remember_service "$unit"
  systemctl stop "$unit" 2>/dev/null || true
  systemctl disable "$unit" >/dev/null 2>&1 || true
done
sleep 2
if pgrep -x arecord >/dev/null; then
  echo "An arecord is still running; stopping it."
  pkill -x arecord || true
fi

say "Turning on shoebill's capture and scoring"
as_user /usr/local/bin/shoebill set capture.enabled=true worker.enabled=true --config "$CONFIG"

say "Checking (starting Python and loading the model can take a minute or two)"
systemctl stop shoebill
if ! as_user /usr/local/bin/shoebill check --config "$CONFIG"; then
  echo
  echo "The check failed, so nothing was switched over. Putting things back." >&2
  "$HERE/rollback.sh"
  exit 1
fi

STARTED="$(date '+%Y-%m-%d %H:%M:%S')"
say "Parity check: BirdNET-Pi's reference recording must score the same"
if [ -f "$REFERENCE_WAV" ]; then
  if ! as_user /usr/local/bin/shoebill selftest "$REFERENCE_WAV" --expect "$REFERENCE_SCORES" --config "$CONFIG"; then
    echo
    echo "The scores do not match BirdNET-Pi's, so nothing was switched over. Putting things back." >&2
    "$HERE/rollback.sh"
    exit 1
  fi
else
  echo "Skipped: $REFERENCE_WAV is not there."
fi

systemctl start shoebill
say "Waiting for the first signs of life"
if wait_for_log "local bird list" 300 "$STARTED"; then
  journalctl -u shoebill --no-pager --lines=8
  say "shoebill is listening. Watch the Live tab; the first check lands one chunk after start."
else
  journalctl -u shoebill --no-pager --lines=30
  echo
  echo "shoebill did not report a local bird list within 5 minutes." >&2
  echo "Look at the log above. To go back: sudo $HERE/rollback.sh" >&2
  exit 1
fi
