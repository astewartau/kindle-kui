# Architecture & Paperwhite 5 (Firmware 5.17) Internals

This document captures the hard-won hardware and OS quirks discovered while building `kindle-kui` on a **Kindle Paperwhite 5 (11th Gen, `malbec` / `bellatrix`, MediaTek MT8110/MT8512 `armv7l`, Linux `4.9.77-lab126`, firmware `5.17.1.0.3`, 512 MB RAM)**.

---

## Safe Invariants (Zero-Brick Rules)

> **Warning:** PW5 has **no separate `diags` or recovery partition** (`mmcblk0p8` is the sole rootfs). Always keep these invariants:

1. **Never touch bootloader, kernel (`p1`), waveform (`p2`), keys (`p3`), TrustZone (`p4`), or partition table.**
2. **Keep rootfs (`/`) mounted `ro`:** Only 4 additive `/etc/upstart/local-*.conf` files are placed on `/`. Zero stock Amazon configs are ever edited. All scripts, binaries, state, and kill switches live on `/mnt/us/` (editable over USB Drive Mode without SSH).
3. **Keep `lab126_gui` / `com.lab126.kaf` alive:** PW5 `powerd` requires `com.lab126.kaf` on D-Bus to enter sleep/suspend cleanly. Do **not** use `/mnt/us/DONT_START_FRAMEWORK` unless your launcher registers `com.lab126.kaf` itself.
4. **Pause/Resume order for Stock UI (`KPPMainApp` vs `awesome`):**
   - On firmware 5.17, Amazon's `KPPMainApp` runs a crash-recovery dialog (`KPPMainAppCrashRecovery` — "deregister / restart") in its Upstart `post-stop` if it aborts while `awesome` (`com.lab126.winmgr`) is frozen.
   - **Entering KUI:** Always `SIGSTOP` `KPPMainApp` **first**, then `awesome`.
   - **Exiting to Stock UI / Shutdown:** Always `SIGCONT` `awesome` **first**, wait 1s, then `SIGCONT` `KPPMainApp`.
   - Before entering KUI, `run-kui.sh` snapshots `/dev/fb0` to `/var/tmp/stock-fb.dump`, and on exit restores it + `DISPLAY=:0 xrefresh` + `eips -f` for zero ghosting.
5. **Run persistent processes from `/var/tmp/` with `cwd=/`:** Never hold open file handles on `/mnt/us` while idle, so `volumd` can cleanly unmount `/mnt/us` whenever USB Drive Mode is plugged in.

---

## Hardware & Kernel Quirks (Solved in `kui/src/`)

