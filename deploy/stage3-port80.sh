#!/usr/bin/env bash
# Stage 3: retire the old web UI and move shoebill to port 80.
#
# Stops and disables Caddy and PHP-FPM, then has shoebill listen on port 80.
# Nothing is uninstalled. To undo: sudo ./rollback.sh
#
#   sudo ./stage3-port80.sh
. "$(dirname "$0")/common.sh"
need_root

say "Stopping the old web server"
WEB_UNITS="caddy $(systemctl list-units --type=service --all --no-legend 'php*-fpm.service' | awk '{print $1}' | sed 's/\.service$//' | tr '\n' ' ')"
for unit in $WEB_UNITS; do
  remember_service "$unit"
  systemctl stop "$unit" 2>/dev/null || true
  systemctl disable "$unit" >/dev/null 2>&1 || true
done

say "Moving shoebill to port 80"
as_user /usr/local/bin/shoebill set server.listen=0.0.0.0:80 --config "$CONFIG"
systemctl restart shoebill
sleep 3
if systemctl is-active --quiet shoebill; then
  say "Done. Open http://$(hostname).local/"
else
  journalctl -u shoebill --no-pager --lines=20
  echo "shoebill did not start on port 80. To go back: sudo $HERE/rollback.sh" >&2
  exit 1
fi
