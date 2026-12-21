#!/usr/bin/env bash
# Clean rollback script: removes all kindle-kui rootfs Upstart hooks and stops KUI/Tailscale,
# returning the Kindle to its stock Amazon UI. Books, KOReader, and jailbreak stay untouched!
#
# Usage:
#   ./uninstall.sh [kindle-ip] [--ssh-key ~/.ssh/id_ed25519] [--purge-userstore]
#   (kindle-ip and --ssh-key are optional if configured in local/kindle.env)
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HOST=""
SSH_KEY=""
PURGE=0

if [ -f "$ROOT_DIR/local/kindle.env" ]; then
    # shellcheck disable=SC1091
    source "$ROOT_DIR/local/kindle.env"
    HOST="${KINDLE_IP:-}"
fi

while [ "$#" -gt 0 ]; do
    case "$1" in
        -i|--ssh-key)      SSH_KEY="$2"; shift 2 ;;
        --purge-userstore) PURGE=1; shift ;;
        -*) echo "Unknown arg: $1" >&2; exit 1 ;;
        *)  HOST="$1"; shift ;;
    esac
done

if [ -z "$HOST" ]; then
    echo "Usage: $0 [kindle-ip] [--ssh-key PATH] [--purge-userstore]" >&2
    exit 1
fi

SSH_OPTS=(-o ConnectTimeout=10 -o StrictHostKeyChecking=accept-new)
[ -n "$SSH_KEY" ] && SSH_OPTS+=(-i "$SSH_KEY")
rsh() { ssh "${SSH_OPTS[@]}" "root@${HOST}" "$@"; }

echo "==> Stopping KUI & Tailscale and restoring Stock Amazon UI..."
rsh '
    set -u
    [ -x /mnt/us/apps/tailscale/tailscale-toggle.sh ] && /mnt/us/apps/tailscale/tailscale-toggle.sh off || true
    touch /var/tmp/kui_reloading
    killall kui 2>/dev/null || true
    sleep 1
    killall -CONT awesome 2>/dev/null || true
    sleep 1
    kp=$(initctl status kppmainapp 2>/dev/null | sed -n "s/.*process \([0-9]*\).*/\1/p")
    [ -n "$kp" ] && kill -CONT "$kp" 2>/dev/null || true
    killall -CONT KPPMainApp KPPMainAppV1 KPPMainAppV2 KPPMainAppV3 2>/dev/null || true
    DISPLAY=:0 /usr/bin/xrefresh 2>/dev/null || true
    eips -f 2>/dev/null || true
'

echo "==> Removing additive /etc/upstart/local-*.conf hooks (remounting / ro immediately)..."
rsh '
    set -eu
    mntroot rw
    trap "sync; mntroot ro" EXIT
    rm -f /etc/upstart/local-firewall.conf \
          /etc/upstart/local-debloat.conf \
          /etc/upstart/local-rebloat.conf \
          /etc/upstart/local-kui-shutdown.conf
'

echo "==> Removing /mnt/us/KUI_AUTOSTART flag..."
rsh 'rm -f /mnt/us/KUI_AUTOSTART /mnt/us/WIFI_NO_NET_PROBE && sync'

echo "==> Removing the KOReader reading-mode patch..."
rsh 'rm -f /mnt/us/koreader/patches/2-kui-reading-mode.lua /mnt/us/koreader/patches/2-kui-goal.lua /mnt/us/koreader/patches/2-kui-highlights.lua /mnt/us/koreader/icons/kui.*.svg /mnt/us/koreader/fonts/noto/NotoEmoji-Regular.ttf /mnt/us/koreader/fonts/noto/NotoEmoji-OFL.txt && sync'

if [ "$PURGE" -eq 1 ]; then
    echo "==> Purging /mnt/us/apps/kui, /mnt/us/apps/tailscale, /mnt/us/harden, /mnt/us/extensions/kui..."
    rsh 'rm -rf /mnt/us/apps/kui /mnt/us/apps/tailscale /mnt/us/harden /mnt/us/extensions/kui && sync'
else
    echo "    (Kept /mnt/us/apps/ and /mnt/us/harden/ — pass --purge-userstore to remove them too.)"
fi

echo "==> Rollback complete! Reboot the Kindle to restore stock iptables and services."
