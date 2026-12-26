//! Embed a VERSIONINFO resource so the shipped PE carries the crate
//! (= workspace) version — PE stamping. winresource seeds the
//! FileVersion/ProductVersion strings from `CARGO_PKG_VERSION` (the base
//! in tag builds); we override both strings with `full` below. The numeric
//! fixed fields stay base-derived.
//!
//! Also embeds the amber app icon: the TSF language-profile entry points
//! its icon at this DLL's path, so the PE must carry assets/avro.ico or
//! Windows renders a generic icon.

fn main() {
    println!("cargo:rerun-if-env-changed=AVRO_FULL_VERSION");
    println!("cargo:rerun-if-changed=build.rs");
    let full = std::env::var("AVRO_FULL_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!("cargo:rustc-env=AVRO_FULL_VERSION={full}");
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
    // Cargo's default rule reruns a build script when *any* file in the
    // package changes. Emitting even one explicit rerun directive replaces
    // that default wholesale, so every input we actually depend on must be
    // listed: build.rs itself, and the icon embedded below. Miss the icon
    // and an edited avro.ico silently keeps the stale embedded resource.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", icon.display());
    if !icon.exists() {
        panic!("icon not found: {}", icon.display());
    }
    res.set_icon(
        icon.to_str()
            .unwrap_or_else(|| panic!("non-UTF-8 icon path: {:?}", icon)),
    );
    res.set("ProductName", "Avro Keyboard");
    res.set(
        "FileDescription",
        "Avro Keyboard TSF text service (Bengali phonetic IME)",
    );
    res.set("FileVersion", &full);
    res.set("ProductVersion", &full);
    res.compile()
        .expect("compile VERSIONINFO resource (rc.exe from the Windows SDK)");
}
