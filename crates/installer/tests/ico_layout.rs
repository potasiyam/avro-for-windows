//! Read-only pin on the shipped ICO layout (#151).
//!
//! Classic `LoadImage` / titlebar / taskbar paths do not decode
//! PNG-compressed small ICO entries, so the small sizes (16/32/48/64) must
//! stay DIB (BMP) entries with only the 256x256 stored as PNG. The ICOs are committed
//! binaries and nothing in the build regenerates them, so this test is the
//! guard against someone re-running a plain `Pillow img.save(..., format="ICO")`
//! (which writes PNG for every size) and silently reintroducing the bug.
//!
//! No generation code lives here on purpose: the artwork source is the
//! avro-icons project (`I:/projects/avro-icons`, `masters/*.svg`), not a
//! script in this repo.
//!
//! Recipe if the masters ever change (run once, by hand, commit the result):
//! render each SVG size to RGBA PNG - `sizes/` exports at 48 px and below,
//! `masters/` at 64 px and up (the avro-icons README rule) - then pack one
//! ICONDIR: the four small sizes (16/32/48/64) as 32bpp DIB payloads
//! (BITMAPINFOHEADER with `biHeight = 2h`, BGRA rows bottom-up, plus a 1bpp
//! AND mask derived from alpha) and the 256x256 entry as a PNG. A plain
//! `Pillow img.save(..., format="ICO")` writes PNG for every size and is
//! exactly the regression this test catches.

use std::path::PathBuf;

const EXPECTED_WIDTHS: [u16; 5] = [16, 32, 48, 64, 256];
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

fn assets_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
}

fn u16_at(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn i32_at(b: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// Asserts the mixed DIB/PNG layout for one shipped ICO.
fn check_ico(name: &str) {
    let path = assets_dir().join(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));

    // ICONDIR
    assert_eq!(u16_at(&bytes, 0), 0, "{name}: reserved must be 0");
    assert_eq!(u16_at(&bytes, 2), 1, "{name}: type must be 1 (icon)");
    let count = u16_at(&bytes, 4);
    assert_eq!(
        count as usize,
        EXPECTED_WIDTHS.len(),
        "{name}: entry count changed - update the size ladder deliberately"
    );

    let mut expected_offset = 6 + 16 * count as usize;
    for (i, &expected_w) in EXPECTED_WIDTHS.iter().enumerate() {
        let e = 6 + 16 * i;
        let w = if bytes[e] == 0 { 256 } else { bytes[e] as u16 };
        let h = if bytes[e + 1] == 0 {
            256
        } else {
            bytes[e + 1] as u16
        };
        let planes = u16_at(&bytes, e + 4);
        let bitcount = u16_at(&bytes, e + 6);
        let size = u32_at(&bytes, e + 8) as usize;
        let off = u32_at(&bytes, e + 12) as usize;

        assert_eq!((w, h), (expected_w, expected_w), "{name} entry {i}: size");
        // ICONDIRENTRY planes/bitcount are conventional for ICOs: DIB
        // entries carry the real 32bpp depth here, while a PNG payload
        // carries its own IHDR bit depth and leaves both fields 0.
        assert_eq!(planes, 0, "{name} entry {i}: planes");
        assert_eq!(off, expected_offset, "{name} entry {i}: contiguous offset");
        assert!(
            off + size <= bytes.len(),
            "{name} entry {i}: payload runs past EOF"
        );

        let payload = &bytes[off..off + size];
        let is_png =
            payload.len() >= PNG_SIGNATURE.len() && payload[..PNG_SIGNATURE.len()] == PNG_SIGNATURE;
        if i + 1 == EXPECTED_WIDTHS.len() {
            // 256: PNG is the documented choice (a DIB that size is huge).
            assert!(is_png, "{name} entry {i} (256): expected PNG payload");
            assert_eq!(bitcount, 0, "{name} entry {i} (PNG): bitcount");
        } else {
            // The #151 regression: small entries PNG-compressed are ignored by
            // classic icon paths.
            assert!(
                !is_png,
                "{name} entry {i} ({expected_w}px): must be a DIB entry, not PNG"
            );
            assert_eq!(bitcount, 32, "{name} entry {i} (DIB): bitcount");
            assert!(
                payload.len() >= 40,
                "{name} entry {i}: short BITMAPINFOHEADER"
            );
            let bi_size = u32_at(payload, 0);
            let bi_width = i32_at(payload, 4);
            let bi_height = i32_at(payload, 8);
            let bi_planes = u16_at(payload, 12);
            let bi_bitcount = u16_at(payload, 14);
            let bi_compression = u32_at(payload, 16);
            assert_eq!(bi_size, 40, "{name} entry {i}: BITMAPINFOHEADER size");
            assert_eq!(bi_width, expected_w as i32, "{name} entry {i}: biWidth");
            assert_eq!(
                bi_height,
                2 * expected_w as i32,
                "{name} entry {i}: biHeight (color + AND mask)"
            );
            // biHeight = 2h declares an XOR bitmap plus a 1bpp AND mask
            // (rows DWORD-aligned); omitting those mask bytes passes LoadImage
            // but breaks stricter legacy icon decoders.
            let xor_bytes = (expected_w as usize) * (expected_w as usize) * 4;
            let and_mask_bytes = (expected_w as usize) * (((expected_w as usize + 31) / 32) * 4);
            assert_eq!(
                size,
                40 + xor_bytes + and_mask_bytes,
                "{name} entry {i}: DIB payload must include the 1bpp AND mask"
            );
            assert_eq!(bi_planes, 1, "{name} entry {i}: biPlanes");
            assert_eq!(bi_bitcount, 32, "{name} entry {i}: biBitCount");
            assert_eq!(bi_compression, 0, "{name} entry {i}: must be BI_RGB");
        }
        expected_offset += size;
    }
    assert_eq!(
        expected_offset,
        bytes.len(),
        "{name}: trailing bytes after the last entry"
    );
}

#[test]
fn avro_ico_has_dib_small_entries() {
    check_ico("avro.ico");
}

#[test]
fn avro_ink_ico_has_dib_small_entries() {
    check_ico("avro-ink.ico");
}
