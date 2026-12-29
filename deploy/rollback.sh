#!/usr/bin/env bash
# DISABLED — do not hand capture back to BirdNET-Pi.
#
# This script used to stop Shoebill and re-enable BirdNET-Pi's recording,
# analysis and PHP services. Since the self-contained cutover (2026-12-28,
# see the top of docs/HANDOFF.md), BirdNET-Pi's systemd unit symlinks, its
# PHP-FPM enablement and its legacy Caddy config have been pruned, so
# restarting them would fail or fight Shoebill for the microphone.
#
# Rollback is binary or configuration-only — follow the exact steps in the
# top Live section of docs/HANDOFF.md ("Self-contained paths"). Backups live
# on the device in /var/backups/shoebill-before-selfcontained-<ts>/.
cat >&2 <<'MSG'
deploy/rollback.sh is disabled: it must never hand capture back to BirdNET-Pi.
Use the binary or config rollback steps in docs/HANDOFF.md (top Live section).
MSG
exit 1
