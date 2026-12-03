# Changelog

## 0.2.6

- Gh0st OS: the download stopped by leaving the app now starts again by itself at the next launch (it waited for
  `Enter`).
- The download worker no longer inherits the app's end of the Gh0st OS shell link.

## 0.2.5

- Gh0st OS: closing the app (Esc held, SIGTERM) now takes its normal way out, in a few milliseconds.
- The app speaks the Gh0st OS shell link: it pauses cleanly behind other apps; the downloads go on behind (Fn+K) and with the screen dark, and the
  music stops there.
- The screen and the keyboard are those the launcher names (`LV_LINUX_FBDEV_DEVICE`, `LV_LINUX_KEYBOARD_DEVICE`), with
  the previous detection as a fallback.
- A quiet app wakes 4 times a second instead of 50, and still answers a key at once.
- Gh0st OS: leaving the app stops the download workers it started itself (they resume from where they were); Fn+K is
  what lets them go on.
- `.desktop` file: `X-Gh0st-Permissions=network` and `X-Gh0st-Background=true`; the icon is named after the package.

## 0.2.4
- Gh0st OS 0.6.0: the `--sudo sudo` words of the `Exec` line no longer take an app out of its sandbox (this replaces
  what an older entry below says), so they are gone, with the build check that required them. To mount, turn Isolation
  off in Settings > Apps > ZeroMount; the sandbox message and the README say so. Checked on the device (Gh0st OS 0.6.0): the message shows in the sandbox, and the app works once Isolation is off.

## 0.2.3
- Internal: the few `unsafe` calls of the core (clock, free space, download lock, curl dying with its worker) are now in one
  module, `zeromount-core/src/sys.rs`, each behind a safe function with its invariants written down, and tested.
- README: says that Japanese and Chinese are not done yet, and that the download worker really runs `curl`.

## 0.2.2
- A running download shows its speed and one decimal under 10 % ("0.8%  695 KB/s"): a 6 GB image looked stuck at 0 %
  for minutes although it was moving.
- **S in Downloads no longer says "the list is empty" while downloads wait.** It only looked at entries added with `A`;
  entries started with Enter that were queued, or interrupted, were ignored. S now sets going the list, the queued and the
  interrupted downloads, makes sure a worker is running, and says "Downloads are already running" when they are.

## 0.2.1
- **exFAT works.** `exfatprogs` (which has `mkfs.exfat`) was only a recommended package, so choosing exFAT for the files
  drive failed with "mkfs.exfat is not installed". It is now a dependency, and the message names the package.
- **Downloads go on without the app.** They no longer live and die with the app: a worker (the app's own binary started
  as `--download-worker` under a transient user unit of systemd) does them, and the app only shows the progress. Close the
  app, come back later: the download is still there. After a reboot, or if the worker is killed, a download shows as
  *interrupted* and Enter resumes it from its partial file.
- **A network that drops no longer kills a download.** On a Wi-Fi hiccup the worker waits and tries again, and only gives
  up after 30 minutes without a single byte; a server that refuses is tried 5 times. The row says "waiting for network".
  A failed download keeps its partial file: Enter resumes it, `H` shows the whole error, `D` drops it.
- A short journal of the worker is kept in `~/zeromount/cache/downloads/worker.log`.
- **Z C F X move without Fn**: left, right, up, down (not in the password prompt, where they are letters). The key hints
  show F/X and Z/C.
- The last scroller of the "How to connect" demo is 31 to 36 % slower, so that it can be read.

## 0.2.0
- New disk-activity page: on the USB drive page, `T` goes from the live scene to an oscilloscope of the read speed of
  the presented image (from the kernel's sector counter for the SD card), then to the text page.
  Uses zerostack-cardputer3d 0.2.0 (scope trace); nothing else changes on screen: of the 67 reference frames only the
  8 live-page ones differ, by their key hint ("T activity").

## 0.1.3
- Internal: the 3D engine, the CardputerZero model, the demoscene parts (timeline, backdrop, copper bars, fractal) and
  the chiptune synthesiser, tracks and player now come from the shared crate
  [zerostack-cardputer3d](https://github.com/sukoshi1507/zerostack-cardputer3d) (pinned to v0.1.0). Nothing changes on
  screen or in the sound: 67 reference frames (every screen, both languages, the demo over its whole length) are
  identical to the pixel and both tracks to the byte.
- `--demo` freezes the animation clock, so a screenshot is the same every time.

## 0.1.2
- The USB-C port to use is **C2**, on the opposite end of the unit next to the red POWER switch (not the USB-C on the
  USB-A edge): the demo's port scene now shows that end, the texts name it.
- New live "USB drive" page while an image is presented: the unit, a computer and the cable, acted out for the four
  states (not plugged, connected, asleep, ejected), with the auto-unmount countdown. `T` gives the text page, `K`
  keeps the mount (it was `T`).
- The 3D model of the unit now follows the maker's renders (logo plate, screen, POWER plate, keys, HDMI, audio, 4-pin
  header and USB-C C2 on the right end).
- Says what the slider does to the hub: on SLAVE, USB-A, the wired network and USB-C1 stop working.

## 0.1.1
- Fixes the app on Gh0st OS: the launcher now declares sudo (`--sudo sudo`), so the OS runs ZeroMount outside its
  per-app sandbox, where sudo cannot give root ("no new privileges"). Long errors get their own screen instead of a
  clipped footer line.
- The Host/Slave switch is no longer auto-detected: on the CardputerZero the on-board hub and Ethernet chip stay
  listed whatever the position, so the app gave a false alarm. It reminds instead (help, demo, "Plug in USB").
- The "How to connect" demo shows the real thing: the ports edge seen face on, with the horizontal slider above the
  USB-A port sliding towards the screen side ("USB (CM0)" on the sticker), the USB-C plug, and the boot menu.
- Built-in catalog (no network fetch), download list (A to add, S to start), downloads continue in the background.

## 0.1.0
- First version: images as USB disk or CD-ROM, catalog with SHA-256 download, files drive, auto-unmount timer,
  connection guidance, a demo-style "How to connect" with 3D scenes, a fractal and a chiptune, French and English.
