#!/bin/sh
# On-device LAN-only firewall + IPv6 kill switch.
# Runs at boot AFTER network.conf and /mnt/us mount, BEFORE lab126/wifid start.
# Manual bypass: create /mnt/us/FIREWALL_OFF to keep stock rules.
set -u

LOG=/mnt/us/harden/harden.log
mkdir -p /mnt/us/harden 2>/dev/null || true
log() { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [firewall] $*" >>"$LOG" 2>/dev/null || true; }

if [ -e /mnt/us/FIREWALL_OFF ]; then
    log "Bypassed (/mnt/us/FIREWALL_OFF present)"
    exit 0
fi

# 1. Disable IPv6 on all current and future interfaces (ip6tables is not installed)
for f in /proc/sys/net/ipv6/conf/*/disable_ipv6; do
    [ -w "$f" ] && echo 1 >"$f" 2>/dev/null || true
done
log "IPv6 disabled (all=$(cat /proc/sys/net/ipv6/conf/all/disable_ipv6 2>/dev/null), default=$(cat /proc/sys/net/ipv6/conf/default/disable_ipv6 2>/dev/null))"

# 2. Apply atomic IPv4 LAN-only iptables rules
iptables-restore <<'EOF'
*filter
:INPUT DROP [0:0]
:FORWARD DROP [0:0]
:OUTPUT DROP [0:0]

# Loopback
-A INPUT -i lo -j ACCEPT
-A OUTPUT -o lo -j ACCEPT

# USB networking (always allowed so USB SSH never breaks)
-A INPUT -i usb0 -j ACCEPT
-A OUTPUT -o usb0 -j ACCEPT

# DHCP on wlan0 (required to get a LAN IP lease)
-A OUTPUT -o wlan0 -p udp --sport 68 --dport 67 -j ACCEPT
-A INPUT -i wlan0 -p udp --sport 67 --dport 68 -j ACCEPT

# Outbound wlan0: RFC1918 private LAN only (blocks 100% of public internet IPs)
-A OUTPUT -o wlan0 -d 192.168.0.0/16 -j ACCEPT
-A OUTPUT -o wlan0 -d 10.0.0.0/8 -j ACCEPT
-A OUTPUT -o wlan0 -d 172.16.0.0/12 -j ACCEPT

# Inbound wlan0: established replies from private LAN only
-A INPUT -i wlan0 -s 192.168.0.0/16 -m state --state RELATED,ESTABLISHED -j ACCEPT
-A INPUT -i wlan0 -s 10.0.0.0/8 -m state --state RELATED,ESTABLISHED -j ACCEPT
-A INPUT -i wlan0 -s 172.16.0.0/12 -m state --state RELATED,ESTABLISHED -j ACCEPT

# Inbound wlan0: SSH from private LAN only (22=usbnetlite, 2222=KOReader)
-A INPUT -i wlan0 -s 192.168.0.0/16 -p tcp --dport 22 -j ACCEPT
-A INPUT -i wlan0 -s 10.0.0.0/8 -p tcp --dport 22 -j ACCEPT
-A INPUT -i wlan0 -s 172.16.0.0/12 -p tcp --dport 22 -j ACCEPT
-A INPUT -i wlan0 -s 192.168.0.0/16 -p tcp --dport 2222 -j ACCEPT
-A INPUT -i wlan0 -s 10.0.0.0/8 -p tcp --dport 2222 -j ACCEPT
-A INPUT -i wlan0 -s 172.16.0.0/12 -p tcp --dport 2222 -j ACCEPT

# Inbound wlan0: ping from private LAN only (handy for diagnostics)
-A INPUT -i wlan0 -s 192.168.0.0/16 -p icmp --icmp-type echo-request -j ACCEPT
-A INPUT -i wlan0 -s 10.0.0.0/8 -p icmp --icmp-type echo-request -j ACCEPT
-A INPUT -i wlan0 -s 172.16.0.0/12 -p icmp --icmp-type echo-request -j ACCEPT

COMMIT
EOF

RET=$?
if [ "$RET" -eq 0 ]; then
    log "LAN-only iptables rules loaded successfully"
else
    log "ERROR: iptables-restore exited with $RET"
fi

# 3. Random boot/reboot splash wallpaper (copied to RAM so /mnt/us stays unmountable)
SPLASH_DIR=/mnt/us/harden/splash
if [ -d "$SPLASH_DIR" ] && [ ! -e /mnt/us/SPLASH_OFF ]; then
    COUNT=0
    for f in "$SPLASH_DIR"/*.png; do
        [ -f "$f" ] && COUNT=$((COUNT + 1))
    done
    if [ "$COUNT" -gt 0 ]; then
        SEED=$(od -An -tu2 -N2 /dev/urandom 2>/dev/null | tr -cd '0-9')
        [ -z "$SEED" ] && SEED=$(date +%s 2>/dev/null || echo 1)
        PICK=$(( (SEED % COUNT) + 1 ))
        IDX=0
        CHOSEN=""
        for f in "$SPLASH_DIR"/*.png; do
            [ -f "$f" ] || continue
            IDX=$((IDX + 1))
            if [ "$IDX" -eq "$PICK" ]; then
                CHOSEN="$f"
                break
            fi
        done
        if [ -n "$CHOSEN" ] && cp -f "$CHOSEN" /var/tmp/splash_current.png 2>/dev/null; then
            chmod 644 /var/tmp/splash_current.png
            mount --bind /var/tmp/splash_current.png /usr/share/blanket/bg_default.png 2>/dev/null || true
            mount --bind /var/tmp/splash_current.png /usr/share/blanket/splash/bg_logo.png 2>/dev/null || true
            CHOSEN_SVG="${CHOSEN%.png}.svg"
            if [ -f "$CHOSEN_SVG" ] && cp -f "$CHOSEN_SVG" /var/tmp/splash_tree.svg 2>/dev/null; then
                chmod 644 /var/tmp/splash_tree.svg
                mount --bind /var/tmp/splash_tree.svg /app/EinkBootActions/res/Kindle_TreeKid.svg 2>/dev/null || true
            fi
            if [ -f "$SPLASH_DIR/logo.svg" ] && cp -f "$SPLASH_DIR/logo.svg" /var/tmp/splash_logo.svg 2>/dev/null; then
                chmod 644 /var/tmp/splash_logo.svg
                mount --bind /var/tmp/splash_logo.svg /app/EinkBootActions/res/kindle_smile_logo.svg 2>/dev/null || true
            fi
            # Paint full-screen wallpaper + "Starting up..." right onto /dev/fb0 during early boot
            if [ -x /mnt/us/apps/kui/kui ] && cp -f /mnt/us/apps/kui/kui /var/tmp/kui 2>/dev/null; then
                chmod +x /var/tmp/kui
                /var/tmp/kui --splash /var/tmp/splash_current.png "Starting up..." >/dev/null 2>&1 || true
            fi
            log "Mounted random boot splash: $(basename "$CHOSEN") ($PICK/$COUNT)"
        fi
    fi
fi
exit 0
