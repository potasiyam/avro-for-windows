//! Shared test helpers for the classic-battery family.
//!
//! The #78 divergence: the standalone-এ route of the `a` search class is
//! removed (`a` never spells এ — the conversion maps `a` to আ/া and `e` to
//! এ), so the classic rows that matched ONLY through that route are no
//! longer offered. Both the battery gate (`classic_pipeline_battery.rs`) and
//! the LM comparison diagnostic (`classic_battery_lm_compare.rs`) compare
//! against the classic fixture, so both need the same removal set — it
//! lives here so the two cannot drift apart.
//!
//! The rows are REAL and stay in the committed DB (the #81 adjudication
//! ruled every audited row KEEP): classic's 5.7 report lists ভএল/ভএলও for
//! `bhalo`/`valo` and এমই for `ami`; we no longer offer them.

use avro_keyboard_parser::bangla::{B_BH, B_E, B_I, B_L, B_M, B_O};

/// The classic rows the a-route removal takes out of a word's candidate list.
///
/// Both rows are LIVE in the committed DB — the a-route removal is what
/// drops them from ours:
///
/// - `ami` → এমই — the classic 5.7 report lists it.
/// - `bhalo`/`valo` → ভএল/ভএলও — classic offered ভএল at LD 1 and ভএলও as
///   its suffix expansion.
///
/// `abong` keeps এবং: that row is also the T1 autocorrect parse (the
/// autocorrect form, not a dictionary hit), so it stays in the list.
pub fn a_route_removed(word: &str) -> Vec<String> {
    let bhel = format!("{}{}{}", B_BH, B_E, B_L); // ভএল
    let bhel_o = format!("{}{}{}{}", B_BH, B_E, B_L, B_O); // ভএলও
    let emi = format!("{}{}{}", B_E, B_M, B_I); // এমই
    match word {
        "ami" => vec![emi],
        "bhalo" | "valo" => vec![bhel, bhel_o],
        _ => vec![],
    }
}

/// The classic fixture's expected list for `word`, minus the a-route rows.
pub fn expected_without_a_route(word: &str, expected: &[String]) -> Vec<String> {
    let removed = a_route_removed(word);
    expected
        .iter()
        .filter(|w| !removed.contains(w))
        .cloned()
        .collect()
}
