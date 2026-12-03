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
- The Host/Slave switch CANNOT be detected on the CardputerZero: Mountable's rule (devices on the internal USB bus
  mean HOST) is wrong there (an on-board hub + Ethernet chip, 05e3:0610 / 0fe6:9900, stay listed with the switch on
  SLAVE, with the gadget bound and a computer connected). Checked 2026-11-28. Only the UDC state is reliable
  (`configured`/`suspended` = a computer is talking to us); the app reminds instead of detecting.
- Gh0st OS runs each app in a bwrap sandbox (NoNewPrivs=1, sudo useless). Since Gh0st OS 0.6.0 (upstream 234c63f,
  2026-12-01) nothing in the `Exec` line takes an app out of it: only the user can, with Settings > Apps > ZeroMount >
  Isolation off. The app detects NoNewPrivs and says so. See the gh0st-app skill and ../AUDIT-GH0ST-2026-12-03.md.
- Ports (maker's photos, user 2026-11-28): the slider is on the USB-A/LAN edge; USB-C **C2** is on the OPPOSITE end,
  next to the red POWER switch, and is the data port to the computer in SLAVE; in HOST the hub feeds USB-A, the
  wired network and USB-C1; in SLAVE the hub is cut, so those three are unavailable.
- Warnings to keep (from Mountable README/UI): the slider above the USB-A port (HUB vs USB (CM0), see the sticker; a horizontal slider on the ports edge, photo from the user 2026-11-28) must be at USB (CM0), the screen side
  towards the top (SLAVE); the cable goes in the right-hand USB-C port; states not plugged / connected / idle / ejected.
- Test: `mise x rust@stable -- cargo test --release`. Screens: `target/release/zeromount --demo <scene> --png out.png`.
- Package: `mise x rust@stable -- packaging/build-deb.sh` (aarch64 target + aarch64-linux-gnu-gcc).
- Device: ask the user for the address (never commit it). Gh0st OS: SSH is off until enabled in Settings; avahi is off.
- Logo: tools/make_logo.py (ZeroStack family style, yellow).
- Catalog is compiled in (catalog/catalog.json, 112 entries), never fetched. Started from Mountable's public links
  (no descriptions); all URLs were checked on 2026-11-28 (sizes match; SourceForge answers 403 to HEAD but 206 to GET).
  Tails and Omarchy come from their publishers' own checksum files. Versions are pinned: bump by hand.
- Downloads run in background threads of the app; `Downloads::shutdown()` on exit kills curl and keeps the .part files.
- The 3D engine, the CardputerZero model, the demoscene parts (timeline, backdrop, copper bars, fractal) and the chiptune
  synthesiser/tracks/player live in the shared crate https://github.com/sukoshi1507/zerostack-cardputer3d (git
  dependency, pinned by tag; a path outside the repo would break clones). zeromount keeps its scenes, its texts, its
  fonts and the app. After moving that code out, the 67 reference frames (every screen, both languages, the demo over its
  whole length) were identical to the pixel and both tracks identical to the byte. Screens made with `--demo` have a
  frozen clock, so a capture is the same every time.
- Downloads (core/src/download.rs): the app is only a client. Job files `~/zeromount/cache/downloads/<id>.json` (they embed
  the catalog Entry), one worker = `zeromount-cardputer --download-worker --root DIR` started by `systemd-run --user
  --unit=zeromount-downloads` (fallback: detached in its own process group). The worker holds an OFD lock on worker.lock;
  the client PROBES it with F_OFD_GETLK and never takes it (taking it, even briefly, made starting workers quit: found
  by a parallel test). `current` holds the id of the job in progress: a job file saying "running" while it is not the
  current one is shown as Interrupted. Cancel = delete the job file (a busy worker notices). curl gets PR_SET_PDEATHSIG.
  Verified on the device 2026-11-29: survives the app, killed worker -> interrupted -> resume -> SHA-256 right.
  Why: downloads died with the app and after a 45 s Wi-Fi outage; the user reported them as "not working".
- exFAT needs `exfatprogs` (mkfs.exfat): a Depends since 0.2.1. Z C F X = left/right/up/down (App::on_key, nav_alias).
- Disk-activity page (T on the USB drive page): zeromount-core/src/activity.rs samples the sectors-read counter of the
  block device the image file lives on (st_dev -> /sys/dev/block/maj:min/stat, falling back on /sys/block/mmcblk0/stat)
  four times a second; the scope is zeromount-ui demo/activity.rs on the crate's `scope::waveform`. NOT verified on the
  device yet (it was offline): on a btrfs PC there is no per-device entry, the page then says "not available". Check on
  the CardputerZero (ext4 on the SD) that the trace moves while a computer boots the image.
- "How to connect" = demo (crates/zeromount-ui/src/demo.rs + zeromount-app/src/music.rs Track::Demo). Both share
  BPM and the 32-bar timeline (demo::SCENE_BARS), a test checks the scene starts fall on bar lines. Music goes through
  `pw-cat --raw` (PipeWire) with `aplay` as fallback; tracks are rendered once (OnceLock) and prewarmed at start
  (demo track: 0.8 s on the device). Fractal = Menger sponge (a mandelbox was tried: too rough at 6 iterations).
  `zeromount --bench` prints ms per frame (device: ~3 ms). Inspiration only from intro-rs and intrusion (no code).
- Not done: Japanese/Chinese strings, Store submission, update check, on-device mount test (see CHANGELOG).
