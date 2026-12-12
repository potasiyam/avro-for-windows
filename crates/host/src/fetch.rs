//! WinHttp release fetch + targeted JSON extraction (issue #135).
//!
//! RISK DOCUMENTATION (why no `serde_json` here): the workspace already uses
//! `serde_json`, but only in `crates/parser-capi`; the host crate does not
//! depend on it, and adding a full JSON dependency to always-on tray code for
//! four string fields is not justified. The extraction below is therefore a
//! targeted scanner with these known limits:
//!   * it matches the FIRST occurrence of a key, without tracking JSON object
//!     nesting or duplicate keys; GitHub's `releases/latest` order is stable
//!     (top-level `html_url`/`tag_name` precede `assets`/`body`), so the first
//!     match is the top-level field today — a change in that order or a
//!     duplicate key inside `body` could return the wrong value;
//!   * it decodes the common JSON escapes but maps unknown `\\uXXXX` escapes
//!     conservatively; a release summary is display-only, never parsed code;
//!   * asset discovery scans every `"name"` field, which is exactly what we
//!     want for the assets array but is not a schema-aware asset walk.
//!
//! The risk is bounded: all extracted strings go to a version comparison, a
//! display-only balloon summary, a URL that is prefix-validated by the
//! caller, and asset NAMES appended to the fixed release-download prefix
//! (never a response-supplied URL). The downloaded setup bundle is executed
//! only after its SHA-256 matches the release's own published `.sha256`
//! sidecar (`update::verify_and_launch`, hashed from the same held handle).

use std::ffi::c_void;

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

/// windows-rs 0.62.2 exposes WinHttp handles as raw `HINTERNET` (= `*mut c_void`)
/// and returns null on failure rather than a `Result`.
type HttpHandle = *mut c_void;

pub const RELEASE_HOST: &str = "api.github.com";
pub const RELEASE_PATH: &str = "/repos/potasiyam/avro-for-windows/releases/latest";
/// Only URLs under this prefix are ever handed to `ShellExecuteW`.
pub const RELEASE_PAGE_PREFIX: &str = "https://github.com/potasiyam/avro-for-windows/releases/";
/// Host serving release assets (the browser download host; WinHttp follows
/// its redirect to the object store automatically).
pub const DOWNLOAD_HOST: &str = "github.com";
/// Asset path prefix: `<prefix><tag>/<asset-name>`.
pub const DOWNLOAD_PATH_PREFIX: &str = "/potasiyam/avro-for-windows/releases/download/";
const USER_AGENT: PCWSTR = w!("AvroKeyboard-UpdateCheck/1");
const MAX_JSON_BYTES: usize = 1_000_000;
/// The setup bundle is tens of MB; the cap only stops a runaway response.
const MAX_ASSET_BYTES: usize = 512 * 1024 * 1024;
/// A `.sha256` sidecar is one line.
const MAX_SIDECAR_BYTES: usize = 64 * 1024;
/// Per-read cap for the streaming body loop: `WinHttpQueryDataAvailable`
/// can report an arbitrarily large amount, so the buffer is bounded here.
const MAX_READ_CHUNK: usize = 64 * 1024;
/// Per-read receive timeout for the release JSON / sidecar.
const SMALL_RECV_TIMEOUT_MS: i32 = 10_000;
/// Per-read receive timeout for the setup bundle download.
const DOWNLOAD_RECV_TIMEOUT_MS: i32 = 60_000;
/// Prefix of the setup-bundle asset names (`AvroKeyboardSetup-<ver>.exe`).
pub const SETUP_ASSET_PREFIX: &str = "AvroKeyboardSetup-";

/// The fields the tray needs from a release. `summary` is a display-only
/// one-line excerpt of `body`; the asset fields are NAMES (never URLs) that
/// the caller appends to the fixed download prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub summary: String,
    pub html_url: String,
    /// First `.sha256` asset in the release (the MSI sidecar today).
    pub sha256_asset: Option<String>,
    /// `AvroKeyboardSetup-<version>[-arm64].exe` for this build's arch.
    pub setup_asset: Option<String>,
    /// The `.sha256` sidecar of `setup_asset`, when the release publishes it.
    pub setup_sha256_asset: Option<String>,
}

