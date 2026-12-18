# Custom Wallpapers

Drop any `.png`, `.jpg`, `.jpeg`, or `.webp` images into this folder (they are ignored by `.gitignore`), then convert them into e-ink grayscale boot/shutdown/sleep wallpapers:

```sh
python3 scripts/make-splash.py wallpapers/ out-splash/
```

Or run `./install.sh <kindle-ip> --only splash` to convert and upload them directly to `/mnt/us/harden/splash/` on your Kindle.
