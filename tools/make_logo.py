#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""ZeroMount logo in the ZeroStack family style (tile, slashed zero, one accent colour): a USB drive.
Reuses the tile and zero helpers of ../../zerostack-logos/make_logos.py without running its generator.

usage: make_logo.py   -> assets/logo/zeromount.svg, assets/images/zeromount{,_100,_80}.png, packaging/icon.png
needs rsvg-convert."""
import os
import subprocess

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
FAMILY = os.path.join(ROOT, "..", "zerostack-logos", "make_logos.py")
src = open(FAMILY).read().split("# ---- ZeroCart")[0]
ns = {}
exec(compile(src, FAMILY, "exec"), ns)  # defines zero() and tile(), colours; nothing is written
zero, tile = ns["zero"], ns["tile"]
YELLOW = "#ffd23d"


def mount(c):
    body = f'''<rect x="150" y="196" width="212" height="226" rx="30" stroke-width="12"/>
<path d="M200 196v-70a12 12 0 0 1 12-12h88a12 12 0 0 1 12 12v70" stroke-width="12"/>
<g fill="{c}" stroke="none"><rect x="222" y="140" width="20" height="26" rx="4"/><rect x="270" y="140" width="20" height="26" rx="4"/></g>
{zero(c, 256, 300, 54, 96, 10)}
<path d="M190 392h132" stroke-width="6" stroke-opacity=".5"/>
<circle cx="330" cy="398" r="7" fill="{c}" stroke="none"/>'''
    return tile(c, "ZeroMount", body)


svg_path = os.path.join(ROOT, "assets", "logo", "zeromount.svg")
open(svg_path, "w").write(mount(YELLOW))


def render(size, path):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), svg_path, "-o", path], check=True)


for name, size in (("zeromount.png", 100), ("zeromount_100.png", 100), ("zeromount_80.png", 80)):
    render(size, os.path.join(ROOT, "assets", "images", name))
render(260, os.path.join(ROOT, "packaging", "icon.png"))
print("logo written")
