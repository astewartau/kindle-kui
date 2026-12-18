#!/bin/sh
# Key-only LAN SSH toggle for KUI (uses usbnetlite's /usr/bin/dropbear binary & host keys,
# zero password login, port 22, does NOT touch iptables or KOReader's port-2222 dropbear).
set -u

BIN=/usr/bin/dropbear
PIDFILE=/var/run/kui_dropbear.pid

is_running() {
    if [ -f "$PIDFILE" ]; then
        pid=$(cat "$PIDFILE" 2>/dev/null)
        [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null && return 0
    fi
    ps aux 2>/dev/null | grep -q "[/]usr/bin/dropbear" && return 0
    return 1
}

case "${1:-}" in
    on)
        if is_running; then
            exit 0
        fi
        [ -x "$BIN" ] || chmod +x "$BIN" 2>/dev/null || true
        "$BIN" -P "$PIDFILE" -K 15 -s -g -p 22 >/dev/null 2>&1
        ;;
    off)
        if [ -f "$PIDFILE" ]; then
            kill "$(cat "$PIDFILE")" >/dev/null 2>&1 || true
            rm -f "$PIDFILE"
        fi
        pkill -f "^/usr/bin/dropbear" >/dev/null 2>&1 || true
        ;;
    status)
        if is_running; then
            echo "on"
        else
            echo "off"
        fi
        ;;
esac
exit 0
