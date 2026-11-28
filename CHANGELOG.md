# Changelog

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
