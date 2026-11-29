#!/bin/sh
# SPDX-License-Identifier: MIT
# Builds the Debian package (arm64, statically linked).  packaging/build-deb.sh [--revision rev1]
# Needs the aarch64 Rust target and aarch64-linux-gnu-gcc (see .cargo/config.toml).
# Output: dist/ZeroMount_<version>_<revision>_arm64.deb
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
CARGO=${CARGO:-cargo}
REVISION=rev1
while [ $# -gt 0 ]; do
    case "$1" in
        --revision) shift; REVISION=$1 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)
[ -n "$VERSION" ] || { echo "cannot read the version from Cargo.toml" >&2; exit 1; }
NAME=ZeroMount_${VERSION}_${REVISION}_arm64
STAGE="$ROOT/dist/deb/$NAME"
OUT="$ROOT/dist/$NAME.deb"

("$CARGO" build --release --target aarch64-unknown-linux-gnu -p zeromount-app -p zeromount-helper)
TARGET="$ROOT/target/aarch64-unknown-linux-gnu/release"
for b in zeromount zeromount-helper; do
    [ -x "$TARGET/$b" ] || { echo "missing $TARGET/$b" >&2; exit 1; }
done

rm -rf "$STAGE"
install -d -m 755 "$STAGE/DEBIAN" "$STAGE/usr/bin" "$STAGE/usr/lib/zeromount-cardputer" \
    "$STAGE/usr/share/APPLaunch/applications" "$STAGE/usr/share/APPLaunch/share/images" "$STAGE/usr/share/doc/zeromount-cardputer"
install -m 755 "$TARGET/zeromount" "$STAGE/usr/bin/zeromount-cardputer"
install -m 755 "$TARGET/zeromount-helper" "$STAGE/usr/lib/zeromount-cardputer/zeromount-helper"
ICON=
if [ -f "$ROOT/assets/images/zeromount.png" ]; then
    install -m 644 "$ROOT/assets/images/zeromount.png" "$STAGE/usr/share/APPLaunch/share/images/zeromount.png"
    ICON="Icon=share/images/zeromount.png"
fi
cat > "$STAGE/usr/share/APPLaunch/applications/zeromount-cardputer.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=ZeroMount
Comment=Present disk images over USB
Exec=/usr/bin/zeromount-cardputer --sudo sudo
$ICON
Terminal=false
Categories=System;Utility;
StartupNotify=false
DESKTOP
chmod 644 "$STAGE/usr/share/APPLaunch/applications/zeromount-cardputer.desktop"
# The app needs sudo, and Gh0st OS runs an app outside its per-app sandbox (where sudo cannot give root) only when a
# word of its Exec line is sudo: --sudo names the command the app really uses. Fail the build if that is lost.
grep -Eq '^Exec=.*[[:space:]]sudo([[:space:]]|$)' "$STAGE/usr/share/APPLaunch/applications/zeromount-cardputer.desktop" || {
    echo "the Exec line must contain a sudo word (see the comment above)" >&2; exit 1; }
install -m 644 "$ROOT/README.md" "$STAGE/usr/share/doc/zeromount-cardputer/README.md"
install -m 644 "$ROOT/LICENSE" "$STAGE/usr/share/doc/zeromount-cardputer/copyright"

SIZE=$(du -sk --exclude=DEBIAN "$STAGE" | cut -f1)
cat > "$STAGE/DEBIAN/control" <<CONTROL
Package: zeromount-cardputer
Version: ${VERSION}-${REVISION}
Architecture: arm64
Maintainer: sukoshi1507 <17269210+sukoshi1507@users.noreply.github.com>
Installed-Size: ${SIZE}
Section: utils
Priority: optional
Depends: fonts-noto-cjk, sudo, curl, kmod, mount, dosfstools, exfatprogs, xz-utils, bzip2
Recommends: pipewire-bin | alsa-utils
Description: Present disk images over USB as a bootable drive
 Turns a CardputerZero into a USB drive that presents any ISO or disk image,
 so a computer can boot from it. Downloads images from a catalog with SHA-256
 verification, and can add a files drive for drivers and installers. No
 service: a small root helper runs through sudo with the device password.
 Statically linked Rust build.
CONTROL
mkdir -p "$ROOT/dist"
dpkg-deb --root-owner-group --build "$STAGE" "$OUT"
echo "== done: $OUT"
