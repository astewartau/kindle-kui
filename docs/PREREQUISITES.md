# Prerequisites: Starting from a Fresh (Stock) Kindle

This guide takes you from a **brand-new or unmodded stock Kindle Paperwhite 5** (11th Gen, firmware 5.16.3–5.17.x) all the way to a key-only SSH shell ready for `./install.sh`.

> **Rule #1 before doing anything:** **Turn on Airplane Mode immediately** (or keep Wi-Fi off) so Amazon cannot silently push a newer firmware that patches jailbreaks! Never leave any `update*.bin` file in the Kindle's USB storage root.

---

## 1. Check Your Model & Firmware

On the Kindle: **Settings → Device Options → Device Info**.
- Confirm your model (e.g. **Kindle Paperwhite 11th Generation**) and firmware version (e.g. `5.17.1.0.3`).
- Firmware **5.16.3 and newer** uses the **hard-float (`kindlehf`)** ABI (`armv7-unknown-linux-musleabihf`). Older firmwares use soft-float (`kindlet` / `armv7-unknown-linux-musleabi` — see [PORTING.md](PORTING.md)).

---

## 2. Jailbreak Your Kindle

Jailbreak methods depend on your exact firmware version. Use the community-maintained **[Kindle Modding Wiki](https://kindlemodding.org/jailbreaking/Kindle-Models)** for the exact current exploit for your firmware (for PW5 on 5.17.x, this is typically **WinterBreak** or **AdBreak**):

1. Follow the jailbreak steps on [kindlemodding.org](https://kindlemodding.org/jailbreaking/Kindle-Models).
2. Immediately install the **Universal Hotfix** (`KMC` / `Run Hotfix` booklet) and run it once from your Kindle library so the jailbreak persists cleanly.

---

## 3. Install MRPI, KUAL, and `renameotabin`

All three packages are linked on the [Kindle Modding Wiki — Post-Jailbreak](https://kindlemodding.org/jailbreaking/post-jailbreak/):

1. **MRPI (MobileRead Package Installer):** Extract `extensions/` and `mrpackages/` into the Kindle's USB storage root (`/mnt/us/`).
2. **KUAL (`coplate` edition for 5.16.3+):** Place the KUAL `.bin` inside `/mnt/us/mrpackages/`, eject the Kindle, and type `;log mrpi` in the Kindle search bar.
3. **`renameotabin` KUAL extension (disable Amazon OTA binaries immediately!):**
   - Extract the `renameotabin` extension into `/mnt/us/extensions/`.
   - Open **KUAL → Rename OTA binaries → Rename**.
   - This renames `/usr/bin/otaupd` and `/usr/bin/otav3` to `.bck` so Amazon cannot auto-update your firmware.

---

## 4. Install KOReader (`kindlehf`)

KUI launches books directly in KOReader and reads reading progress + highlights from KOReader's `.sdr` sidecars.

1. Download the latest **`koreader-kindlehf-*.zip`** release from [github.com/koreader/koreader/releases](https://github.com/koreader/koreader/releases).
2. Extract `koreader/` and `extensions/koreader/` into your Kindle's USB storage root (`/mnt/us/`).
3. Eject and launch **KUAL → KOReader** once to verify it opens cleanly, then exit KOReader.
4. Put your EPUB/PDF books in `/mnt/us/documents/Books/` (or anywhere under `/mnt/us/documents/`).

---

## 5. Install USBNetwork Lite & Configure Key-Only SSH

1. Download **`USBNetLite`** (`Update_usbnetlite_*_khf_11thgenplus.bin` for PW5 / 5.16.3+ hard-float) from MobileRead / Kindle Modding Wiki.
2. Put the `.bin` file in `/mnt/us/mrpackages/`, eject, and run `;log mrpi` in the Kindle search bar.
3. Plug the Kindle back into your computer in USB Drive Mode and harden `/mnt/us/usbnetlite/` **before** enabling SSH:
   - Copy your laptop's SSH public key (create one first with `ssh-keygen -t ed25519` if you don't have one) into `/mnt/us/usbnetlite/etc/dropbear/authorized_keys` (and optionally `/mnt/us/koreader/settings/SSH/authorized_keys`).
   - Edit `/mnt/us/usbnetlite/etc/config` and set:
     ```sh
     USE_WIFI="true"
     ALLOW_PASSWORD_LOGIN="false"
     PASSWORD_OVERRIDE_ENABLED="false"
     ```
     *(Never leave default password login enabled on Wi-Fi!)*
   - Leave `auto` disabled so the Kindle boots cleanly into USB Drive Mode by default.
4. **Verify USB SSH:**
   - Unplug the Kindle, type `;un` in the Kindle search bar, and press Enter.
   - Plug the Kindle back into your computer — a USB Ethernet interface appears (e.g. `usb0` or `enp0s20f0u2`).
   - Give your computer a static IP on `192.168.15.0/24` and connect:
     ```sh
     # Replace <iface> with your USB ethernet device from `ip link`
     sudo nmcli dev set <iface> managed no   # (if using NetworkManager)
     sudo ip link set <iface> up
     sudo ip addr replace 192.168.15.201/24 dev <iface>
     ssh -i ~/.ssh/id_ed25519 root@192.168.15.244
     ```
   - *(Tip: To switch back to USB Drive Mode later, either reboot the Kindle or run `;un` again while plugged in.)*

---

## 6. Host Computer Tools (for Building KUI)

On your Linux/macOS computer:

1. **Rust toolchain + ARMv7 musl target** (static binary via `rust-lld` — no C cross-compiler needed!):
   ```sh
   rustup target add armv7-unknown-linux-musleabihf
   ```
2. **Optional (only for custom splash wallpapers):** Python 3 + Pillow:
   ```sh
   sudo apt install python3-pil   # or: pip install pillow
   ```

Now you're ready to run `./install.sh 192.168.15.244 --ssh-key ~/.ssh/id_ed25519`!
