#!/bin/sh
# Safe launcher for KUI:
# - Keeps lab126_gui / com.lab126.kaf alive so powerd sleep/wake/cover work natively
# - Pauses KPPMainApp FIRST, then awesome (prevents KPPMainApp from timing out on winmgr and triggering KPPMainAppCrashRecovery!)
# - Snapshots Stock UI framebuffer before launching and restores + xrefresh + full flash on exit (zero ghosting!)
# - Runs KUI from /var/tmp/kui (RAM) with cwd=/ so /mnt/us is never held busy during USB Drive Mode
# - On unexpected crash (non-zero exit), shows the KUI Recovery Screen with /var/tmp/kui.log
set -u

kpp_pid() {
    initctl status kppmainapp 2>/dev/null | sed -n 's/.*process \([0-9]*\).*/\1/p'
}

pause_stock() {
    # Snapshot Stock UI's clean framebuffer in RAM before KUI takes over
    cat /dev/fb0 >/var/tmp/stock-fb.dump 2>/dev/null || true
    kp=$(kpp_pid)
    [ -n "$kp" ] && kill -STOP "$kp" >/dev/null 2>&1 || true
    killall -STOP KPPMainApp KPPMainAppV1 KPPMainAppV2 KPPMainAppV3 >/dev/null 2>&1 || true
    killall -STOP awesome >/dev/null 2>&1 || true
}

restore_stock() {
    if [ -e /var/tmp/kui_reloading ]; then
        rm -f /var/tmp/kui_reloading
        return 0
    fi
    # Always resume awesome (winmgr) FIRST so KPPMainApp never sees a frozen winmgr!
    killall -CONT awesome >/dev/null 2>&1 || true
    sleep 1
    kp=$(kpp_pid)
    [ -n "$kp" ] && kill -CONT "$kp" >/dev/null 2>&1 || true
    killall -CONT KPPMainApp KPPMainAppV1 KPPMainAppV2 KPPMainAppV3 >/dev/null 2>&1 || true
    # Restore Stock UI pixels, force full X11 repaint, and de-ghost with full e-ink flash
    if [ -f /var/tmp/stock-fb.dump ]; then
        cat /var/tmp/stock-fb.dump >/dev/fb0 2>/dev/null || true
    fi
    DISPLAY=:0 /usr/bin/xrefresh >/dev/null 2>&1 || true
    eips -f >/dev/null 2>&1 || true
}
trap restore_stock EXIT INT TERM

# Ensure lab126_gui (and com.lab126.kaf) is running so powerd allows sleep/wake
st=$(initctl status lab126_gui 2>/dev/null || true)
case "$st" in
    *start/running*) ;;
    *)
        start lab126_gui >/dev/null 2>&1 || true
        ;;
esac

# Wait deterministically for com.lab126.kaf, awesome, and kppmainapp to be up (max 30s)
i=0
while [ "$i" -lt 30 ]; do
    if lipc-probe -l 2>/dev/null | grep -q "^com\.lab126\.kaf$" \
       && pidof awesome >/dev/null 2>&1 \
       && initctl status kppmainapp 2>/dev/null | grep -q "start/running"; then
        break
    fi
    sleep 1
    i=$((i + 1))
done

# Only wait 2s settle during early boot (instant when launched manually from KUAL!)
UP_SEC=$(cut -d. -f1 /proc/uptime 2>/dev/null || echo 999)
if [ "${UP_SEC:-999}" -lt 120 ]; then
    sleep 2
fi

# Stage binary in RAM and run from / so /mnt/us can cleanly unmount for USB Drive Mode
cp -f /mnt/us/apps/kui/kui /var/tmp/kui.new
mv -f /var/tmp/kui.new /var/tmp/kui
chmod +x /var/tmp/kui
cd /

pause_stock

while true; do
    /var/tmp/kui >/var/tmp/kui.log 2>&1
    RC=$?

    # Silent reload during live updates or shutdown
    if [ -e /var/tmp/kui_reloading ]; then
        exit 0
    fi

    # Intentional exit (tapped Stock UI)
    if [ "$RC" -eq 0 ]; then
        exit 0
    fi

    # Unexpected exit/crash: show calm KUI Recovery screen with log & Restart/Stock/Reboot buttons
    /var/tmp/kui --recovery "$RC" >/dev/null 2>&1
    REC=$?
    if [ "$REC" -eq 10 ]; then
        continue
    fi
    exit 0
done
