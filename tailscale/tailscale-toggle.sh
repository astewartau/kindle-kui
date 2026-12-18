#!/bin/sh
# On-demand Tailscale toggle for Kindle Paperwhite 5 (LAN-only firewall safe).
# - Runs tailscaled under dedicated GID 9999 (via /var/tmp/kui --exec-gid 9999)
# - Scopes outbound WAN iptables strictly to --gid-owner 9999 so Amazon stays 100% blocked
# - Runs with --netfilter-mode=off and --accept-dns=false so stock firewall/DNS are never clobbered
# - Uses /var/run/tailscale for socket/pid (RAM) and /mnt/us/apps/tailscale/state for keys
set -u

TS_DIR=/mnt/us/apps/tailscale
TS_BIN="$TS_DIR/tailscaled"
TS_CLI="$TS_DIR/tailscale"
TS_STATE="$TS_DIR/state"
TS_RUN=/var/run/tailscale
TS_SOCK="$TS_RUN/tailscaled.sock"
TS_PID="$TS_RUN/tailscaled.pid"
TS_WATCH_PID="$TS_RUN/watch.pid"
TS_LOG=/var/tmp/tailscaled.log
TS_GID=9999
KUI_EXEC=/var/tmp/kui
[ -x "$KUI_EXEC" ] || KUI_EXEC=/mnt/us/apps/kui/kui

