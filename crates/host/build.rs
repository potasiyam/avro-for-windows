//! Embed a VERSIONINFO resource so the shipped PE carries the crate
//! (= workspace) version — PE stamping. winresource reads
//! `env!("CARGO_PKG_VERSION")` on its own; only the descriptive strings
//! are set here.
//!
//! Also exposes the FULL build version to the crate as
//! `AVRO_FULL_VERSION`. Tag builds rewrite the workspace Cargo.toml to the
//! MSI base (X.Y.Z) before compiling, so `CARGO_PKG_VERSION` alone would
//! make a shipped prerelease host believe it is the stable base and never
//! offer it an update. release.yml sets `AVRO_FULL_VERSION` to the full
//! tag version (`asset_version`); local builds fall back to the workspace
//! version, which is already full there.

fn main() {
    // Version the updater compares against, NOT the PE FileVersion: the
    // VERSIONINFO below keeps reading CARGO_PKG_VERSION (the base in tag
    // builds), so the FileVersion contract is unchanged.
    println!("cargo:rerun-if-env-changed=AVRO_FULL_VERSION");
    let full = std::env::var("AVRO_FULL_VERSION")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!("cargo:rustc-env=AVRO_FULL_VERSION={full}");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    // App icon: the exe icon Explorer/taskbar/MSI shortcuts render.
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
        "Avro Keyboard host — tray, mode-switch hotkey, badge",
    );
    res.compile()
        .expect("compile VERSIONINFO resource (rc.exe from the Windows SDK)");
}
