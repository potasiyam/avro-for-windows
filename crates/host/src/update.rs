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
    let label = s[i..]
        .trim_start_matches(|c| c == '-' || c == '.' || c == '_')
        .trim();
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
}
