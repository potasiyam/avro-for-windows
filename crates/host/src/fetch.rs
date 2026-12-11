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
//!   * `sha256_asset_name` scans every `"name"` field, which is exactly what
//!     we want for the assets array but is not a schema-aware asset walk.
//!
//! The risk is bounded: all extracted strings go to a version comparison, a
//! display-only balloon summary, and a URL that is prefix-validated by the
//! caller before `ShellExecuteW`. No field is ever executed or deserialized
//! into a typed object. If GitHub changes its response shape, the worst case
//! is a failed/no detection, not a wrong install (there is no install path in
//! this stage; see the signing-era TODOs in the issue).

use std::ffi::c_void;

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
};

/// windows-rs 0.62.2 exposes WinHttp handles as raw `HINTERNET` (= `*mut c_void`)
/// and returns null on failure rather than a `Result`.
type HttpHandle = *mut c_void;

pub const RELEASE_HOST: &str = "api.github.com";
pub const RELEASE_PATH: &str = "/repos/potasiyam/avro-for-windows/releases/latest";
/// Only URLs under this prefix are ever handed to `ShellExecuteW`.
pub const RELEASE_PAGE_PREFIX: &str = "https://github.com/potasiyam/avro-for-windows/releases/";
const USER_AGENT: PCWSTR = w!("AvroKeyboard-UpdateCheck/1");
const MAX_JSON_BYTES: usize = 1_000_000;

/// The fields the tray needs from a release. `summary` is a display-only
/// one-line excerpt of `body`; `sha256_asset` is the `.sha256` sidecar name
/// (captured now for the signing-era downloader, unused while notify-only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub summary: String,
    pub html_url: String,
    pub sha256_asset: Option<String>,
}

/// Null-terminated UTF-16 for the WinHttp `Param<PCWSTR>` endpoints (`w!`
/// requires a literal, so the configured constants are encoded here).
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Fetch and parse the latest release. All failures are returned as strings;
/// the caller logs only a count (issue #66 log gate — no user content).
pub fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let json = fetch_releases_json()?;
    parse_release(&json).ok_or_else(|| "release JSON missing required fields".to_string())
}

fn fetch_releases_json() -> Result<String, String> {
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
        let body = fetch_with_session(session);
        let _ = WinHttpCloseHandle(session);
        body
    }
}

// SAFETY: `session` is the live handle returned by WinHttpOpen and owned by
// the caller of this helper; it is closed there after this returns.
unsafe fn fetch_with_session(session: HttpHandle) -> Result<String, String> {
    let host = wide(RELEASE_HOST);
    let connect = WinHttpConnect(session, PCWSTR(host.as_ptr()), 443, 0);
    if connect.is_null() {
        return Err("WinHttpConnect returned a null handle".to_string());
    }
    let body = fetch_with_connect(connect);
    let _ = WinHttpCloseHandle(connect);
    body
}

// SAFETY: `connect` is owned by the caller and closed there; the request
// handle created here is closed on every return path below.
unsafe fn fetch_with_connect(connect: HttpHandle) -> Result<String, String> {
    let path = wide(RELEASE_PATH);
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
    let body = read_request(request);
    let _ = WinHttpCloseHandle(request);
    body
}

// SAFETY: `request` is the live request handle owned by fetch_with_connect;
// all buffers are local and live for the duration of their WinHttp calls.
unsafe fn read_request(request: HttpHandle) -> Result<String, String> {
    // Bound the UI-thread stall: a hung network must not freeze the tray.
    WinHttpSetTimeouts(request, 5_000, 5_000, 5_000, 10_000)
        .map_err(|e| format!("WinHttpSetTimeouts failed: {e}"))?;
    WinHttpSendRequest(request, None, None, 0, 0, 0)
        .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
    WinHttpReceiveResponse(request, std::ptr::null_mut())
        .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

    let mut bytes = Vec::new();
    loop {
        let mut available = 0u32;
        WinHttpQueryDataAvailable(request, &mut available)
            .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
        if available == 0 {
            break;
        }
        let mut buf = vec![0u8; available as usize];
        let mut read = 0u32;
        WinHttpReadData(request, buf.as_mut_ptr().cast(), available, &mut read)
            .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..read as usize]);
        if bytes.len() > MAX_JSON_BYTES {
            return Err("release JSON exceeds the size cap".to_string());
        }
    }
    String::from_utf8(bytes).map_err(|e| format!("release JSON is not UTF-8: {e}"))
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

/// Name of the first asset whose `name` ends in `.sha256` (the sidecar the
/// signing-era downloader will verify). No match is not an error today.
fn sha256_asset_name(json: &str) -> Option<String> {
    let needle = "\"name\"";
    let mut from = 0usize;
    while from < json.len() {
        let rel = json[from..].find(needle)?;
        let at = from + rel;
        if let Some(name) = json_string_field(&json[at..], "name") {
            if name.ends_with(".sha256") {
                return Some(name);
            }
        }
        from = at + needle.len();
    }
    None
}

pub fn parse_release(json: &str) -> Option<ReleaseInfo> {
    Some(ReleaseInfo {
        tag: json_string_field(json, "tag_name")?,
        summary: summarize_body(&json_string_field(json, "body").unwrap_or_default()),
        html_url: json_string_field(json, "html_url")?,
        sha256_asset: sha256_asset_name(json),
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
}
