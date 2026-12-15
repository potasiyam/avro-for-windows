//! Pure update-scheduling logic (issue #135). No OS calls, no logging: every
//! function here is deterministic and unit-tested so the tray wiring in
//! `main.rs` stays a thin shell. The network fetch lives in `fetch.rs`.

use std::cmp::Ordering;
use std::time::Duration;

/// Baseline interval between automatic checks: 24 h.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Jitter window ADDED to the baseline: 0..2 h. Spreads first checks across
/// installs so a release does not stampede the API at one instant.
pub const JITTER_WINDOW: Duration = Duration::from_secs(2 * 60 * 60);
/// Failure backoff ladder: 1 h -> 6 h -> 24 h (capped at the baseline).
pub const BACKOFF_SCHEDULE: [Duration; 3] = [
    Duration::from_secs(60 * 60),
    Duration::from_secs(6 * 60 * 60),
    CHECK_INTERVAL,
];

/// One alphanumeric run from a prerelease label. `alpha-1` -> [Text("alpha"), Num(1)].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Num(u64),
    Text(String),
}

/// A parsed tag: numeric `major.minor.patch` prefix plus prerelease tokens.
/// An empty label means a stable release, which outranks every prerelease.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedTag {
    numbers: [u64; 3],
    label: Vec<Token>,
}

