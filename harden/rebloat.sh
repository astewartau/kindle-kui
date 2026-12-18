#!/bin/sh
# Event-driven auto-heal: stops any stop-list Amazon daemon that Upstart restarts
# after boot (e.g. tmd/phd restarting when cmd resets on wake/Wi-Fi).
# Only runs once /var/tmp/debloat_armed exists (set after healthy boot) and
# respects /mnt/us/DEBLOAT_OFF.
set -u

[ -e /var/tmp/debloat_armed ] || exit 0
[ -e /mnt/us/DEBLOAT_OFF ] && exit 0

LIST=/mnt/us/harden/services.list
LOG=/mnt/us/harden/harden.log
[ -f "$LIST" ] || exit 0

log() { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [rebloat] $*" >>"$LOG" 2>/dev/null || true; }

while IFS= read -r line; do
    job=$(echo "$line" | sed 's/#.*//' | tr -d ' \t\r')
    [ -z "$job" ] && continue
    st=$(initctl status "$job" 2>&1 || true)
    case "$st" in
        *start/running*)
            stop "$job" >/dev/null 2>&1 || true
            log "Auto-healed restarted service: $job"
            ;;
    esac
done <"$LIST"
exit 0
