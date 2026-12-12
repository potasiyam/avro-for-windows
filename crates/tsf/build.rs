//! Embed a VERSIONINFO resource so the shipped PE carries the crate
//! (= workspace) version — PE stamping. winresource reads
//! `env!("CARGO_PKG_VERSION")` on its own; only the descriptive strings
//! are set here.
//!
//! Also embeds the amber app icon: the TSF language-profile entry points
//! its icon at this DLL's path, so the PE must carry assets/avro.ico or
//! Windows renders a generic icon.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    // App icon: the amber app tile (D1) shown by the language profile.
    // Absolute path — rc.exe resolves relatives against its own CWD, not
    // the crate; the repo-root assets/avro.ico is committed.
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("avro.ico");
    res.set_icon(icon.to_str().expect("repo path is utf-8"));
    res.set("ProductName", "Avro Keyboard");
    res.set(
        "FileDescription",
        "Avro Keyboard TSF text service (Bengali phonetic IME)",
    );
    res.compile()
        .expect("compile VERSIONINFO resource (rc.exe from the Windows SDK)");
}