/// Null-terminated UTF-16 for the WinHttp `Param<PCWSTR>` endpoints (`w!`
/// requires a literal, so the configured constants are encoded here).
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Fetch and parse the latest release. All failures are returned as strings;
/// the caller logs only a count (issue #66 log gate — no user content).
pub fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let json = String::from_utf8(fetch_bytes(
        RELEASE_HOST,
        RELEASE_PATH,
        MAX_JSON_BYTES,
        SMALL_RECV_TIMEOUT_MS,
    )?)
    .map_err(|e| format!("release JSON is not UTF-8: {e}"))?;
    parse_release(&json).ok_or_else(|| "release JSON missing required fields".to_string())
}

/// Path of one release asset under the fixed download prefix.
pub fn asset_download_path(tag: &str, asset: &str) -> String {
    format!("{DOWNLOAD_PATH_PREFIX}{tag}/{asset}")
}

/// Fetch a small text asset (the `.sha256` sidecar) from the release.
pub fn fetch_asset_text(tag: &str, asset: &str) -> Result<String, String> {
    let path = asset_download_path(tag, asset);
    let bytes = fetch_bytes(
        DOWNLOAD_HOST,
        &path,
        MAX_SIDECAR_BYTES,
        SMALL_RECV_TIMEOUT_MS,
    )?;
    String::from_utf8(bytes).map_err(|e| format!("asset is not UTF-8: {e}"))
}

/// Stream one release asset into `file` (the caller owns the handle).
/// Returns the byte count; the caller hashes the SAME handle afterwards.
pub fn download_asset_to_file(
    tag: &str,
    asset: &str,
    file: &mut std::fs::File,
) -> Result<u64, String> {
    use std::io::Write;
    let path = asset_download_path(tag, asset);
    let mut written = 0u64;
    get(
        DOWNLOAD_HOST,
        &path,
        MAX_ASSET_BYTES,
        DOWNLOAD_RECV_TIMEOUT_MS,
        &mut |chunk| {
            file.write_all(chunk)
                .map_err(|e| format!("asset write failed: {e}"))?;
            written += chunk.len() as u64;
            Ok(())
        },
    )?;
    Ok(written)
}

fn fetch_bytes(
    host: &str,
    path: &str,
    max_bytes: usize,
    recv_timeout_ms: i32,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    get(host, path, max_bytes, recv_timeout_ms, &mut |chunk| {
        out.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(out)
}

/// One HTTPS GET whose body streams into `sink`. Every handle is closed on
/// every path and the sink error aborts the transfer.
fn get(
    host: &str,
    path: &str,
    max_bytes: usize,
    recv_timeout_ms: i32,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    // SAFETY: WinHttp session is opened with automatic proxy, bounded by
    // WinHttpSetTimeouts below, and every handle is closed on every path.
    unsafe {
        let session = WinHttpOpen(
            USER_AGENT,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen returned a null handle".to_string());
        }
        let result = fetch_with_session(session, host, path, max_bytes, recv_timeout_ms, sink);
        let _ = WinHttpCloseHandle(session);
        result
    }
}

// SAFETY: `session` is the live handle returned by WinHttpOpen and owned by
// the caller of this helper; it is closed there after this returns.
unsafe fn fetch_with_session(
    session: HttpHandle,
    host: &str,
    path: &str,
    max_bytes: usize,
    recv_timeout_ms: i32,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let host = wide(host);
    let connect = WinHttpConnect(session, PCWSTR(host.as_ptr()), 443, 0);
    if connect.is_null() {
        return Err("WinHttpConnect returned a null handle".to_string());
    }
    let result = fetch_with_connect(connect, path, max_bytes, recv_timeout_ms, sink);
    let _ = WinHttpCloseHandle(connect);
    result
}

// SAFETY: `connect` is owned by the caller and closed there; the request
// handle created here is closed on every return path below.
unsafe fn fetch_with_connect(
    connect: HttpHandle,
    path: &str,
    max_bytes: usize,
    recv_timeout_ms: i32,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let path = wide(path);
    let request = WinHttpOpenRequest(
        connect,
        w!("GET"),
        PCWSTR(path.as_ptr()),
        PCWSTR::null(),
        PCWSTR::null(),
        std::ptr::null(),
        WINHTTP_FLAG_SECURE,
    );
    if request.is_null() {
        return Err("WinHttpOpenRequest returned a null handle".to_string());
    }
    let result = read_request(request, max_bytes, recv_timeout_ms, sink);
    let _ = WinHttpCloseHandle(request);
    result
}

// SAFETY: `request` is the live request handle owned by fetch_with_connect;
// all buffers are local and live for the duration of their WinHttp calls.
unsafe fn read_request(
    request: HttpHandle,
    max_bytes: usize,
    recv_timeout_ms: i32,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    // Bound the UI-thread stall: a hung network must not freeze the tray.
    WinHttpSetTimeouts(request, 5_000, 5_000, 30_000, recv_timeout_ms)
        .map_err(|e| format!("WinHttpSetTimeouts failed: {e}"))?;
    WinHttpSendRequest(request, None, None, 0, 0, 0)
        .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
    WinHttpReceiveResponse(request, std::ptr::null_mut())
        .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

    // A 404 (asset missing) or any error page must never be treated as
    // content: without this, a 404 HTML body would be hashed as if it were
    // the installer (mismatch at best, a misleading one at worst).
    let mut status = 0u32;
    let mut len = std::mem::size_of::<u32>() as u32;
    WinHttpQueryHeaders(
        request,
        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
        PCWSTR::null(),
        Some((&mut status as *mut u32).cast()),
        &mut len,
        std::ptr::null_mut(),
    )
    .map_err(|e| format!("WinHttpQueryHeaders failed: {e}"))?;
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }

    let mut total = 0usize;
    loop {
        let mut available = 0u32;
        WinHttpQueryDataAvailable(request, &mut available)
            .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
        if available == 0 {
            break;
        }
        let chunk = (available as usize).min(MAX_READ_CHUNK);
        let mut buf = vec![0u8; chunk];
        let mut read = 0u32;
        WinHttpReadData(request, buf.as_mut_ptr().cast(), chunk as u32, &mut read)
            .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
        if read == 0 {
            break;
        }
        total += read as usize;
        if total > max_bytes {
            return Err("response exceeds the size cap".to_string());
        }
        sink(&buf[..read as usize])?;
    }
    Ok(())
}

/// First JSON string value for `key`, with the common escapes decoded. See the
/// module docs for the scope/risk of this targeted scanner.
fn json_string_field(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let after_key = json.find(&needle)? + needle.len();
    let rest = &json[after_key..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let mut chars = rest.strip_prefix('"')?.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000C}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if hex.len() != 4 {
                        return None;
                    }
                    let cp = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                }
                other => out.push(other),
            },
            _ => out.push(c),
        }
    }
    None
}

