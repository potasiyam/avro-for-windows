#!/usr/bin/env python3
"""Regenerate the two shipped ICOs from their 512px Fluent brand rasters.

Run from the repo root:  python tools/make-app-ico.py

    assets/avro.ico            Fluent amber - settings app (<ApplicationIcon>)
                               and host exe (crates/host/build.rs)
    assets/avro-ink.ico        Fluent ink   - MSI / Add-Remove-Programs
                               product icon (crates/installer/wix/main.wxs)
                               and the Burn setup bundle (setup-bundle.wxs)

Pillow writes a multi-entry ICONDIR (16/20/24/32/48/64/256 — the 256 stored
PNG-compressed). Keep the size list here in sync with both consumers'
expectations (SM_CXSMICON ladder + Explorer/taskbar densities).
"""
from pathlib import Path

from PIL import Image

SIZES = [(16, 16), (20, 20), (24, 24), (32, 32), (48, 48), (64, 64), (256, 256)]
JOBS = [
    ("avro-amber-512.png", "avro.ico"),
    ("avro-ink-512.png", "avro-ink.ico"),
]


def main() -> None:
    root = Path(__file__).resolve().parent.parent
    for src_name, dst_name in JOBS:
        src = root / "assets" / src_name
        dst = root / "assets" / dst_name
        img = Image.open(src)
        if img.mode != "RGBA":
            img = img.convert("RGBA")
        img.save(dst, format="ICO", sizes=SIZES)
        reopened = Image.open(dst)
        assert sorted(reopened.info.get("sizes", [])) == sorted(SIZES), "size set mismatch"
        print(f"{dst}: {sorted(reopened.info['sizes'])} - OK")


if __name__ == "__main__":
    main()
