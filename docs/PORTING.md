# Porting to Other Kindle Models & Firmwares

`kindle-kui` was built and verified on a **Kindle Paperwhite 5 (11th Gen, firmware `5.17.1.0.3`)**, but most of the architecture applies across modern Kindles (Paperwhite 4, Basic 11th Gen, Oasis 3, Scribe, Paperwhite 6 / Colorsoft). Here is the exact checklist of things to check before adapting it.

---

## 1. Architecture & ABI (`soft-float` vs `hard-float`)

| Firmware | ABI | Rust Target |
|---|---|---|
| **5.16.3+** (PW5, Basic 11th, Scribe, PW6, etc.) | ARMv7 hard-float (`hf`) | `armv7-unknown-linux-musleabihf` (default in this repo) |
| **≤ 5.16.2.1.1** (older Kindles / older PW5 fw) | ARMv7 soft-float (`sf`) | `armv7-unknown-linux-musleabi` |

Because `kui` compiles as a **100% statically linked musl binary**, the `musleabihf` binary runs on any ARMv7 VFPv3-D16 Linux kernel regardless of glibc version (even older soft-float rootfs Kindles often execute static `musleabihf` binaries fine — test `./kui --help` first!).

---

## 2. Screen Resolution & Framebuffer (`kui/src/fb.rs`)

Check your device's framebuffer geometry first:
```sh
fbset 2>/dev/null || cat /sys/class/graphics/fb0/virtual_size /sys/class/graphics/fb0/bits_per_pixel /sys/class/graphics/fb0/stride
```

| Model | Resolution | Notes |
|---|---|---|
| Paperwhite 5 (11th Gen) | `1236 × 1648` | Default (`SCREEN_W`, `SCREEN_H` in `fb.rs`) |
| Paperwhite 4 (10th Gen) / Basic 11th Gen | `1072 × 1448` | Update `SCREEN_W`/`SCREEN_H` + layout constants in `main.rs` |
| Oasis 2 / 3 | `1264 × 1680` | Update `SCREEN_W`/`SCREEN_H` + layout constants |
| Scribe | `1860 × 2480` | Update `SCREEN_W`/`SCREEN_H` + layout constants |

### E-ink Refresh IOCTL (`kui/src/fb.rs`)
- **MediaTek SoCs** (PW5 `malbec`/`bellatrix`, Basic 11th Gen `rossini`, Scribe `barolo`, PW6): use the MTK `MXCFB_SEND_UPDATE_MTK` (`1080051246`) 96-byte ioctl already in `kui/src/fb.rs`.
- **NXP i.MX6 / i.MX7 SoCs** (PW4 `rex`, Oasis 2/3 `zelda`/`stex`, older Kindles): use the classic `MXCFB_SEND_UPDATE` (`0x4044462e` / `0x4048462e`) struct — see KOReader's `ffi/mxcfb_h.lua` for the exact struct definition for your SoC.

---

## 3. Touch Input Orientation (`kui/src/input.rs`)

- PW5 reports portrait `X`/`Y` directly matching `1236×1648` via `ABS_MT_POSITION_X`/`Y`.
- Some older Kindles (e.g. Oasis or PW4) have inverted X/Y or swapped axes, or use `/dev/input/event0` vs `event1`. Check `/proc/bus/input/devices` and test with `evtest` or `hexdump -C /dev/input/event*`.

---

## 4. Frontlight Warmth (`kui/src/sys.rs`)

- Devices **without warm light** (e.g. Basic 11th Gen, PW4) only have `flIntensity` (`com.lab126.powerd`) and no `currentAmberLevel`. Hide or disable the Warmth slider in `draw_light_sheet` if `lipc-get-prop com.lab126.powerd currentAmberLevel` fails.

---

## 5. Partition Layout (`scripts/backup-kindle.sh`)

Before running `scripts/backup-kindle.sh` on a non-PW5 Kindle, inspect `fdisk -l /dev/mmcblk0` or `/proc/partitions` to verify which partition is `system` (rootfs) and `cache` (`/var/local`). Older i.MX Kindles typically use `mmcblk0p1` (rootfs), `mmcblk0p2` (`diags`), `mmcblk0p3` (`/var/local`), and `mmcblk0p4` (`/mnt/us`).

---

## 6. Debloat Stoplist (`harden/services.list`) & Stock UI Process (`kui/run-kui.sh`)

- **Before adding any Upstart job to `services.list`**, inspect `/etc/upstart/` on your device to verify the job exists and isn't a hard dependency of `powerd` or `volumd`. Test one group at a time with the 2-boot failsafe active!
- **Pre-5.16 firmwares** do not have `KPPMainApp` (they use the Java `framework` / `cvm` UI + `awesome`). `run-kui.sh` already tolerates `KPPMainApp` being absent (`|| true`).

---

## 7. Tailscale Kernel Requirements

Verify two kernel features before installing `tailscale/`:
```sh
ls -l /dev/net/tun
grep -w owner /proc/net/ip_tables_matches
```
- If `/dev/net/tun` is absent on an older kernel, `tailscaled` can still run with `--tun=userspace-networking --socks5-server=localhost:1055`.
- If `owner` (`xt_owner`) is absent in `ip_tables_matches`, `tailscale-toggle.sh`'s `--gid-owner 9999` rule won't load — do **not** open unrestricted `OUTPUT` to WAN without verifying your firewall isolation!