/// One-line, bounded excerpt of a release body for the balloon tip.
pub fn summarize_body(body: &str) -> String {
    let first = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let mut out: String = first.chars().take(160).collect();
    if first.chars().count() > 160 {
        out.push_str("...");
    }
    out
}

/// Every `"name"` string in document order (release title first, then the
/// assets array). Callers filter by prefix/suffix.
fn asset_names(json: &str) -> Vec<String> {
    let needle = "\"name\"";
    let mut out = Vec::new();
    let mut from = 0usize;
    while from < json.len() {
        let Some(rel) = json[from..].find(needle) else {
            break;
        };
        let at = from + rel;
        if let Some(name) = json_string_field(&json[at..], "name") {
            out.push(name);
        }
        from = at + needle.len();
    }
    out
}

/// The setup bundle for this build's architecture: `AvroKeyboardSetup-*.exe`
/// with `-arm64` iff the host is aarch64 (the x64 bundle has no suffix).
pub fn pick_setup_asset(names: &[String], arch: &str) -> Option<String> {
    let want_arm64 = arch == "aarch64";
    names
        .iter()
        .find(|n| {
            n.starts_with(SETUP_ASSET_PREFIX)
                && n.ends_with(".exe")
                && n.contains("-arm64") == want_arm64
        })
        .cloned()
}

/// The version embedded in a setup asset name:
/// `AvroKeyboardSetup-<version>[-arm64].exe` -> `<version>`.
pub fn setup_asset_version(asset: &str) -> Option<&str> {
    let rest = asset
        .strip_prefix(SETUP_ASSET_PREFIX)?
        .strip_suffix(".exe")?;
    Some(rest.strip_suffix("-arm64").unwrap_or(rest))
}

/// The release tag and the setup asset must name the SAME version: the tag
/// is `v<version>` and the asset is `AvroKeyboardSetup-<version>...exe`. A
/// release whose tag says one version while its bundle says another is never
/// offered for install (the artifact, not just the tag, must be the version
/// the user consented to).
pub fn setup_asset_matches_tag(tag: &str, asset: &str) -> bool {
    let tag = tag.trim();
    let version = tag
        .strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(tag);
    setup_asset_version(asset) == Some(version)
}

