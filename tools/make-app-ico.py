#!/usr/bin/env python3
"""Regenerate the two shipped ICOs from their 512px Fluent brand rasters.

Run from the repo root:  python tools/make-app-ico.py

    assets/avro.ico            Fluent amber - settings app (<ApplicationIcon>)
                               and host exe (crates/host/build.rs)
    assets/avro-ink.ico        Fluent ink   - MSI / Add-Remove-Programs
                               product icon (crates/installer/wix/main.wxs)
                               and the Burn setup bundle (setup-bundle.wxs)

Pillow's ICO writer takes ONE bitmap_format per save call and omits the AND
mask for 32bpp DIB entries. Classic LoadImage / titlebar / taskbar paths do
not decode PNG-compressed small entries, so we emit DIB (BMP) entries with
an all-zero AND mask for the small sizes and keep PNG only for 256x256.
Keep the size ladder here in sync with both consumers' expectations
(SM_CXSMICON ladder + Explorer/taskbar densities).
"""
from __future__ import annotations

from io import BytesIO
from pathlib import Path
import struct

from PIL import Image

DIB_SIZES = [(16, 16), (20, 20), (24, 24), (32, 32), (48, 48), (64, 64)]
PNG_SIZES = [(256, 256)]
SIZES = DIB_SIZES + PNG_SIZES
JOBS = [
    ("avro-amber-512.png", "avro.ico"),
    ("avro-ink-512.png", "avro-ink.ico"),
]

ICONDIR = struct.Struct("<HHH")
ICONDIRENTRY = struct.Struct("<BBBBHHII")
PNG_SIG = b"\x89PNG\r\n\x1a\n"


def frame_payloads(img: Image.Image) -> list[tuple[tuple[int, int], bytes]]:
    """Render every size with Pillow, returning (size, payload) in SIZES order."""
    frames: dict[tuple[int, int], bytes] = {}
    for sizes, fmt in ((DIB_SIZES, "bmp"), (PNG_SIZES, "png")):
        buf = BytesIO()
        img.save(buf, format="ICO", sizes=sizes, bitmap_format=fmt)
        blob = buf.getvalue()
        _, _, count = ICONDIR.unpack_from(blob, 0)
        assert count == len(sizes), "Pillow entry count mismatch"
        for i in range(count):
            w, h, _, _, _, _, byte_len, offset = ICONDIRENTRY.unpack_from(blob, 6 + 16 * i)
            size = (w or 256, h or 256)
            payload = blob[offset : offset + byte_len]
            if fmt == "bmp":
                # Pillow omits the ICO AND mask for 32bpp DIBs; append the
                # required all-zero mask (1 bit/pixel, rows DWORD-aligned).
                width, height = size
                mask_bytes = height * ((width + 31) // 32 * 4)
                assert byte_len == 40 + width * height * 4, "unexpected DIB layout"
                payload += b"\0" * mask_bytes
            frames[size] = payload
    assert sorted(frames) == sorted(SIZES), "size set mismatch"
    return [(size, frames[size]) for size in SIZES]


def write_ico(dst: Path, frames: list[tuple[tuple[int, int], bytes]]) -> None:
    """Assemble one ICONDIR with DIB entries first and the PNG 256 last."""
    out = bytearray(ICONDIR.pack(0, 1, len(frames)))
    offset = 6 + 16 * len(frames)
    for (w, h), payload in frames:
        out += ICONDIRENTRY.pack(
            w if w < 256 else 0,
            h if h < 256 else 0,
            0, 0, 0, 32,
            len(payload), offset,
        )
        offset += len(payload)
    for _, payload in frames:
        out += payload
    dst.write_bytes(bytes(out))


def verify_ico(dst: Path, img: Image.Image) -> None:
    """Pin the mixed DIB/PNG layout so a Pillow default change can't regress it."""
    data = dst.read_bytes()
    magic, kind, count = ICONDIR.unpack_from(data, 0)
    assert (magic, kind, count) == (0, 1, len(SIZES)), "bad ICONDIR"
    offsets = []
    for i, (w, h) in enumerate(SIZES):
        bw, bh, _, _, _, bits, byte_len, offset = ICONDIRENTRY.unpack_from(data, 6 + 16 * i)
        assert (bw or 256, bh or 256) == (w, h), "size/order mismatch"
        assert bits == 32, "expected 32bpp entries"
        payload = data[offset : offset + byte_len]
        assert len(payload) == byte_len and offset >= 6 + 16 * count, "truncated/overlapping entry"
        offsets.append((offset, offset + byte_len))
        if (w, h) == (256, 256):
            assert (bw, bh) == (0, 0) and payload.startswith(PNG_SIG), "256 entry must be PNG"
        else:
            bi_size, bi_w, bi_h, planes, bi_bits, compression = struct.unpack_from("<IiiHHI", payload, 0)
            mask_bytes = h * ((w + 31) // 32 * 4)
            assert (bi_size, bi_w, bi_h, planes, bi_bits, compression) == (40, w, 2 * h, 1, 32, 0)
            assert byte_len == 40 + w * h * 4 + mask_bytes, "small entry must be DIB + AND mask"
            assert payload[40 + w * h * 4 :] == b"\0" * mask_bytes, "AND mask must be zero"
    assert sorted(offsets) == offsets and offsets[0][0] == 6 + 16 * count, "non-contiguous payloads"
    with Image.open(dst) as reopened:
        assert sorted(reopened.info.get("sizes", [])) == sorted(SIZES), "Pillow reopen size mismatch"
        for w, h in SIZES:
            expected = img.copy()
            expected.thumbnail((w, h), Image.Resampling.LANCZOS, reducing_gap=None)
            got = reopened.ico.getimage((w, h)).convert("RGBA").tobytes()
            want = expected.convert("RGBA").tobytes()
            assert got == want, f"pixel mismatch at {w}x{h}"


def main() -> None:
    root = Path(__file__).resolve().parent.parent
    for src_name, dst_name in JOBS:
        src = root / "assets" / src_name
        dst = root / "assets" / dst_name
        with Image.open(src) as im:
            img = im.convert("RGBA") if im.mode != "RGBA" else im.copy()
        write_ico(dst, frame_payloads(img))
        verify_ico(dst, img)
        kinds = ["DIB" if s != (256, 256) else "PNG" for s in SIZES]
        print(f"{dst}: {list(zip(SIZES, kinds))} - OK")


if __name__ == "__main__":
    main()