is_running() {
    [ -f "$TS_PID" ] || return 1
    pid=$(cat "$TS_PID" 2>/dev/null || true)
    [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null
}

ts_ip() {
    ip -4 addr show dev tailscale0 2>/dev/null | sed -n 's/.*inet \([0-9.]*\)\/.*/\1/p' | head -n 1
}

fw_add() {
    # Skip firewall rules if user explicitly disabled firewall
    [ -e /mnt/us/FIREWALL_OFF ] && return 0
    iptables -N KUI_TS_OUT 2>/dev/null || iptables -F KUI_TS_OUT
    iptables -N KUI_TS_IN  2>/dev/null || iptables -F KUI_TS_IN

    # Outbound: ONLY tailscaled (GID 9999) can reach public internet over wlan0;
    # any local app (KOReader, SSH, ntpdate) can reach private tailnet 100.64.0.0/10 over tailscale0.
    iptables -A KUI_TS_OUT -o wlan0 -m owner --gid-owner "$TS_GID" -j ACCEPT
    iptables -A KUI_TS_OUT -o tailscale0 -d 100.64.0.0/10 -j ACCEPT

    # Inbound: replies to tailscaled's own outbound connections + tailnet peers (SSH/ping/replies)
    iptables -A KUI_TS_IN -i wlan0 -m state --state RELATED,ESTABLISHED -j ACCEPT
    iptables -A KUI_TS_IN -i tailscale0 -s 100.64.0.0/10 -m state --state RELATED,ESTABLISHED -j ACCEPT
    iptables -A KUI_TS_IN -i tailscale0 -s 100.64.0.0/10 -p tcp --dport 22 -j ACCEPT
    iptables -A KUI_TS_IN -i tailscale0 -s 100.64.0.0/10 -p tcp --dport 2222 -j ACCEPT
    iptables -A KUI_TS_IN -i tailscale0 -s 100.64.0.0/10 -p icmp --icmp-type echo-request -j ACCEPT

    iptables -C OUTPUT -j KUI_TS_OUT 2>/dev/null || iptables -A OUTPUT -j KUI_TS_OUT
    iptables -C INPUT  -j KUI_TS_IN  2>/dev/null || iptables -A INPUT  -j KUI_TS_IN
}

fw_del() {
    iptables -D OUTPUT -j KUI_TS_OUT 2>/dev/null || true
    iptables -D INPUT  -j KUI_TS_IN  2>/dev/null || true
    iptables -F KUI_TS_OUT 2>/dev/null || true
    iptables -X KUI_TS_OUT 2>/dev/null || true
    iptables -F KUI_TS_IN  2>/dev/null || true
    iptables -X KUI_TS_IN  2>/dev/null || true
}

start_ts() {
    if is_running; then
        fw_add
        exit 0
    fi
    if [ ! -x "$TS_BIN" ] || [ ! -x "$KUI_EXEC" ]; then
        echo "missing binary" >&2
        exit 1
    fi
    mkdir -p "$TS_RUN" "$TS_STATE" 2>/dev/null || true
    rm -f "$TS_SOCK"
    fw_add

    CERT_FILE="$TS_DIR/ca-certificates.crt"
    [ -f "$CERT_FILE" ] || CERT_FILE=/etc/ssl/certs/ca-certificates.crt

    export SSL_CERT_FILE="$CERT_FILE"
    export GOMEMLIMIT=45MiB
    export GOGC=20
    export TMPDIR=/var/tmp

    # Launch tailscaled with GID 9999 (keeps UID 0 / CAP_NET_ADMIN for /dev/net/tun)
    nohup "$KUI_EXEC" --exec-gid "$TS_GID" "$TS_BIN" \
        --tun=tailscale0 \
        --statedir="$TS_STATE" \
        --socket="$TS_SOCK" \
        --no-logs-no-support \
        >"$TS_LOG" 2>&1 </dev/null &
    echo $! >"$TS_PID"

    # Wait briefly for tailscaled socket (up to 6s)
    i=0
    while [ "$i" -lt 6 ]; do
        [ -S "$TS_SOCK" ] && break
        sleep 1
        i=$((i + 1))
    done

    # Auto-stop Tailscale on device sleep (works in KUI, KOReader, and Stock UI; 0% CPU while waiting)
    if [ -x /usr/bin/lipc-wait-event ]; then
        if [ -f "$TS_WATCH_PID" ]; then
            wp=$(cat "$TS_WATCH_PID" 2>/dev/null || true)
            [ -n "$wp" ] && kill "$wp" 2>/dev/null || true
            rm -f "$TS_WATCH_PID"
        fi
        nohup /bin/sh -c '
            /usr/bin/lipc-wait-event -s 0 com.lab126.powerd goingToScreenSaver >/dev/null 2>&1 || exit 0
            /bin/sh /mnt/us/apps/tailscale/tailscale-toggle.sh off >/dev/null 2>&1 || true
        ' </dev/null >/dev/null 2>&1 &
        echo $! >"$TS_WATCH_PID"
    fi
}

stop_ts() {
    # Stop sleep auto-off watcher (and its lipc-wait-event child)
    if [ -f "$TS_WATCH_PID" ]; then
        wp=$(cat "$TS_WATCH_PID" 2>/dev/null || true)
        rm -f "$TS_WATCH_PID"
        if [ -n "$wp" ]; then
            # Kill any direct lipc-wait-event child before killing the subshell
            for p in /proc/[0-9]*/stat; do
                [ -r "$p" ] || continue
                ppid=$(awk '{print $4}' "$p" 2>/dev/null || true)
                if [ "$ppid" = "$wp" ]; then
                    cpid=$(basename "$(dirname "$p")")
                    kill "$cpid" 2>/dev/null || true
                fi
            done
            kill "$wp" 2>/dev/null || true
        fi
    fi

    # SIGTERM tears down tailscale0 cleanly while preserving WantRunning + prefs in state
    if is_running; then
        pid=$(cat "$TS_PID" 2>/dev/null || true)
        kill "$pid" 2>/dev/null || true
        i=0
        while [ "$i" -lt 4 ]; do
            kill -0 "$pid" 2>/dev/null || break
            sleep 1
            i=$((i + 1))
        done
        kill -9 "$pid" 2>/dev/null || true
    fi
    rm -f "$TS_PID" "$TS_SOCK"
    fw_del
}

case "${1:-status}" in
    on|start)
        start_ts
        ;;
    off|stop)
        stop_ts
        ;;
    toggle)
        if is_running; then
            stop_ts
        else
            start_ts
        fi
        ;;
    status)
        if is_running; then
            ip=$(ts_ip)
            if [ -n "$ip" ]; then
                echo "on $ip"
            else
                echo "starting"
            fi
        else
            echo "off"
        fi
        ;;
    *)
        echo "usage: $0 {on|off|toggle|status}" >&2
        exit 2
        ;;
esac
