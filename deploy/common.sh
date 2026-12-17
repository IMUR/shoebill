# shellcheck shell=bash disable=SC2034
# Shared by the stage scripts. Not meant to be run on its own.
set -euo pipefail

RUN_AS="${SHOEBILL_USER:-birdnet}"
CONFIG="${SHOEBILL_CONFIG:-/etc/shoebill/shoebill.toml}"
DATA_DIR="${SHOEBILL_DATA:-/var/lib/shoebill}"
PORT="${SHOEBILL_PORT:-8090}"
BIRDNET_DIR="${BIRDNET_DIR:-/home/$RUN_AS/BirdNET-Pi}"
BIRDNET_CONF="${BIRDNET_CONF:-/etc/birdnet/birdnet.conf}"
STATE_FILE="$DATA_DIR/services-before-shoebill.txt"
# BirdNET-Pi's own reference recording and the scores its test expects for it.
REFERENCE_WAV="${REFERENCE_WAV:-$BIRDNET_DIR/tests/testdata/Pica pica_30s.wav}"
REFERENCE_SCORES="Pica pica:0.9120,0.9316,0.8857"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

need_root() {
  if [ "$(id -u)" -ne 0 ]; then
    echo "Run this with sudo." >&2
    exit 1
  fi
}

as_user() {
  sudo -u "$RUN_AS" "$@"
}

say() {
  printf '\n== %s\n' "$*"
}

# remember_service NAME: note whether a unit was running and enabled, once.
remember_service() {
  local unit="$1" active enabled
  if grep -q "^$unit " "$STATE_FILE" 2>/dev/null; then
    return
  fi
  active="$(systemctl is-active "$unit" 2>/dev/null || true)"
  enabled="$(systemctl is-enabled "$unit" 2>/dev/null | tail -n 1 || true)"
  echo "$unit ${active:-unknown} ${enabled:-unknown}" >> "$STATE_FILE"
}

# restore_service NAME: put a unit back the way remember_service found it.
restore_service() {
  local unit="$1" line active enabled
  line="$(grep "^$unit " "$STATE_FILE" 2>/dev/null || true)"
  if [ -z "$line" ]; then
    return
  fi
  active="$(echo "$line" | cut -d' ' -f2)"
  enabled="$(echo "$line" | cut -d' ' -f3)"
  if [ "$enabled" = "enabled" ]; then
    systemctl enable "$unit" >/dev/null 2>&1 || true
  fi
  if [ "$active" = "active" ]; then
    systemctl start "$unit" || echo "could not start $unit" >&2
  fi
}

# wait_for_log TEXT SECONDS SINCE: wait until shoebill has logged TEXT after SINCE
# (a "YYYY-MM-DD HH:MM:SS" time taken just before it was started).
wait_for_log() {
  local text="$1" limit="$2" since="$3" waited=0 log
  while [ "$waited" -lt "$limit" ]; do
    log="$(journalctl -u shoebill --since "$since" --no-pager 2>/dev/null || true)"
    if grep -q "$text" <<<"$log"; then
      return 0
    fi
    sleep 3
    waited=$((waited + 3))
  done
  return 1
}
