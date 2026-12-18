#!/bin/sh
# Deterministic post-boot Amazon service debloater with 2-boot failsafe.
# Manual bypass: create /mnt/us/DEBLOAT_OFF (does NOT disable the firewall).
set -u

BASE=/mnt/us/harden
LOG="$BASE/harden.log"
LIST="$BASE/services.list"
COUNTER="$BASE/boot_attempts"
KILLSWITCH=/mnt/us/DEBLOAT_OFF

mkdir -p "$BASE" 2>/dev/null || true
log() { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [debloat] $*" >>"$LOG" 2>/dev/null || true; }

if [ -e "$KILLSWITCH" ]; then
    log "Bypassed ($KILLSWITCH present)"
    exit 0
fi

# 2-boot failsafe check
ATTEMPTS=0
if [ -f "$COUNTER" ]; then
    RAW=$(cat "$COUNTER" 2>/dev/null | tr -cd '0-9')
    [ -n "$RAW" ] && ATTEMPTS="$RAW"
fi

if [ "$ATTEMPTS" -ge 2 ]; then
    log "FAILSAFE TRIGGERED: $ATTEMPTS consecutive unhealthy boots; creating $KILLSWITCH and aborting"
    touch "$KILLSWITCH"
    echo 0 >"$COUNTER"
    sync
    exit 0
fi

ATTEMPTS=$((ATTEMPTS + 1))
echo "$ATTEMPTS" >"$COUNTER"
sync

FW_PID_BEFORE=$(initctl status framework 2>/dev/null | sed -n 's/.*process \([0-9]*\).*/\1/p')
log "Starting deterministic debloat pass (boot_attempts=$ATTEMPTS, framework_pid=${FW_PID_BEFORE:-none})"

if [ -f "$LIST" ]; then
    while IFS= read -r line; do
        job=$(echo "$line" | sed 's/#.*//' | tr -d ' \t\r')
        [ -z "$job" ] && continue

        # If a late job is mid-transition (pre-start/spawning), wait briefly for it to settle
        tries=0
        status=$(initctl status "$job" 2>&1 || true)
        while echo "$status" | grep -qE "pre-start|spawning|post-start" && [ "$tries" -lt 10 ]; do
            sleep 1
            tries=$((tries + 1))
            status=$(initctl status "$job" 2>&1 || true)
        done

        case "$status" in
            *start/running*)
                stop "$job" >/dev/null 2>&1 || true
                after=$(initctl status "$job" 2>&1 || true)
                case "$after" in
                    *stop/waiting*) log "Stopped & verified: $job" ;;
                    *) log "WARNING: $job did not reach stop/waiting ($after)" ;;
                esac
                ;;
            *stop/waiting*)
                log "Already stopped: $job"
                ;;
            *)
                log "WARNING: unexpected status for $job ($status)"
                ;;
        esac
    done <"$LIST"
else
    log "No $LIST found; nothing to stop"
fi

# Deterministic health verification (no arbitrary sleep)
HEALTHY=1
for core in powerd volumd framework kindle; do
    st=$(initctl status "$core" 2>&1 || true)
    case "$st" in
        *start/running*) ;;
        *)
            log "Health check FAILED: $core ($st)"
            HEALTHY=0
            ;;
    esac
done

FW_PID_AFTER=$(initctl status framework 2>/dev/null | sed -n 's/.*process \([0-9]*\).*/\1/p')
if [ -z "$FW_PID_BEFORE" ] || [ "$FW_PID_BEFORE" != "$FW_PID_AFTER" ]; then
    log "Health check FAILED: framework PID changed ($FW_PID_BEFORE -> $FW_PID_AFTER)"
    HEALTHY=0
fi

POWERD_STATE=$(lipc-get-prop com.lab126.powerd state 2>&1 || true)
case "$POWERD_STATE" in
    active|screenSaver|readyToSuspend|suspended) ;;
    *)
        log "Health check FAILED: powerd LIPC unresponsive ($POWERD_STATE)"
        HEALTHY=0
        ;;
esac

GUI_RESTARTS=0
if [ -f /etc/upstart/monitor_functions ]; then
    GUI_RESTARTS=$(sh -c 'source /etc/upstart/monitor_functions; f_monitor_session_read_count lab126_gui' 2>/dev/null | tr -cd '0-9')
    [ -z "$GUI_RESTARTS" ] && GUI_RESTARTS=0
fi
if [ "$GUI_RESTARTS" -gt 0 ]; then
    log "Health check FAILED: lab126_gui abnormal restarts=$GUI_RESTARTS"
    HEALTHY=0
fi

if [ "$HEALTHY" -eq 1 ]; then
    echo 0 >"$COUNTER"
    touch /var/tmp/debloat_armed
    sync
    log "Health check PASSED (core running, framework pid=$FW_PID_AFTER, powerd=$POWERD_STATE, gui_restarts=0); reset boot_attempts=0; armed local-rebloat"
    if [ -e /mnt/us/KUI_AUTOSTART ] && [ -x /mnt/us/apps/kui/run-kui.sh ]; then
        if ! pidof kui >/dev/null 2>&1; then
            log "Launching KUI (KUI_AUTOSTART present)"
            cp -f /mnt/us/apps/kui/run-kui.sh /var/tmp/run-kui.sh
            nohup /bin/sh /var/tmp/run-kui.sh </dev/null >/dev/null 2>&1 &
        fi
    fi
else
    log "Health check FAILED; leaving boot_attempts=$ATTEMPTS"
fi
exit 0