/// Split a prerelease label into numeric / text runs on any separator
/// (`-`, `.`, `_`). Text is lowercased so `RC.1` and `rc-1` order alike.
fn split_tokens(label: &str) -> Vec<Token> {
    fn flush(cur: &mut String, out: &mut Vec<Token>) {
        if cur.is_empty() {
            return;
        }
        if let Ok(n) = cur.parse::<u64>() {
            out.push(Token::Num(n));
        } else {
            out.push(Token::Text(cur.to_ascii_lowercase()));
        }
        cur.clear();
    }

    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch);
        } else {
            flush(&mut cur, &mut out);
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// Parse `v0.0.0-alpha-1` / `0.0.0-alpha-1` / `1.2.3` into comparable parts.
/// A missing minor/patch defaults to 0; a malformed numeric prefix is None.
fn parse_tag(tag: &str) -> Option<ParsedTag> {
    let s = tag.trim();
    let s = s
        .strip_prefix('v')
        .or_else(|| s.strip_prefix('V'))
        .unwrap_or(s);
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut numbers = [0u64; 3];
    let mut n = 0usize;
    while n < 3 && i < bytes.len() && bytes[i].is_ascii_digit() {
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        numbers[n] = s[start..i].parse().ok()?;
        n += 1;
        if i < bytes.len() && bytes[i] == b'.' {
            i += 1;
        } else {
            break;
        }
    }
    if n == 0 {
        return None;
    }
    let label = s[i..].trim_start_matches(['-', '.', '_']).trim();
    Some(ParsedTag {
        numbers,
        label: if label.is_empty() {
            Vec::new()
        } else {
            split_tokens(label)
        },
    })
}

fn cmp_tokens(a: &[Token], b: &[Token]) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let ord = match (x, y) {
            (Token::Num(x), Token::Num(y)) => x.cmp(y),
            (Token::Text(x), Token::Text(y)) => x.cmp(y),
            // SemVer rule: a numeric identifier ranks BELOW a text one.
            (Token::Num(_), Token::Text(_)) => Ordering::Less,
            (Token::Text(_), Token::Num(_)) => Ordering::Greater,
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Compare two release tags (leading `v` optional) using the #134 scheme:
/// numeric major.minor.patch first, then prerelease order, with a stable tag
/// above any prerelease. Malformed input degrades to a raw string compare so
/// the caller always gets a total order — and "no update" — not a panic.
pub fn compare_tags(a: &str, b: &str) -> Ordering {
    let (Some(x), Some(y)) = (parse_tag(a), parse_tag(b)) else {
        return a.cmp(b);
    };
    x.numbers
        .cmp(&y.numbers)
        .then_with(|| match (x.label.is_empty(), y.label.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => cmp_tokens(&x.label, &y.label),
        })
}

/// Is `remote` strictly newer than the running version `local`?
pub fn is_newer(remote: &str, local: &str) -> bool {
    compare_tags(remote, local) == Ordering::Greater
}

/// The install gate (phase 2-3): a release may be offered for download and
/// install only when its tag is strictly newer than the running build — the
/// same ordering the notify-only check already uses.
pub fn should_offer_update(remote_tag: &str, local_version: &str) -> bool {
    is_newer(remote_tag, local_version)
}

/// Parse the hex digest out of a `.sha256` sidecar. Both formats the release
/// pipeline emits are accepted: `<hash>  <name>` (sha256sum) and a bare
/// `<hash>`. The digest is normalized to lowercase; anything that is not
/// exactly 64 hex characters is rejected (fail closed: no checksum, no run).
pub fn parse_sha256_asset(text: &str) -> Option<String> {
    let token = text.split_whitespace().next()?;
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

/// Case-insensitive digest comparison with both sides validated as 64 hex
/// characters. A malformed expected or actual digest never matches.
pub fn sha256_matches(expected: &str, actual: &str) -> bool {
    let expected = expected.trim().to_ascii_lowercase();
    let actual = actual.trim().to_ascii_lowercase();
    let well_formed = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    well_formed(&expected) && expected == actual
}

/// SHA-256 of everything `reader` yields, lowercase hex. Used on the SAME
/// open file handle that is later executed (FileShare.Read denies writers),
/// so there is no verify-then-execute path swap.
pub fn sha256_hex_of(reader: &mut impl std::io::Read) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    use std::fmt::Write;
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

/// What `verify_and_launch` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchDecision {
    /// The hashes matched and `launch` succeeded.
    Launched,
    /// The hashes did not match: `launch` was never called.
    HashMismatch,
}

/// Run `launch` ONLY when `actual` matches `expected`. This is the single
/// decision point between "a file was downloaded" and "a file is executed":
/// a mismatch returns `HashMismatch` without ever invoking the launcher
/// (unit-tested with an injected launcher that records the call). The launch
/// error type is the caller's: the host distinguishes a declined UAC prompt
/// from a failed install, while the tests use plain strings.
pub fn verify_and_launch<E>(
    expected: &str,
    actual: &str,
    launch: impl FnOnce() -> Result<(), E>,
) -> Result<LaunchDecision, E> {
    if !sha256_matches(expected, actual) {
        return Ok(LaunchDecision::HashMismatch);
    }
    launch()?;
    Ok(LaunchDecision::Launched)
}

/// What WinVerifyTrust said about the downloaded installer's embedded
/// Authenticode signature. The product is deliberately UNSIGNED (maintainer
/// ruling 2026-12-15), so `Unsigned` is allowed today - but it stays a
/// distinct state so the caller can record it and a future signing policy can
/// reject it in ONE place ([`signature_allows_install`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureState {
    /// No embedded signature (WinVerifyTrust: TRUST_E_NOSIGNATURE).
    Unsigned,
    /// Embedded signature validated against a trusted chain.
    Valid,
    /// Embedded signature present but NOT valid: tampered, expired,
    /// untrusted chain, revoked, ...
    Invalid,
}

/// The single policy point for signature state -> install allowed. Flip the
/// `Unsigned` arm to `false` when the product starts shipping signed
/// installers - and add a signer pin (subject or thumbprint, e.g. via
/// `WINTRUST_FILE_INFO.pgKnownSubject` or a `WinVerifyTrust` policy action)
/// in the same change: `Valid` today only means "signed by ANYONE whose
/// chain is trusted", so a signed-only policy without the pin would accept
/// any cheap certificate.
pub fn signature_allows_install(state: SignatureState) -> bool {
    match state {
        SignatureState::Valid => true,
        SignatureState::Unsigned => true,
        SignatureState::Invalid => false,
    }
}

/// Delay after `consecutive_failures` (1-based): 1 h, 6 h, then capped at 24 h.
/// 0 is treated as the first rung so a corrupt counter never shortens the wait.
pub fn backoff_after_failure(consecutive_failures: u32) -> Duration {
    let idx = consecutive_failures
        .saturating_sub(1)
        .min(BACKOFF_SCHEDULE.len() as u32 - 1) as usize;
    BACKOFF_SCHEDULE[idx]
}

/// Deterministic 64-bit mix (splitmix64 finalizer): the same seed always yields
/// the same jitter, which keeps scheduling testable without a clock or RNG.
fn mix(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Jitter in `0..2h` derived from `seed`.
pub fn jitter(seed: u64) -> Duration {
    Duration::from_millis(mix(seed) % (JITTER_WINDOW.as_millis() as u64))
}

/// Next automatic check: 24 h + deterministic jitter (`0..2h`).
pub fn next_check_delay(seed: u64) -> Duration {
    CHECK_INTERVAL + jitter(seed)
}

/// Has `interval` elapsed since `last_check` (both Unix seconds)? Saturating
/// subtraction makes clock steps backward safe.
pub fn is_due(now: u64, last_check: u64, interval: Duration) -> bool {
    now.saturating_sub(last_check) >= interval.as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn leading_v_is_ignored_for_both_sides() {
        assert_eq!(
            compare_tags("v0.0.0-alpha-1", "0.0.0-alpha-1"),
            Ordering::Equal
        );
        assert_eq!(compare_tags("v1.2.3", "1.2.3"), Ordering::Equal);
        assert_eq!(compare_tags("V2.0.0", "v2.0.0"), Ordering::Equal);
    }

    #[test]
    fn numeric_core_orders_major_minor_patch() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("0.0.10", "0.0.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn missing_minor_patch_default_to_zero() {
        assert_eq!(compare_tags("v1", "1.0.0"), Ordering::Equal);
        assert_eq!(compare_tags("1.2", "1.2.0"), Ordering::Equal);
    }

    #[test]
    fn a_stable_release_outranks_its_prereleases() {
        assert!(is_newer("0.1.0", "0.1.0-rc.2"));
        assert!(is_newer("0.1.0-rc.2", "0.1.0-alpha-9"));
        assert!(!is_newer("0.1.0-alpha-1", "0.1.0"));
    }

    #[test]
    fn prerelease_labels_order_alpha_beta_rc() {
        assert!(is_newer("0.0.0-beta-1", "0.0.0-alpha-99"));
        assert!(is_newer("0.0.0-rc.1", "0.0.0-beta.9"));
        assert!(is_newer("0.0.0-alpha-2", "0.0.0-alpha-1"));
        assert_eq!(compare_tags("0.0.0-rc.2", "0.0.0-rc-2"), Ordering::Equal);
        assert_eq!(compare_tags("0.0.0-RC.2", "0.0.0-rc.2"), Ordering::Equal);
    }

    /// The #212 ladder: one numeric base per release, alpha -> beta ->
    /// stable, each pre-release counted with a dot.
    #[test]
    fn release_ladder_alpha_beta_stable_orders_correctly() {
        assert!(is_newer("0.0.1-alpha.2", "0.0.1-alpha.1"));
        assert!(is_newer("0.0.1-beta.1", "0.0.1-alpha.9"));
        assert!(is_newer("0.0.1", "0.0.1-beta.1"));
        assert!(is_newer("0.0.2-alpha.1", "0.0.1"));
        assert!(!is_newer("0.0.1-alpha.1", "0.0.1-beta.1"));
        // A user upgrading from the last 0.0.0 build is offered 0.0.1-alpha.1.
        assert!(is_newer("0.0.1-alpha.1", "0.0.0-alpha-1"));
    }

    /// The updater's comparison: the installed side is the FULL build
    /// version (HOST_VERSION), the remote side is a release tag. Note the
    /// fetch uses releases/latest, which never returns a prerelease - so in
    /// production only prerelease -> stable (and cross-base) is reachable;
    /// the prerelease -> prerelease cases pin the ordering anyway. A
    /// prerelease install must be offered the stable release of its own
    /// base; a stable install must not be re-offered its own release, and
    /// an older base is never "newer".
    #[test]
    fn updater_full_build_version_orders_against_release_tags() {
        // Installed alpha.4, latest alpha.5 -> newer.
        assert!(is_newer("v0.0.1-alpha.5", "0.0.1-alpha.4"));
        // Installed alpha.5, latest alpha.5 -> not newer.
        assert!(!is_newer("v0.0.1-alpha.5", "0.0.1-alpha.5"));
        // Installed alpha.4, latest stable 0.0.1 -> newer (the shipped bug:
        // with the MSI base as HOST_VERSION this compared 0.0.1 vs 0.0.1).
        assert!(is_newer("v0.0.1", "0.0.1-alpha.4"));
        // Installed stable 0.0.1, latest stable 0.0.1 -> not newer.
        assert!(!is_newer("v0.0.1", "0.0.1"));
        // Cross-base older latest -> not newer.
        assert!(!is_newer("v0.0.0", "0.0.1-alpha.4"));
        assert!(!is_newer("v0.0.0-alpha.9", "0.0.1-alpha.4"));
    }

    #[test]
    fn numeric_tokens_compare_numerically_not_lexically() {
        assert!(is_newer("0.0.0-alpha-10", "0.0.0-alpha-9"));
        assert_eq!(
            compare_tags("0.0.0-alpha-01", "0.0.0-alpha-1"),
            Ordering::Equal
        );
    }

    #[test]
    fn malformed_tags_degrade_to_a_total_order_without_panicking() {
        assert_eq!(compare_tags("", ""), Ordering::Equal);
        assert_eq!(compare_tags("garbage", "garbage"), Ordering::Equal);
        let _ = is_newer("not-a-tag", "v1.2.3");
        let _ = is_newer("v1.2.3", "99999999999999999999999999.0.0");
    }

    #[test]
    fn backoff_ladder_is_1h_6h_24h_and_caps() {
        assert_eq!(backoff_after_failure(1), Duration::from_secs(60 * 60));
        assert_eq!(backoff_after_failure(2), Duration::from_secs(6 * 60 * 60));
        assert_eq!(backoff_after_failure(3), CHECK_INTERVAL);
        assert_eq!(backoff_after_failure(9), CHECK_INTERVAL);
        assert_eq!(backoff_after_failure(0), Duration::from_secs(60 * 60));
    }

    #[test]
    fn jitter_stays_within_the_two_hour_window_for_many_seeds() {
        for seed in 0..2048u64 {
            let j = jitter(seed);
            assert!(j < JITTER_WINDOW, "jitter {j:?} escaped the window");
        }
        // Different seeds actually spread (not a constant).
        let values: std::collections::BTreeSet<_> = (0..64u64).map(jitter).collect();
        assert!(values.len() > 32, "jitter is not spreading across seeds");
    }

    #[test]
    fn next_check_delay_is_baseline_plus_jitter() {
        for seed in [0, 1, 42, u64::MAX] {
            let d = next_check_delay(seed);
            assert!(d >= CHECK_INTERVAL);
            assert!(d < CHECK_INTERVAL + JITTER_WINDOW);
            assert_eq!(d - CHECK_INTERVAL, jitter(seed));
        }
    }

    #[test]
    fn due_math_uses_saturating_subtraction() {
        let day = Duration::from_secs(24 * 60 * 60);
        assert!(is_due(10_000 + day.as_secs(), 10_000, day));
        assert!(!is_due(10_000 + day.as_secs() - 1, 10_000, day));
        assert!(!is_due(5, 10, day)); // backwards clock step
        assert!(is_due(u64::MAX, 0, day));
    }

    // ---- phase 2-3: checksum parsing, hashing, verified launch ----------

    const ABC_HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn sha256_asset_parses_both_published_formats() {
        // sha256sum form: '<hash>  <name>'.
        assert_eq!(
            parse_sha256_asset(&format!("{ABC_HASH}  AvroKeyboardSetup-0.1.0.exe")),
            Some(ABC_HASH.to_string())
        );
        // Bare hash (with surrounding whitespace/newline).
        assert_eq!(
            parse_sha256_asset(&format!("  {ABC_HASH}\n")),
            Some(ABC_HASH.to_string())
        );
        // Uppercase normalizes to lowercase.
        assert_eq!(
            parse_sha256_asset(&ABC_HASH.to_ascii_uppercase()),
            Some(ABC_HASH.to_string())
        );
    }

    #[test]
    fn sha256_asset_rejects_malformed_sidecars() {
        assert_eq!(parse_sha256_asset(""), None);
        assert_eq!(parse_sha256_asset("not a hash"), None);
        // 63 hex chars: one short.
        assert_eq!(parse_sha256_asset(&ABC_HASH[..63]), None);
        // 64 chars but not hex.
        assert_eq!(parse_sha256_asset(&"z".repeat(64)), None);
        // A name-only line (hash missing) must not be read as a digest.
        assert_eq!(parse_sha256_asset("AvroKeyboardSetup-0.1.0.exe"), None);
    }

    #[test]
    fn sha256_of_a_reader_matches_the_known_vector() {
        let mut input = std::io::Cursor::new(b"abc".to_vec());
        assert_eq!(sha256_hex_of(&mut input).unwrap(), ABC_HASH);
        // Empty input: the well-known empty-string digest.
        let mut empty = std::io::Cursor::new(Vec::<u8>::new());
        assert_eq!(
            sha256_hex_of(&mut empty).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // Chunk-boundary independence: 200 KiB of zeros hashes the same
        // however the reader splits it (the buffer is 64 KiB).
        let zeros = vec![0u8; 200 * 1024];
        let whole = sha256_hex_of(&mut std::io::Cursor::new(zeros.clone())).unwrap();
        let chunked = sha256_hex_of(&mut Chunked::new(&zeros, 7)).unwrap();
        assert_eq!(whole, chunked);
    }

    /// A reader yielding at most `step` bytes per `read` call.
    struct Chunked<'a> {
        data: &'a [u8],
        step: usize,
    }

    impl<'a> Chunked<'a> {
        fn new(data: &'a [u8], step: usize) -> Self {
            Self { data, step }
        }
    }

    impl std::io::Read for Chunked<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.data.len().min(buf.len()).min(self.step);
            buf[..n].copy_from_slice(&self.data[..n]);
            self.data = &self.data[n..];
            Ok(n)
        }
    }

    #[test]
    fn digest_match_is_exact_and_case_insensitive() {
        assert!(sha256_matches(ABC_HASH, ABC_HASH));
        assert!(sha256_matches(&ABC_HASH.to_ascii_uppercase(), ABC_HASH));
        // Sidecar TEXT is not a digest: it must go through
        // parse_sha256_asset first, so the raw line never matches.
        assert!(!sha256_matches(
            &format!("{ABC_HASH}  AvroKeyboardSetup-0.1.0.exe"),
            ABC_HASH
        ));
        // One nibble different: mismatch.
        let mut wrong = ABC_HASH.to_string();
        wrong.replace_range(..1, if ABC_HASH.starts_with('b') { "c" } else { "b" });
        assert!(!sha256_matches(ABC_HASH, &wrong));
        // Malformed sides never match, even against themselves.
        assert!(!sha256_matches("", ""));
        assert!(!sha256_matches(&"z".repeat(64), &"z".repeat(64)));
    }

    #[test]
    fn mismatch_never_reaches_the_launcher() {
        let mut launched = false;
        let decision = verify_and_launch(ABC_HASH, &"0".repeat(64), || -> Result<(), String> {
            launched = true;
            Ok(())
        })
        .unwrap();
        assert_eq!(decision, LaunchDecision::HashMismatch);
        assert!(!launched, "a hash mismatch must never run the installer");
    }

    #[test]
    fn match_reaches_the_launcher_and_propagates_its_error() {
        let mut launched = false;
        let decision = verify_and_launch(ABC_HASH, ABC_HASH, || -> Result<(), String> {
            launched = true;
            Ok(())
        })
        .unwrap();
        assert_eq!(decision, LaunchDecision::Launched);
        assert!(launched);

        let err =
            verify_and_launch(ABC_HASH, ABC_HASH, || Err("spawn failed".to_string())).unwrap_err();
        assert_eq!(err, "spawn failed");
    }

    #[test]
    fn install_gate_reuses_the_version_ordering() {
        assert!(should_offer_update("v0.0.1-alpha.5", "0.0.1-alpha.4"));
        assert!(should_offer_update("v0.0.1", "0.0.1-alpha.4"));
        assert!(!should_offer_update("v0.0.1-alpha.5", "0.0.1-alpha.5"));
        assert!(!should_offer_update("v0.0.0", "0.0.1-alpha.4"));
    }

    // ---- E1: embedded-signature policy seam ----------------------------

    #[test]
    fn valid_signature_is_allowed() {
        assert!(signature_allows_install(SignatureState::Valid));
    }

    #[test]
    fn unsigned_installer_is_allowed_under_the_unsigned_product_policy() {
        // Maintainer ruling 2026-12-15: the product is deliberately
        // unsigned. This pins the policy so a future signing step flips it
        // in ONE place (signature_allows_install), not at every call site.
        assert!(signature_allows_install(SignatureState::Unsigned));
    }

    #[test]
    fn invalid_signature_is_rejected() {
        // An embedded signature that does NOT validate is always fatal,
        // signed product or not.
        assert!(!signature_allows_install(SignatureState::Invalid));
    }
}