| Subsystem | PW5 5.17 Behavior | Implementation |
|---|---|---|
| **Display (`/dev/fb0`)** | `1236×1648`, 8-bit `Y8` grayscale, stride `1248` (`12px` row padding). MTK e-ink ioctls: `MXCFB_SEND_UPDATE_MTK = 1080051246` (96-byte struct), `MXCFB_SET_UPDATE_FLAGS_MTK = 1074021947`. | [`kui/src/fb.rs`](../kui/src/fb.rs) |
| **Touch (`/dev/input/event1`)** | Kernel 4.9 emits **16-byte** `input_event` structs (`u32 tv_sec`, `u32 tv_usec`, `u16 type`, `u16 code`, `i32 value`), even when compiled with musl 1.2's 64-bit `time_t`. | [`kui/src/input.rs`](../kui/src/input.rs) |
| **Sleep / Wake (Zero-Polling)** | Polling `lipc-get-prop com.lab126.powerd state` every 1s burns ~4% CPU in `dbus-daemon`. Instead, KUI spawns `/usr/bin/lipc-wait-event -m -s 0 com.lab126.powerd goingToScreenSaver,outOfScreenSaver,wakeupFromSuspend` and multiplexes its stdout pipe with `/dev/input/event1` in a single `poll()`. | [`kui/src/input.rs`](../kui/src/input.rs), [`kui/src/main.rs`](../kui/src/main.rs) |
| **Bluetooth audio** | There is no BlueZ or ALSA output: `acsbtfd` owns the radio over LIPC (`BTenable "1:1"`, `DiscoverA2DP 1`, `Bond`/`Connect`/`Disconnect`/`Unbond <mac>`, lists `ListPaired`/`ListConnected`/`ListDiscovered`) and answers with events. The radio only starts once `audiomgrd` runs, which `lipc-daemon` starts on btfd's `startAudiomgrd` event. `lipc-daemon` runs one script at a time, and `updatetime` hangs in it for minutes after every Wi-Fi change when the firewall blocks time servers, so KUI sets Amazon's own `/var/run/AUTOTIME_OFF` flag (in RAM) and ends a hung `updatetime` before turning the radio on (skipped when `/mnt/us/FIREWALL_OFF` exists). Each operation runs on its own thread; the main loop looks in every 250 ms only while one is running. | [`kui/src/bt.rs`](../kui/src/bt.rs), [`kui/src/btsheet.rs`](../kui/src/btsheet.rs) |
| **Reading rewards** | `kui/src/game.rs` works everything out afresh from KOReader's `page_stat_data` (one row per timed page) and the library; `kui/src/pages.rs` draws it. Sessions split after 5 minutes without a page. Kept in `/mnt/us/apps/kui/`: `finished.tsv` (finished books, which stay on the shelf after the file is removed; one marked unread leaves it), `listening.tsv` (per day: minutes of KinAMP playing, and minutes with no page turned in the last two, which are the ones added to the day's total) and `chapter.txt` (book, chapter, seconds left; written by `2-kui-goal.lua` as a book closes). KUI writes today's total and the goal to `/var/tmp/kui_today`, which the patch reads when a book opens. `kui --preview-live DIR` draws every page from the real library without touching the screen. |
| **Frontlight** | Never write raw `fp9966-bl0`/`bl1` sysfs nodes directly (causes brightness/warmth cross-coupling). Always use `powerd` LIPC `flIntensity` and `currentAmberLevel` (`0..24` with `-i`). | [`kui/src/sys.rs`](../kui/src/sys.rs) |
| **KOReader Launch** | Copy `/mnt/us/koreader/koreader.sh` → `/var/tmp/koreader.sh`, `SIGSTOP`/`SIGCONT` `volumd`, and run `./luajit ./reader.lua` directly to avoid KOReader's "startup script updated" popup. | [`kui/src/sys.rs`](../kui/src/sys.rs) |
| **5.17 Boot Splash** | Firmware 5.17 uses `BootActionsApplication` (`librsvg-2`) to render `/app/EinkBootActions/res/Kindle_TreeKid.svg` (`600×416`) and `kindle_smile_logo.svg` (`340×182`) rather than only `/usr/share/blanket/bg_default.png`. `firewall.sh` stages random wallpapers to `/var/tmp/`, bind-mounts both PNGs and SVGs, and paints a full-screen `Starting up...` frame via `kui --splash`. | [`harden/firewall.sh`](../harden/firewall.sh), [`harden/upstart/local-kui-shutdown.conf`](../harden/upstart/local-kui-shutdown.conf) |
| **KUAL `menu.json`** | KUAL ignores inline `&&` shell chains in `"action"`. Always point `"action"` at a single executable script (`"bin/launch.sh"`). | [`kui/kual-extension/menu.json`](../kui/kual-extension/menu.json) |

---

## Firewall & GID-Isolated Tailscale Design

1. **Boot-time LAN-only firewall (`local-firewall.conf` → `firewall.sh`):**
   - Starts on `started filesystems_userstore and stopped network` — **before** `wifid` and `lab126`.
   - Disables IPv6 on all interfaces (`ip6tables` is not installed on stock PW5).
   - Atomically loads `iptables-restore` with `INPUT DROP`, `FORWARD DROP`, `OUTPUT DROP`, allowing only `lo`, `usb0`, DHCP on `wlan0`, and RFC1918 private LAN (`192.168.0.0/16`, `10.0.0.0/8`, `172.16.0.0/12`).
   - `/mnt/us/WIFI_NO_NET_PROBE` passes `-n` to `wifid` so Amazon connectivity probes are skipped.

2. **On-demand Tailscale isolation (`tailscale/tailscale-toggle.sh`):**
   - PW5 kernel 4.9 includes both `/dev/net/tun` and `iptables` `xt_owner` (`-m owner --gid-owner`).
   - When toggled ON, `tailscaled` is launched via `/var/tmp/kui --exec-gid 9999` — retaining `uid=0` (`CAP_NET_ADMIN` for `tailscale0`) while setting real/effective/supplementary GID strictly to `9999`.
   - Tailscale runs with `--netfilter-mode=off --accept-dns=false --accept-routes=false --no-logs-no-support` and `GOMEMLIMIT=45MiB`.
   - `tailscale-toggle.sh` attaches temporary `KUI_TS_OUT` / `KUI_TS_IN` chains permitting outbound WAN **only** for `--gid-owner 9999` and tailnet traffic to `100.64.0.0/10` on `tailscale0`. All Amazon services (`gid=0` / `javauser`) remain 100% blocked (`Operation not permitted`).
   - A 0%-CPU `lipc-wait-event -s 0 com.lab126.powerd goingToScreenSaver` watcher stops `tailscaled` and deletes `KUI_TS_OUT`/`KUI_TS_IN` automatically the moment the Kindle sleeps.
