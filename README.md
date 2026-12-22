# kindle-kui

**De-Amazoned, LAN-only Kindle stack + a pure-Rust, print-editorial e-ink launcher (`KUI`).**

Tested end-to-end on a **Kindle Paperwhite 5 (11th Gen, `malbec`/`bellatrix`, firmware `5.17.1.0.3`, `armv7l` hard-float)**, with a desktop browser simulator and a phase-gated SSH installer that never modifies stock Amazon system files.

| Home (List, Large) | Home (Grid) | Settings Sheet | Wi-Fi & Security |
| :---: | :---: | :---: | :---: |
| ![Home List](screenshots/01-home-list.png) | ![Home Grid](screenshots/02-home-grid.png) | ![Settings](screenshots/09-settings-sheet.png) | ![Wi-Fi & Security](screenshots/04-wifi-system-sheet.png) |

| Your reading | Shelf | Garden | Stamps |
| :---: | :---: | :---: | :---: |
| ![Your reading](screenshots/11-reading-stats.png) | ![Shelf](screenshots/15-shelf.png) | ![Garden](screenshots/16-garden.png) | ![Stamps](screenshots/17-stamps.png) |

---

## What's Inside

1. **KUI (`kui/`) — Pure-Rust E-Ink Launcher (`1236×1648` `/dev/fb0`)**
   - Print-editorial monochrome design using the Kindle's own Bookerly serif fonts (zero X11/GTK/Qt overhead).
   - **Zero-polling event loop:** Uses `/usr/bin/lipc-wait-event` + single `poll()` over touch + `powerd` (`~0%` idle CPU, 0 wakeups while asleep, minute-aligned 12-hour clock).
   - **Library & Reading:** EPUB cover extraction + background pre-warming, reading progress & series metadata from KOReader `.sdr` sidecars, List & 2-line Grid views, swipe & button paging, daily rotating KOReader highlight pull-quote (tap its heading to cycle, the quote for all of that book's highlights), and direct `./reader.lua` launch.
   - **Generated covers:** books without cover art get a typographic cover (one of six print patterns, picked by a hash of title and author, with a Bookerly title label), in the library, the Continue Reading card and the sleep screen.
   - **Reading stats** (from KOReader's `statistics.sqlite3`, read with the Kindle's `/usr/bin/sqlite3`): time left in the current book at your own pace on the Continue Reading card, and a **Your reading** sheet with today's goal, streak, time this week, a 22-week heatmap, a yearly goal ring and the books finished this year. Tap either goal to change it.
   - **Reading for its own sake:** quiet rewards worked out from the time you have read, with no points, levels or prizes for speed.
     - *Daily:* a goal ring in the masthead; a streak where every seventh day read earns a bookmark that covers a missed day; and tonight's target on the Continue Reading card ("16 min to finish Chapter 22").
     - *Collections:* a shelf of spines for finished books, as thick as each book is long; a garden with a plant per book (long sittings make tall stems, each day adds a leaf, late reading blooms at night); sixteen library stamps.
     - *Quests:* a new bingo card each month that ticks itself, each series as a path, and **Pick for me**, which draws an unread book and never skips ahead in a series.
     - *Looking back:* a page for each finished book with its days, hours, longest session and a favourite highlight; a calendar and summary for each year; this month against last.
     - *In KOReader* (`koreader/patches/2-kui-goal.lua`): a thin line up the left edge of the page fills towards the daily goal, with one short note when it gets there. Listening in KinAMP counts towards the day when no pages are being turned.
   - **Shelves** along the library's head: **All**, **Want to read** (books the reader has listed: hold a book not yet begun and choose Want to read; kept in `/mnt/us/apps/kui/want.txt`), **Reading** (started, not finished) and **Read** (finished), each with its count. A listed book moves to Reading once opened, and back to Want to read if marked as not started. The shelf on show is remembered.
   - **Hold a book** for a menu beside it: Open, Highlights, Want to read, Mark as finished / unread, Mark as not started (KOReader forgets the position, status and history entry; highlights and reading times stay), About this book, and Remove. **About this book** shows its details: blurb, word count, size, time left, and Open / Mark as finished (KOReader's own status field) / Remove from library (two taps; moves the book and its sidecar to `/mnt/us/documents/Removed`, nothing is deleted). When the book has highlights, a row there opens all of them together: every passage highlighted in KOReader, in book order under its chapter, with its page, date and any note, a screenful at a time (swipe or Back / More), with Open book at the top; tap a highlight to open the book at it. Tags written as `#tag` in a highlight's note show under it, with their symbols, and buttons along the top show one tag at a time. Tapping the home page's pull quote opens the same page at that passage. Long-press fires once the finger has been still for about half a second, without waiting for it to lift.
   - **Bluetooth headphones:** a masthead icon opens a sheet to turn Bluetooth on, find, pair, connect and forget headphones, all through Amazon's own `com.lab126.btfd` service, so the Stock UI isn't needed. Sound itself comes from a player such as KinAMP.
   - **Simple highlighting in KOReader** (`koreader/patches/2-kui-highlights.lua`, installed by the `reader` phase): hold a word for **Highlight** or **Look up**; hold and drag over a passage and it is highlighted at once. Straight after, and whenever a highlight is tapped, a small bar offers **Tag**, **Note** and **Undo** (**Remove** for an existing one): no colours, styles or boundary arrows. Holding for KOReader's long-hold time (3 s) still opens its full menu. **Tag** lists the tags already made (this book's first) and **New tag**; tapping a tag adds or removes it as `#tag` in the highlight's note. Each tag can have a black-and-white emoji (🚩 😍 💀 🔥 …, from [Noto Emoji](https://fonts.google.com/noto/specimen/Noto+Emoji), which the installer fetches at a fixed version and adds to KOReader's fonts) or a FreeSerif symbol (⚑ ✿ ☠ …), picked a tab at a time when it is made or by holding it; it shows in the right margin beside the highlight. Tags and symbols are shared by every book in `/mnt/us/apps/kui/tags.txt`. **Notes → Tags** manages them: each tag with its symbol and count in this book, to show its highlights, rename it, change its symbol or delete it (renaming and deleting reach every book's highlights; the highlights themselves stay). The same patch opens a book at a highlight tapped in KUI.
   - **KOReader reading mode** (`koreader/patches/2-kui-reading-mode.lua`, installed by the `reader` phase): KOReader is only for reading. Its menu starts with a ← back-to-KUI arrow, then six tabs with Material Design icons (`koreader/icons/`): Contents, Notes (bookmarks, highlights, export), Aa (text), Look up (search and dictionary), Display (light, status bar, screen, gestures) and Book (status, info, read timer, **Back to KUI**), plus a **Listen** tab (headphones) that opens [KinAMP](https://github.com/kbarni/KinAMP)'s player when its `kinamp.koplugin` is installed; the file browser, history, favorites, collections and the library, download and sync plugins are gone. Closing a book, the Home gesture or the end-of-book prompt returns to KUI. Create `/mnt/us/KOREADER_FULL` to get full KOReader back on its next start.
   - **3-Step Text Size Scaling:** `Standard` (`1.0×`), **`Large`** (`1.18×`, default), and `Extra Large` (`1.34×`) persisted in `/mnt/us/apps/kui/prefs.txt`.
   - **Ghost-free dropdown sheets:** Frontlight (Brightness + Warmth sliders & presets), Wi-Fi & Security (saved networks, key-only LAN SSH toggle, on-demand Tailscale toggle, live firewall/debloat check), Bluetooth (below), and Settings (Text size, `Book cover | Wallpapers` sleep screen, Refresh library, Exit to Stock UI).
   - **Resilience:** Runs staged in RAM (`/var/tmp/kui`, `cwd=/`) so USB Drive Mode always unmounts cleanly; clean Stock UI restore (zero ghosting, zero crash-recovery popups); calm custom Recovery Screen with log tail if KUI ever exits abnormally.
   - **Desktop Simulator (`kui/sim.py`):** Zero-dependency local browser simulator + PNG preview renderer for rapid UI development on your computer.

2. **Safe LAN-Only Hardening & Debloat (`harden/`)**
   - **Atomic LAN-only firewall + IPv6 kill switch (`firewall.sh`):** Runs before `wifid` and `lab126` via `/etc/upstart/local-firewall.conf` (`INPUT/FORWARD/OUTPUT DROP`; allows RFC1918 private LAN, `usb0`, `lo`, and DHCP only).
   - **13 Amazon update & telemetry jobs stopped post-boot (`debloat.sh` + `rebloat.sh`):** Includes deterministic health checks, a **2-boot failsafe** (auto-creates `/mnt/us/DEBLOAT_OFF` if 2 boots ever fail), and event-driven auto-heal when Upstart respawns `tmd`/`phd`.
   - **Custom full-screen boot/shutdown/sleep wallpapers:** Optional random wallpaper cycling from `/mnt/us/harden/splash/` (staged in RAM + 5.17 KPP SVG wrappers) with `scripts/make-splash.py` to convert any folder of images.

3. **On-Demand GID-Isolated Tailscale (`tailscale/`)**
   - Official static ARMv7 `tailscaled` living entirely in `/mnt/us/apps/tailscale/` (**zero rootfs changes**).
   - **OFF by default** (0 processes, 0 RAM, 0 battery) and **auto-stops on device sleep** across KUI, KOReader, and Stock UI.
   - Uses `kui --exec-gid 9999` + `iptables -m owner --gid-owner 9999` + `--netfilter-mode=off` so **only `tailscaled`** can reach the internet while **100% of Amazon services remain blocked** (`Operation not permitted`).

---

## Quick Start

### Starting from a brand-new (stock) Kindle?
Follow **[docs/PREREQUISITES.md](docs/PREREQUISITES.md)** first. It walks through every step from out-of-the-box firmware:
1. Enable Airplane Mode immediately (prevent OTA updates)
2. Jailbreak (WinterBreak / AdBreak / LanguageBreak) + Universal Hotfix
3. Install MRPI, KUAL, `renameotabin`, KOReader (`kindlehf`), and key-only USBNetwork Lite SSH
4. Install Rust + the `armv7-unknown-linux-musleabihf` target on your computer

### Once SSH works (USB `192.168.15.244` or LAN IP)
Preview what the installer will do without touching the Kindle:
```sh
./install.sh 192.168.15.244 --ssh-key ~/.ssh/id_ed25519 --dry-run
```

Run the interactive, phase-gated installer (prompts `[y/N]` for each component):
```sh
./install.sh 192.168.15.244 --ssh-key ~/.ssh/id_ed25519
```

*(Tip: Copy [`local/kindle.env.example`](local/kindle.env.example) to `local/kindle.env` — which is gitignored — to save your personal Kindle IP, MAC, SSH key, and timezone so `./install.sh` and `./uninstall.sh` run with zero arguments and never risk leaking personal config to GitHub.)*

You can also run or update any single phase anytime:
```sh
./install.sh <kindle-ip> --only backup      # Read-only partition backup + SHA-256 verify
./install.sh <kindle-ip> --only firewall    # LAN-only iptables + IPv6 off + WIFI_NO_NET_PROBE
./install.sh <kindle-ip> --only debloat     # 13-service stoplist + auto-heal + 2-boot failsafe
./install.sh <kindle-ip> --only kui         # Build & hot-reload KUI + KUAL entry + shutdown splash
./install.sh <kindle-ip> --only tailscale   # Download & install GID-isolated Tailscale
./install.sh <kindle-ip> --only splash      # Convert ./wallpapers/* and upload to /mnt/us/harden/splash/
./install.sh <kindle-ip> --only clock       # Sync Kindle timezone & hardware RTC from your computer
```

---

## Custom Wallpapers (Boot, Shutdown & Sleep)

No copyrighted wallpapers are bundled in this repo. Drop any `.png`, `.jpg`, or `.webp` images into [`wallpapers/`](wallpapers/README.md) and run:
```sh
./install.sh <kindle-ip> --only splash
```
Or convert them offline first with [`scripts/make-splash.py`](scripts/make-splash.py):
```sh
python3 scripts/make-splash.py wallpapers/ out-splash/
```

---

## Desktop UI Simulator & Development

You can iterate on KUI's UI on your laptop without touching the Kindle:
```sh
# Render all the UI preview PNGs
cd kui && cargo run --release -- --preview ../screenshots

# Launch interactive clickable/swipeable simulator in your browser (http://127.0.0.1:8765)
python3 kui/sim.py

# Cross-compile static ARMv7 binary for Kindle (uses rust-lld — no C cross-toolchain required)
cd kui && cargo build --target armv7-unknown-linux-musleabihf --release
```

---

## Safety, Kill Switches & Rollback

Every rootfs change is **100% additive** (only 4 tiny `/etc/upstart/local-*.conf` files — zero stock Amazon files are ever edited). You can disable any feature over USB Drive Mode (no SSH needed!) by creating or deleting flag files in the Kindle's root folder (`/mnt/us/`):

| Action | Flag file on `/mnt/us/` |
|---|---|
| Return to Stock Amazon UI temporarily | Tap **Settings (`⚙`) → Exit to Stock UI** (re-enter via KUAL → *Launch KUI*) |
| Stop booting directly into KUI | Delete `/mnt/us/KUI_AUTOSTART` |
| Disable service debloating (keeps firewall ON) | Create empty `/mnt/us/DEBLOAT_OFF` |
| Revert to stock `iptables` on next boot | Create empty `/mnt/us/FIREWALL_OFF` |
| Disable custom boot/shutdown splash | Create empty `/mnt/us/SPLASH_OFF` |
| Force reboot if ever frozen | Hold power button for ~40 seconds |

To completely uninstall all Upstart hooks and restore stock Amazon UI:
```sh
./uninstall.sh <kindle-ip> --ssh-key ~/.ssh/id_ed25519
# Add --purge-userstore to also remove /mnt/us/apps/ and /mnt/us/harden/
```

---

## Documentation
- **[docs/PREREQUISITES.md](docs/PREREQUISITES.md)** — Full step-by-step setup starting from a fresh stock Kindle
- **[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)** — Paperwhite 5 / firmware 5.17 internals, safety invariants, and firewall design
- **[docs/PORTING.md](docs/PORTING.md)** — How to adapt `kindle-kui` to other Kindle models, resolutions, and firmwares

## Disclaimer
Modifying a Kindle's software carries inherent risk — especially on Paperwhite 5 devices, which have **no separate recovery (`diags`) partition**. Always take a full read-only partition backup (`./scripts/backup-kindle.sh`) before making any rootfs changes, and never touch the bootloader, kernel, or partition table.
