# ZeroMount for CardputerZero - working notes

Rust app, sibling of ../zerotier, ../zerotag, ../zerocart (workspace at root, crates/; canvas/font/input/fb copied from
them). Rewrite of Mountable (python, s0liton, GPL-3.0) without a daemon and without its code. Created 2026-11-28.

- Why a rewrite: on Gh0st OS the user is not in group `users`, so Mountable's root daemon socket (root:users 0660) was
  unreachable and the app said "The service did not start". Here there is no daemon: `zeromount-helper` (core logic in
  crates/zeromount-core/src/gadget.rs) runs through `sudo -S` (core/src/root.rs), like ../zerotier's setup helper.
- Never add a sudoers rule. The password is held in memory (zeroized) while the app is open, never stored.
- Downloads and catalog use the `curl` binary on purpose: a static glibc build cannot resolve names reliably on a
  device with another glibc (device 2.41, host 2.44). xz/bzip2 unpack through the system tools.
- Mount state lives in configfs; the helper also writes /run/zeromount (presented, mounted-at, auto-minutes,
  timer-off) so the app can read everything without root. Auto-unmount = transient systemd timer `zeromount-auto`.
- Warnings to keep (from Mountable's README/UI): Host/Slave switch on the left side above the USB-A port must be flipped
  towards the top (SLAVE); the cable goes in the right-hand USB-C port; states not plugged / connected / idle / ejected.
- Test: `mise x rust@stable -- cargo test --release`. Screens: `target/release/zeromount --demo <scene> --png out.png`.
- Package: `mise x rust@stable -- packaging/build-deb.sh` (aarch64 target + aarch64-linux-gnu-gcc).
- Device: ask the user for the address (never commit it). Gh0st OS: SSH is off until enabled in Settings; avahi is off.
- Logo: tools/make_logo.py (ZeroStack family style, yellow).
- Catalog is compiled in (catalog/catalog.json, 112 entries), never fetched. Started from Mountable's public links
  (no descriptions); all URLs were checked on 2026-11-28 (sizes match; SourceForge answers 403 to HEAD but 206 to GET).
  Tails and Omarchy come from their publishers' own checksum files. Versions are pinned: bump by hand.
- Downloads run in background threads of the app; `Downloads::shutdown()` on exit kills curl and keeps the .part files.
- "How to connect" = demo (crates/zeromount-ui/src/demo.rs + zeromount-app/src/music.rs Track::Demo). Both share
  BPM and the 32-bar timeline (demo::SCENE_BARS), a test checks the scene starts fall on bar lines. Music goes through
  `pw-cat --raw` (PipeWire) with `aplay` as fallback; tracks are rendered once (OnceLock) and prewarmed at start
  (demo track: 0.8 s on the device). Fractal = Menger sponge (a mandelbox was tried: too rough at 6 iterations).
  `zeromount --bench` prints ms per frame (device: ~3 ms). Inspiration only from intro-rs and intrusion (no code).
- Not done: Japanese/Chinese strings, Store submission, update check, on-device mount test (see CHANGELOG).
