#!/usr/bin/env bash
# Interactive, phase-gated SSH installer for kindle-kui (tested on Kindle Paperwhite 5, 5.17.1.0.3).
#
# Safety guarantees:
#   - Never edits any stock Amazon files on rootfs (only adds /etc/upstart/local-*.conf).
#   - Runs device preflight checks before touching anything (aborts on untested arch unless --force).
#   - Prompts [y/N] before each independent phase; supports --dry-run and --only <phase>.
#   - Keeps rootfs (/) mounted read-only outside the brief additive Upstart install.
#   - Leaves a clean rollback path via ./uninstall.sh <kindle-ip> and /mnt/us/*_OFF kill switches.
#
# Usage:
#   ./install.sh [kindle-ip] [--ssh-key ~/.ssh/id_ed25519] [--dry-run] [--only PHASE] [--force]
#   (kindle-ip and --ssh-key are optional if configured in local/kindle.env)
#
# Phases for --only:
#   backup | firewall | debloat | kui | reader | tailscale | splash | clock
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Noto Emoji (black-and-white emoji for highlight tags), from google/fonts at a fixed commit
NOTO_EMOJI_URL="https://github.com/google/fonts/raw/b979dba422e445492b0eb9951ac52ee0b4d648c3/ofl/notoemoji"
NOTO_EMOJI_SHA256="de6c18832938afc99caf132b39d6a30a19bac7f2e812e28db2535b4608d27551"

HOST=""
SSH_KEY=""
TAILSCALE_HOSTNAME="kindle-pw5"
KINDLE_TZ_FILE=""
BACKUP_DIR=""
DRY_RUN=0
FORCE=0
ONLY=""

# Load optional gitignored personal overlay (local/kindle.env)
if [ -f "$ROOT_DIR/local/kindle.env" ]; then
    # shellcheck disable=SC1091
    source "$ROOT_DIR/local/kindle.env"
    HOST="${KINDLE_IP:-}"
fi

usage() {
    sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'
    exit 1
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        -i|--ssh-key) SSH_KEY="$2"; shift 2 ;;
        --dry-run)    DRY_RUN=1; shift ;;
        --force)      FORCE=1; shift ;;
        --only)       ONLY="$2"; shift 2 ;;
        -h|--help)    usage ;;
        -*)           echo "Unknown option: $1" >&2; usage ;;
        *)
            if [ -z "$HOST" ] || [ "$HOST" = "${KINDLE_IP:-}" ]; then HOST="$1"; else echo "Unexpected arg: $1" >&2; usage; fi
            shift ;;
    esac
done

[ -n "$HOST" ] || usage

SSH_OPTS=(-o ConnectTimeout=10 -o StrictHostKeyChecking=accept-new)
[ -n "$SSH_KEY" ] && SSH_OPTS+=(-i "$SSH_KEY")
rsh() { ssh "${SSH_OPTS[@]}" "root@${HOST}" "$@"; }

ask() {
    local prompt="$1"
    local default="${2:-n}"
    if [ -n "$ONLY" ]; then
        return 0
    fi
    local hint="[y/N]"
    [ "$default" = "y" ] && hint="[Y/n]"
    read -r -p "$prompt $hint " ans
    ans="${ans:-$default}"
    case "$ans" in
        y|Y|yes|YES) return 0 ;;
        *) return 1 ;;
    esac
}

want_phase() {
    [ -z "$ONLY" ] || [ "$ONLY" = "$1" ]
}

run_or_dry() {
    if [ "$DRY_RUN" -eq 1 ]; then
        echo "  [dry-run] $*"
    else
        "$@"
    fi
}

