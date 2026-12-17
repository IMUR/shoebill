#!/usr/bin/env bash
# Stage 1: run the new UI beside BirdNET-Pi.
#
# shoebill reads BirdNET-Pi's database and clips and serves the new UI on its
# own port. It does not touch the microphone, the model, BirdNET-Pi's services
# or its files. To undo: sudo systemctl disable --now shoebill
#
#   sudo ./stage1-web-only.sh /path/to/shoebill
. "$(dirname "$0")/common.sh"
need_root

BIN="${1:-$HERE/shoebill}"
if [ ! -f "$BIN" ]; then
  echo "Give the path of the shoebill binary built for this machine (aarch64)." >&2
  exit 1
fi
chmod +x "$BIN"
if ! "$BIN" version >/dev/null 2>&1; then
  echo "$BIN does not run here. Was it built for aarch64 Linux?" >&2
  exit 1
fi

say "Installing $("$BIN" version)"
install -m 0755 "$BIN" /usr/local/bin/shoebill
install -d -o "$RUN_AS" -g "$RUN_AS" -m 0750 "$(dirname "$CONFIG")" "$DATA_DIR"

if [ -f "$CONFIG" ]; then
  say "Keeping the existing $CONFIG"
else
  say "Building $CONFIG from $BIRDNET_CONF"
  as_user /usr/local/bin/shoebill import-birdnet --conf "$BIRDNET_CONF" --birdnet-dir "$BIRDNET_DIR" \
    --config "$CONFIG" --data-dir "$DATA_DIR" --listen "0.0.0.0:$PORT" --web-only
fi

say "Checking"
as_user /usr/local/bin/shoebill check --config "$CONFIG"

say "Starting the service"
install -m 0644 "$HERE/shoebill.service" /etc/systemd/system/shoebill.service
if [ "$RUN_AS" != "birdnet" ]; then
  sed -i "s/^User=.*/User=$RUN_AS/; s/^Group=.*/Group=$RUN_AS/" /etc/systemd/system/shoebill.service
fi
systemctl daemon-reload
systemctl enable shoebill >/dev/null
systemctl restart shoebill
sleep 2
systemctl --no-pager --lines=6 status shoebill || true

LISTEN="$(grep -m1 '^listen' "$CONFIG" | cut -d'"' -f2)"
say "Done. Open http://$(hostname).local:${LISTEN##*:}/ (same login as the old UI, if it had one)."
echo "BirdNET-Pi is untouched and still doing the listening."
