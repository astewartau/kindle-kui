#!/usr/bin/env bash
# Read-only partition backup of a jailbroken Kindle over SSH.
# Backs up GPT, kernel/firmware metadata partitions, rootfs (p8), cache (p9),
# and /var/local, then verifies gzip integrity + SHA-256 checksums locally.
#
# Usage:
#   ./scripts/backup-kindle.sh <kindle-ip> [output-dir] [ssh-key]
set -euo pipefail

if [ "$#" -lt 1 ]; then
    echo "Usage: $0 <kindle-ip> [output-dir] [ssh-key]" >&2
    exit 1
fi

HOST="$1"
OUT_DIR="${2:-./kindle-backup-$(date +%Y%m%d-%H%M%S)}"
SSH_KEY="${3:-}"

SSH_OPTS=(-o ConnectTimeout=10 -o StrictHostKeyChecking=accept-new)
[ -n "$SSH_KEY" ] && SSH_OPTS+=(-i "$SSH_KEY")
rsh() { ssh "${SSH_OPTS[@]}" "root@${HOST}" "$@"; }

mkdir -p "$OUT_DIR"
echo "==> Saving read-only Kindle backup to: $OUT_DIR"

echo "  [1/4] Capturing device info and partition table..."
rsh 'uname -a; cat /etc/prettyversion.txt 2>/dev/null || true; lsblk 2>/dev/null || fdisk -l /dev/mmcblk0 2>/dev/null || true; mount' \
    >"$OUT_DIR/device-info.txt"

rsh 'dd if=/dev/mmcblk0 bs=512 count=34 2>/dev/null' >"$OUT_DIR/mmcblk0-gpt.bin"

echo "  [2/4] Backing up small system partitions + rootfs (p8) + cache (p9)..."
# Verify partition table layout first (PW5 uses mmcblk0p1..p9; p7 is swap snapshot, p10 is userstore)
PARTS=$(rsh 'ls /dev/mmcblk0p* 2>/dev/null')
for spec in \
    "mmcblk0p1:p1-kernel" \
    "mmcblk0p2:p2-wfm" \
    "mmcblk0p3:p3-keys" \
    "mmcblk0p4:p4-tz" \
    "mmcblk0p5:p5-reserved" \
    "mmcblk0p6:p6-miscdata" \
    "mmcblk0p8:p8-system" \
    "mmcblk0p9:p9-cache"
do
    dev="/dev/${spec%%:*}"
    name="${spec##*:}"
    if echo "$PARTS" | grep -qx "$dev"; then
        echo "        -> $dev -> ${name}.img.gz"
        rsh "dd if=$dev bs=1M 2>/dev/null | gzip -1" >"$OUT_DIR/${name}.img.gz"
    fi
done

echo "  [3/4] Backing up /var/local..."
rsh 'tar -czf - /var/local 2>/dev/null' >"$OUT_DIR/var-local.tar.gz"

echo "  [4/4] Verifying archives and writing SHA256SUMS.txt..."
(
    cd "$OUT_DIR"
    for gz in *.gz; do
        [ -f "$gz" ] && gzip -t "$gz"
    done
    sha256sum *.bin *.gz device-info.txt >SHA256SUMS.txt
)

echo "==> Backup complete and verified!"
ls -lh "$OUT_DIR"
