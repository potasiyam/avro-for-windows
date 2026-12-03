//! Validates the autocorrect loader against the real Avro-Keyboard
//! `autodict.dct` (dev-machine path; skipped when upstream is absent).

use avro_keyboard_parser::Autocorrect;

fn upstream_autodict() -> Option<std::path::PathBuf> {
    let candidates = [
        "I:/projects/Avro-Keyboard/Keyboard and Spell checker/autodict.dct",
        "../Avro-Keyboard/Keyboard and Spell checker/autodict.dct",
    ];
    candidates
        .iter()
        .map(std::path::Path::new)
        .find(|p| p.exists())
        .map(|p| p.to_path_buf())
}

#[test]
fn real_autodict_parses() {
    let Some(path) = upstream_autodict() else {
        eprintln!("skipping: upstream autodict.dct not present");
        return;
    };
    let d = Autocorrect::load(&path);
    assert!(!d.is_empty());
    // Spot checks against the top of the real file.
    assert_eq!(d.apply("#:-S"), Some("#:-S"));
    assert_eq!(d.apply("$-)"), Some("$-)"));
    assert_eq!(d.apply("&"), Some("O"));
    // The file is ~2480 lines; nearly all should survive as entries.
    assert!(
        d.map().len() > 2000,
        "expected >2000 entries, got {}",
        d.map().len()
    );
}
