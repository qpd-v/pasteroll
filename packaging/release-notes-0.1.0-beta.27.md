# Pasteroll 0.1.0-beta.27

## In short

- Capture tall full-page and 4K/HiDPI clipboard screenshots up to 68 megapixels.
- New installs default to 64 MB per clip and 1 GB of clipboard history.
- Faster single-pass image capture, smaller 24-bit RGB screenshots, and safer Windows OCR memory and COM handling.

## Details

Copied images now support up to 68 megapixels (raising the previous 32-megapixel ceiling so tall full-page and 4K/HiDPI browser captures are stored instead of silently skipped). On Windows, copied PNG and DIB screenshots are validated and thumbnailed in a single decode pass with intermediate pixel buffers zeroized, and fully opaque DIB images are stored as 24-bit RGB PNGs rather than 32-bit RGBA. Advanced Image Paste output bounds are raised correspondingly to 85 megapixels and 32,768 pixels per side.

Fresh configurations default to a 64 MB per-clip limit and a 1 GB total history budget. Existing installations keep their saved `config.toml` values; raise `max_clip_mb` in Settings (up to 64 MB) or run `pasteroll config set max_clip_mb 64 --yes` if an older 16 MB limit is still saved.

Background Windows OCR now bounds multi-column and square high-resolution screenshots to a 16-megapixel working bitmap before recognition and retains explicit COM MTA lifetime and fresh WinRT OCR activation factories across worker runs.

This is a Windows-only release (`0.1.0-beta.27`). Linux X11 and experimental GNOME 46 packages remain on `0.1.0-beta.26`. Automated `pasteroll-core`, `pasteroll-win`, release-tool, Windows packaging, About, and `beta.26` to `beta.27` Setup upgrade checks passed; 35 pre-existing `pasteroll-app` multi-paste unit assertions remain unchanged from `beta.26`. Clean-machine all-users UAC installation, start-at-sign-in, interactive uninstall data prompt, and Linux packages are NOT TESTED in this release.