pub fn parse_release(json: &str) -> Option<ReleaseInfo> {
    let tag = json_string_field(json, "tag_name")?;
    let names = asset_names(json);
    // Version gate: an asset whose embedded version differs from the tag is
    // not installable, however plausible its name looks.
    let setup_asset = pick_setup_asset(&names, std::env::consts::ARCH)
        .filter(|asset| setup_asset_matches_tag(&tag, asset));
    let setup_sha256_asset = setup_asset.as_ref().and_then(|exe| {
        let sidecar = format!("{exe}.sha256");
        names.contains(&sidecar).then_some(sidecar)
    });
    Some(ReleaseInfo {
        tag,
        summary: summarize_body(&json_string_field(json, "body").unwrap_or_default()),
        html_url: json_string_field(json, "html_url")?,
        sha256_asset: names.iter().find(|n| n.ends_with(".sha256")).cloned(),
        setup_asset,
        setup_sha256_asset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
  "html_url": "https://github.com/potasiyam/avro-for-windows/releases/tag/v0.1.0",
  "id": 42,
  "tag_name": "v0.1.0",
  "name": "Release 0.1.0",
  "draft": false,
  "assets": [
    { "name": "AvroKeyboard-0.1.0.msi", "size": 12345 },
    { "name": "AvroKeyboard-0.1.0.msi.sha256", "size": 64 }
  ],
  "body": "First line of notes.\r\nSecond line with more.\r\n"
}"#;

    #[test]
    fn parses_every_required_field_from_a_release_shape() {
        let r = parse_release(SAMPLE).expect("sample parses");
        assert_eq!(r.tag, "v0.1.0");
        assert_eq!(r.summary, "First line of notes.");
        assert_eq!(
            r.html_url,
            "https://github.com/potasiyam/avro-for-windows/releases/tag/v0.1.0"
        );
        assert_eq!(
            r.sha256_asset.as_deref(),
            Some("AvroKeyboard-0.1.0.msi.sha256")
        );
        // This release predates the setup bundle: no install path.
        assert_eq!(r.setup_asset, None);
        assert_eq!(r.setup_sha256_asset, None);
    }

    #[test]
    fn decodes_common_json_escapes() {
        let json = r#"{"tag_name":"v1.0.0-\u0061lpha\u002d1","html_url":"https://github.com/x","body":"a\"quote\" \\ slash\t tab"}"#;
        let r = parse_release(json).expect("escapes parse");
        assert_eq!(r.tag, "v1.0.0-alpha-1");
        assert_eq!(r.summary, "a\"quote\" \\ slash\t tab");
    }

    #[test]
    fn missing_required_fields_fail_closed() {
        assert!(parse_release(r#"{"tag_name":"v1.0.0"}"#).is_none());
        assert!(parse_release(r#"{"html_url":"https://x"}"#).is_none());
        assert!(parse_release("not json").is_none());
    }

    #[test]
    fn optional_fields_degrade_to_empty_or_none() {
        let json = r#"{"tag_name":"v1.0.0","html_url":"https://github.com/x"}"#;
        let r = parse_release(json).expect("minimal release parses");
        assert_eq!(r.summary, "");
        assert_eq!(r.sha256_asset, None);
        assert_eq!(r.setup_asset, None);
    }

    #[test]
    fn summary_skips_blank_lines_and_truncates() {
        assert_eq!(summarize_body("\n  \nhello\nworld"), "hello");
        let long = "x".repeat(200);
        let s = summarize_body(&long);
        assert_eq!(s.chars().count(), 163); // 160 + "..."
        assert!(s.ends_with("..."));
    }

    #[test]
    fn endpoint_constants_are_the_public_releases_api() {
        // Drift tripwire: the WinHttp calls use these exact constants.
        assert_eq!(RELEASE_HOST, "api.github.com");
        assert_eq!(
            RELEASE_PATH,
            "/repos/potasiyam/avro-for-windows/releases/latest"
        );
    }

    #[test]
    fn url_prefix_guard_matches_only_our_release_pages() {
        let good = format!("{RELEASE_PAGE_PREFIX}tag/v0.1.0");
        let bad = "file:///C:/Windows/System32/calc.exe";
        assert!(good.starts_with(RELEASE_PAGE_PREFIX));
        assert!(!bad.starts_with(RELEASE_PAGE_PREFIX));
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn setup_asset_is_picked_for_the_host_architecture() {
        let all = names(&[
            "AvroKeyboard-0.1.0.msi",
            "AvroKeyboard-0.1.0.msi.sha256",
            "AvroKeyboardSetup-0.1.0.exe",
            "AvroKeyboardSetup-0.1.0.exe.sha256",
            "AvroKeyboardSetup-0.1.0-arm64.exe",
            "AvroKeyboardSetup-0.1.0-arm64.exe.sha256",
        ]);
        assert_eq!(
            pick_setup_asset(&all, "x86_64").as_deref(),
            Some("AvroKeyboardSetup-0.1.0.exe")
        );
        assert_eq!(
            pick_setup_asset(&all, "aarch64").as_deref(),
            Some("AvroKeyboardSetup-0.1.0-arm64.exe")
        );
        assert_eq!(pick_setup_asset(&[], "x86_64"), None);
        assert_eq!(
            pick_setup_asset(&names(&["AvroKeyboard-1.msi"]), "x86_64"),
            None
        );
    }

    #[test]
    fn parse_release_exposes_the_setup_pair_only_when_published() {
        let json = r#"{"tag_name":"v0.1.0","html_url":"https://github.com/x","assets":[
            {"name":"AvroKeyboard-0.1.0.msi"},
            {"name":"AvroKeyboard-0.1.0.msi.sha256"},
            {"name":"AvroKeyboardSetup-0.1.0.exe"},
            {"name":"AvroKeyboardSetup-0.1.0.exe.sha256"}]}"#;
        let r = parse_release(json).expect("parses");
        assert_eq!(
            r.setup_asset.as_deref(),
            Some("AvroKeyboardSetup-0.1.0.exe")
        );
        assert_eq!(
            r.setup_sha256_asset.as_deref(),
            Some("AvroKeyboardSetup-0.1.0.exe.sha256")
        );
        // The legacy field still points at the first .sha256 (the MSI one).
        assert_eq!(
            r.sha256_asset.as_deref(),
            Some("AvroKeyboard-0.1.0.msi.sha256")
        );
    }

    #[test]
    fn setup_without_its_sidecar_is_not_installable() {
        let json = r#"{"tag_name":"v0.1.0","html_url":"https://github.com/x","assets":[
            {"name":"AvroKeyboardSetup-0.1.0.exe"}]}"#;
        let r = parse_release(json).expect("parses");
        assert_eq!(
            r.setup_asset.as_deref(),
            Some("AvroKeyboardSetup-0.1.0.exe")
        );
        assert_eq!(r.setup_sha256_asset, None);
    }

    #[test]
    fn setup_asset_version_is_extracted_for_both_architectures() {
        assert_eq!(
            setup_asset_version("AvroKeyboardSetup-0.1.0.exe"),
            Some("0.1.0")
        );
        assert_eq!(
            setup_asset_version("AvroKeyboardSetup-0.1.0-alpha.4-arm64.exe"),
            Some("0.1.0-alpha.4")
        );
        assert_eq!(setup_asset_version("AvroKeyboard-0.1.0.msi"), None);
        assert_eq!(setup_asset_version("AvroKeyboardSetup-.exe"), Some(""));
    }

    #[test]
    fn setup_asset_must_name_the_tagged_version() {
        assert!(setup_asset_matches_tag(
            "v0.1.0",
            "AvroKeyboardSetup-0.1.0.exe"
        ));
        assert!(setup_asset_matches_tag(
            "v0.1.0-alpha.4",
            "AvroKeyboardSetup-0.1.0-alpha.4-arm64.exe"
        ));
        // Leading V is accepted like every other tag comparison.
        assert!(setup_asset_matches_tag(
            "V0.1.0",
            "AvroKeyboardSetup-0.1.0.exe"
        ));
        // Tag says one version, artifact another: never installable.
        assert!(!setup_asset_matches_tag(
            "v0.2.0",
            "AvroKeyboardSetup-0.1.0.exe"
        ));
        assert!(!setup_asset_matches_tag(
            "v0.1.0",
            "AvroKeyboardSetup-0.1.0-alpha.4.exe"
        ));
    }

    #[test]
    fn release_whose_asset_version_differs_from_the_tag_is_not_installable() {
        let json = r#"{"tag_name":"v0.2.0","html_url":"https://github.com/x","assets":[
            {"name":"AvroKeyboardSetup-0.1.0.exe"},
            {"name":"AvroKeyboardSetup-0.1.0.exe.sha256"}]}"#;
        let r = parse_release(json).expect("parses");
        assert_eq!(r.setup_asset, None);
        assert_eq!(r.setup_sha256_asset, None);
    }

    #[test]
    fn download_path_stays_under_the_fixed_release_prefix() {
        let p = asset_download_path("v0.1.0", "AvroKeyboardSetup-0.1.0.exe");
        assert_eq!(
            p,
            "/potasiyam/avro-for-windows/releases/download/v0.1.0/AvroKeyboardSetup-0.1.0.exe"
        );
        assert!(p.starts_with(DOWNLOAD_PATH_PREFIX));
    }
}
