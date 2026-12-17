#!/usr/bin/env bash
# Put the device back the way it was before stage 2 (and stage 3).
#
# shoebill drops back to web-only on its side port, birds.db goes back to its
# original journaling, and the BirdNET-Pi services that were running or
# enabled before are started and enabled again. Detections and clips made by
# shoebill stay; they are in BirdNET-Pi's own format.
#
#   sudo ./rollback.sh
. "$(dirname "$0")/common.sh"
need_root

say "Stopping shoebill's capture"
systemctl stop shoebill 2>/dev/null || true
if [ -f "$CONFIG" ]; then
  as_user /usr/local/bin/shoebill set capture.enabled=false worker.enabled=false "server.listen=0.0.0.0:$PORT" --config "$CONFIG"
  as_user /usr/local/bin/shoebill journal-mode delete --config "$CONFIG" || true
fi

say "Starting what was running before"
if [ -f "$STATE_FILE" ]; then
  while read -r unit _; do
    restore_service "$unit"
  done < "$STATE_FILE"
  mv "$STATE_FILE" "$STATE_FILE.restored"
else
  echo "No record of earlier service states at $STATE_FILE; starting nothing."
fi

systemctl start shoebill 2>/dev/null || true
say "Rolled back. BirdNET-Pi's services are as they were; shoebill is web-only on port $PORT."
echo "To remove shoebill altogether: sudo systemctl disable --now shoebill"