install_upstart_hooks() {
    local files=("$@")
    echo "  -> Installing Upstart hook(s) to /etc/upstart/ (additive only; remounts ro immediately):"
    for f in "${files[@]}"; do
        echo "     + /etc/upstart/$(basename "$f")"
    done
    if [ "$DRY_RUN" -eq 1 ]; then
        echo "  [dry-run] Would mount / rw, copy hooks, sync, and remount / ro."
        return 0
    fi
    tar -czf - -C "$ROOT_DIR/harden/upstart" "${files[@]##*/}" | rsh '
        set -eu
        mkdir -p /var/tmp/kui_hooks
        cat > /var/tmp/kui_hooks.tgz
        tar -xzf /var/tmp/kui_hooks.tgz -C /var/tmp/kui_hooks
        rm -f /var/tmp/kui_hooks.tgz
        mntroot rw
        trap "sync; mntroot ro" EXIT
        cp -f /var/tmp/kui_hooks/*.conf /etc/upstart/
        chmod 644 /etc/upstart/local-*.conf
        rm -rf /var/tmp/kui_hooks
    '
}

echo "============================================================"
echo " kindle-kui installer  (target: root@${HOST})"
[ "$DRY_RUN" -eq 1 ] && echo " MODE: DRY RUN (no changes will be written to the Kindle)"
echo "============================================================"

# --- Preflight check ---
echo "==> Preflight: checking device architecture, firmware, and hardware..."
PROBE=$(rsh '
    echo "ARCH=$(uname -m)"
    echo "KERNEL=$(uname -r)"
    echo "FW=$(cat /etc/prettyversion.txt 2>/dev/null || echo unknown)"
    echo "FB0=$([ -c /dev/fb0 ] && echo yes || echo no)"
    echo "TUN=$([ -c /dev/net/tun ] && echo yes || echo no)"
    echo "LIPC=$([ -x /usr/bin/lipc-wait-event ] && echo yes || echo no)"
    echo "USERSTORE=$(df -h /mnt/us | tail -n 1 | awk "{print \$4}")"
')
echo "$PROBE" | sed 's/^/    /'

ARCH=$(echo "$PROBE" | sed -n 's/^ARCH=//p')
FB0=$(echo "$PROBE" | sed -n 's/^FB0=//p')
if [ "$ARCH" != "armv7l" ] || [ "$FB0" != "yes" ]; then
    echo "WARNING: Expected armv7l + /dev/fb0 (got ARCH=$ARCH, FB0=$FB0)." >&2
    if [ "$FORCE" -ne 1 ]; then
        echo "Aborting for safety. See docs/PORTING.md or pass --force to override." >&2
        exit 1
    fi
fi

# Validate local shell scripts before anything touches the device
for s in "$ROOT_DIR"/harden/*.sh "$ROOT_DIR"/kui/*.sh "$ROOT_DIR"/tailscale/*.sh "$ROOT_DIR"/kui/kual-extension/bin/*.sh; do
    sh -n "$s"
done
echo "    Local shell syntax check (sh -n): OK"
echo

# --- Phase 1: Partition Backup ---
if want_phase backup; then
    echo "--- Phase 1: Full Read-Only Partition Backup ---"
    if ask "Take a full read-only backup of the Kindle partitions first? (Strongly recommended once)" "y"; then
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] Would run ./scripts/backup-kindle.sh $HOST"
        else
            "$ROOT_DIR/scripts/backup-kindle.sh" "$HOST" "$BACKUP_DIR" "$SSH_KEY"
        fi
    fi
    echo
fi

# --- Phase 2: LAN-Only Firewall + IPv6 Kill Switch ---
if want_phase firewall; then
    echo "--- Phase 2: LAN-Only Firewall + IPv6 Kill Switch ---"
    echo "    Blocks 100% of public internet (INPUT/FORWARD/OUTPUT DROP; RFC1918 LAN + USB only),"
    echo "    disables IPv6, creates /mnt/us/WIFI_NO_NET_PROBE, and installs /etc/upstart/local-firewall.conf."
    echo "    Kill switch: create /mnt/us/FIREWALL_OFF to revert to stock iptables on next boot."
    if ask "Install LAN-only firewall + IPv6 kill switch?" "y"; then
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] Would upload firewall.sh, logo.svg, touch /mnt/us/WIFI_NO_NET_PROBE, and install local-firewall.conf"
        else
            tar -czf - -C "$ROOT_DIR/harden" firewall.sh splash/logo.svg | rsh '
                set -eu
                mkdir -p /mnt/us/harden/splash
                cat > /var/tmp/fw_stage.tgz
                tar -xzf /var/tmp/fw_stage.tgz -C /mnt/us/harden
                rm -f /var/tmp/fw_stage.tgz
                chmod +x /mnt/us/harden/firewall.sh
                touch /mnt/us/WIFI_NO_NET_PROBE
                sync
            '
        fi
        install_upstart_hooks "$ROOT_DIR/harden/upstart/local-firewall.conf"
        if [ "$DRY_RUN" -eq 0 ]; then
            echo "  -> Applying firewall live now..."
            rsh '/bin/sh /mnt/us/harden/firewall.sh && iptables -S OUTPUT | head -n 1'
        fi
    fi
    echo
fi

# --- Phase 3: Service Debloating + Event-Driven Auto-Heal ---
if want_phase debloat; then
    echo "--- Phase 3: Amazon Update & Telemetry Debloating (with 2-boot failsafe) ---"
    echo "    Stops 13 verified Amazon update/telemetry jobs post-boot and auto-heals respawns."
    echo "    Kill switch: create /mnt/us/DEBLOAT_OFF (also auto-created if 2 boots fail health checks)."
    if ask "Install debloat scripts + Upstart hooks (local-debloat.conf, local-rebloat.conf)?" "y"; then
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] Would upload debloat.sh, rebloat.sh, services.list and install Upstart hooks"
        else
            tar -czf - -C "$ROOT_DIR/harden" debloat.sh rebloat.sh services.list | rsh '
                set -eu
                mkdir -p /mnt/us/harden
                cat > /var/tmp/deb_stage.tgz
                tar -xzf /var/tmp/deb_stage.tgz -C /mnt/us/harden
                rm -f /var/tmp/deb_stage.tgz
                chmod +x /mnt/us/harden/debloat.sh /mnt/us/harden/rebloat.sh
                sync
            '
        fi
        install_upstart_hooks \
            "$ROOT_DIR/harden/upstart/local-debloat.conf" \
            "$ROOT_DIR/harden/upstart/local-rebloat.conf"
    fi
    echo
fi

# --- Phase 4: KUI Launcher + KUAL Entry + Clean Shutdown Hook ---
if want_phase kui; then
    echo "--- Phase 4: KUI Pure-Rust E-Ink Launcher ---"
    KUI_BIN="$ROOT_DIR/kui/target/armv7-unknown-linux-musleabihf/release/kui"
    if ask "Build & install KUI launcher, KUAL entry, and clean shutdown hook?" "y"; then
        if [ ! -x "$KUI_BIN" ]; then
            echo "  -> Cross-compiling KUI for armv7-unknown-linux-musleabihf..."
            if [ "$DRY_RUN" -eq 1 ]; then
                echo "  [dry-run] cargo build --target armv7-unknown-linux-musleabihf --release"
            else
                (cd "$ROOT_DIR/kui" && cargo build --target armv7-unknown-linux-musleabihf --release)
            fi
        else
            echo "  -> Using compiled binary: $KUI_BIN"
            if ask "Rebuild KUI binary from source first?" "n"; then
                run_or_dry bash -c "cd '$ROOT_DIR/kui' && cargo build --target armv7-unknown-linux-musleabihf --release"
            fi
        fi

        AUTOSTART=0
        if ask "Boot straight into KUI automatically on power-on? (creates /mnt/us/KUI_AUTOSTART)" "y"; then
            AUTOSTART=1
        fi

        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] Would upload kui, run-kui.sh, ssh-toggle.sh, KUAL extension, and local-kui-shutdown.conf"
        else
            tar -czf - \
                -C "$ROOT_DIR/kui/target/armv7-unknown-linux-musleabihf/release" kui \
                -C "$ROOT_DIR/kui" run-kui.sh ssh-toggle.sh \
                -C "$ROOT_DIR/kui/kual-extension" config.xml menu.json bin/launch.sh \
            | rsh '
                set -eu
                mkdir -p /mnt/us/apps/kui /mnt/us/extensions/kui/bin /var/tmp/kui_stage
                cat > /var/tmp/kui_stage.tgz
                tar -xzf /var/tmp/kui_stage.tgz -C /var/tmp/kui_stage
                rm -f /var/tmp/kui_stage.tgz
                [ -f /mnt/us/apps/kui/kui ] && cp -f /mnt/us/apps/kui/kui /mnt/us/apps/kui/kui.bak
                mv -f /var/tmp/kui_stage/kui /mnt/us/apps/kui/kui
                mv -f /var/tmp/kui_stage/run-kui.sh /mnt/us/apps/kui/run-kui.sh
                mv -f /var/tmp/kui_stage/ssh-toggle.sh /mnt/us/apps/kui/ssh-toggle.sh
                mv -f /var/tmp/kui_stage/config.xml /mnt/us/extensions/kui/config.xml
                mv -f /var/tmp/kui_stage/menu.json /mnt/us/extensions/kui/menu.json
                mv -f /var/tmp/kui_stage/bin/launch.sh /mnt/us/extensions/kui/bin/launch.sh
                rm -rf /var/tmp/kui_stage
                chmod +x /mnt/us/apps/kui/kui /mnt/us/apps/kui/run-kui.sh /mnt/us/apps/kui/ssh-toggle.sh /mnt/us/extensions/kui/bin/launch.sh
                cp -f /mnt/us/apps/kui/run-kui.sh /var/tmp/run-kui.sh
                sync
            '
            if [ "$AUTOSTART" -eq 1 ]; then
                rsh 'touch /mnt/us/KUI_AUTOSTART && sync'
            else
                rsh 'rm -f /mnt/us/KUI_AUTOSTART && sync'
            fi
        fi

        install_upstart_hooks "$ROOT_DIR/harden/upstart/local-kui-shutdown.conf"

        if [ "$DRY_RUN" -eq 0 ] && ask "Launch (or hot-reload) KUI on the Kindle right now?" "y"; then
            rsh '
                [ -f /var/tmp/stock-fb.dump ] && cp -f /var/tmp/stock-fb.dump /var/tmp/stock-fb.dump.keep
                touch /var/tmp/kui_reloading
                killall kui 2>/dev/null || true
                sleep 1
                nohup /var/tmp/run-kui.sh </dev/null >/dev/null 2>&1 &
                sleep 2
                [ -f /var/tmp/stock-fb.dump.keep ] && mv -f /var/tmp/stock-fb.dump.keep /var/tmp/stock-fb.dump
                pidof kui && cat /var/tmp/kui.log
            '
        fi
    fi
    echo
fi

# --- Phase 4b: KOReader Reading Mode (a KOReader user patch; no rootfs changes) ---
if want_phase reader; then
    echo "--- Phase 4b: KOReader Reading Mode ---"
    echo "  KOReader becomes reading-only: a small menu, no file browser or history, and"
    echo "  closing a book returns to KUI. Create /mnt/us/KOREADER_FULL to switch it off."
    if ask "Install the KOReader reading-mode patch?" "y"; then
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] Would upload koreader/patches/2-kui-*.lua, koreader/icons/kui.*.svg and the Noto Emoji font"
        else
            for patch in 2-kui-reading-mode.lua 2-kui-goal.lua 2-kui-highlights.lua; do
                rsh "mkdir -p /mnt/us/koreader/patches && cat > /mnt/us/koreader/patches/$patch && sync" \
                    < "$ROOT_DIR/koreader/patches/$patch"
            done
            tar -cf - -C "$ROOT_DIR/koreader/icons" $(cd "$ROOT_DIR/koreader/icons" && ls kui.*.svg) \
                | rsh 'mkdir -p /mnt/us/koreader/icons && tar -xf - -C /mnt/us/koreader/icons && sync'
            # Black-and-white emoji for tag symbols (Noto Emoji, OFL), pinned and checked
            emoji_dir="$ROOT_DIR/local/fonts"
            mkdir -p "$emoji_dir"
            if [ ! -f "$emoji_dir/NotoEmoji-Regular.ttf" ]; then
                curl -fsSL -o "$emoji_dir/NotoEmoji-Regular.ttf.part" "$NOTO_EMOJI_URL/NotoEmoji%5Bwght%5D.ttf" \
                    && curl -fsSL -o "$emoji_dir/NotoEmoji-OFL.txt" "$NOTO_EMOJI_URL/OFL.txt" \
                    && echo "$NOTO_EMOJI_SHA256  $emoji_dir/NotoEmoji-Regular.ttf.part" | sha256sum -c --quiet \
                    && mv "$emoji_dir/NotoEmoji-Regular.ttf.part" "$emoji_dir/NotoEmoji-Regular.ttf"
            fi
            if [ -f "$emoji_dir/NotoEmoji-Regular.ttf" ]; then
                tar -cf - -C "$emoji_dir" NotoEmoji-Regular.ttf NotoEmoji-OFL.txt \
                    | rsh 'mkdir -p /mnt/us/koreader/fonts/noto && tar -xf - -C /mnt/us/koreader/fonts/noto && sync'
            else
                echo "  !! Could not fetch Noto Emoji; tags can still use FreeSerif's symbols."
            fi
            echo "  -> Installed; takes effect the next time KOReader opens a book."
        fi
    fi
    echo
fi

# --- Phase 5: Optional On-Demand Tailscale (Zero rootfs changes) ---
if want_phase tailscale; then
    echo "--- Phase 5: On-Demand GID-Isolated Tailscale (Zero rootfs changes) ---"
    echo "    Downloads official static ARMv7 Tailscale (~35 MB), installs to /mnt/us/apps/tailscale/."
    echo "    OFF by default, auto-stops on sleep, and isolates WAN access strictly to GID 9999."
    if ask "Install on-demand Tailscale?" "n"; then
        TS_TGZ="$ROOT_DIR/tailscale/tailscale_latest_arm.tgz"
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] Would download Tailscale ARM tarball and upload to /mnt/us/apps/tailscale/"
        else
            if [ ! -f "$TS_TGZ" ]; then
                echo "  -> Downloading latest official static ARMv7 Tailscale..."
                curl -fSL -o "$TS_TGZ" "https://pkgs.tailscale.com/stable/tailscale_latest_arm.tgz"
            fi
            TS_TMP=$(mktemp -d)
            trap 'rm -rf "$TS_TMP"' EXIT
            tar -xzf "$TS_TGZ" -C "$TS_TMP"
            TS_SUB=$(find "$TS_TMP" -maxdepth 1 -type d -name 'tailscale_*_arm' | head -n 1)
            echo "  -> Uploading Tailscale binaries + toggle script to /mnt/us/apps/tailscale/..."
            tar -czf - \
                -C "$ROOT_DIR/tailscale" tailscale-toggle.sh \
                -C "$TS_SUB" tailscaled tailscale \
            | rsh '
                set -eu
                mkdir -p /mnt/us/apps/tailscale/state
                cat > /mnt/us/apps/tailscale/bundle.tgz
                tar -xzf /mnt/us/apps/tailscale/bundle.tgz -C /mnt/us/apps/tailscale
                rm -f /mnt/us/apps/tailscale/bundle.tgz
                chmod +x /mnt/us/apps/tailscale/tailscaled /mnt/us/apps/tailscale/tailscale /mnt/us/apps/tailscale/tailscale-toggle.sh
                sync
                /mnt/us/apps/tailscale/tailscaled --version | head -n 1
            '
            rm -rf "$TS_TMP"
            trap - EXIT
            echo "  -> To authorize your Kindle on your tailnet, run:"
            echo "     ssh root@${HOST} '/mnt/us/apps/tailscale/tailscale-toggle.sh on && /mnt/us/apps/tailscale/tailscale --socket=/var/run/tailscale/tailscaled.sock up --netfilter-mode=off --accept-dns=false --accept-routes=false --hostname=${TAILSCALE_HOSTNAME}'"
        fi
    fi
    echo
fi

# --- Phase 6: Optional Custom Splash Wallpapers ---
if want_phase splash; then
    echo "--- Phase 6: Custom Boot / Shutdown / Sleep Wallpapers ---"
    if ask "Convert images in ./wallpapers/ and upload to /mnt/us/harden/splash/?" "n"; then
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] Would run scripts/make-splash.py wallpapers/ and upload to /mnt/us/harden/splash/"
        else
            SP_TMP=$(mktemp -d)
            python3 "$ROOT_DIR/scripts/make-splash.py" "$ROOT_DIR/wallpapers" "$SP_TMP"
            tar -czf - -C "$SP_TMP" . | rsh '
                set -eu
                mkdir -p /mnt/us/harden/splash
                cat > /mnt/us/harden/splash.tgz
                tar -xzf /mnt/us/harden/splash.tgz -C /mnt/us/harden/splash
                rm -f /mnt/us/harden/splash.tgz
                sync
                ls -lh /mnt/us/harden/splash/
            '
            rm -rf "$SP_TMP"
        fi
    fi
    echo
fi

# --- Phase 7: Optional Timezone & Hardware RTC Sync ---
if want_phase clock; then
    echo "--- Phase 7: Sync Timezone & Hardware Clock from Laptop ---"
    LOCAL_TZ="${KINDLE_TZ_FILE:-$(readlink -f /etc/localtime 2>/dev/null || true)}"
    echo "    Detected timezone file: ${LOCAL_TZ:-unknown}"
    if ask "Sync Kindle timezone and UTC hardware clock to this computer?" "y"; then
        if [ "$DRY_RUN" -eq 1 ]; then
            echo "  [dry-run] Would copy timezone to /var/local/system/tz and sync UTC + hwclock"
        else
            if [ -f "$LOCAL_TZ" ]; then
                rsh '[ -f /var/local/system/tz.bak ] || cp -f /var/local/system/tz /var/local/system/tz.bak; cat > /var/local/system/tz' < "$LOCAL_TZ"
            fi
            NOW_UTC=$(date -u '+%Y-%m-%d %H:%M:%S')
            rsh "date -u -s '${NOW_UTC}' && hwclock -w -u && date"
        fi
    fi
    echo
fi

echo "============================================================"
echo " Installation complete! Reboot your Kindle to verify clean boot."
echo "============================================================"
