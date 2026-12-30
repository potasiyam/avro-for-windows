//! Embed a VERSIONINFO resource so the shipped PE carries the crate
//! (= workspace) version — PE stamping. winresource seeds the
//! FileVersion/ProductVersion strings from `CARGO_PKG_VERSION` (the base
//! in tag builds); we override both strings with `full` below. The numeric
//! fixed fields stay base-derived.
//!
//! Also exposes the FULL build version to the crate as
//! `AVRO_FULL_VERSION`. Tag builds rewrite the workspace Cargo.toml to the
//! MSI base (X.Y.Z) before compiling, so `CARGO_PKG_VERSION` alone would
//! make a shipped prerelease host believe it is the stable base and never
//! offer it an update. release.yml sets `AVRO_FULL_VERSION` to the full
//! tag version (`asset_version`); local builds fall back to the workspace
//! version, which is already full there.

fn main() {
    // Version the updater compares against; also a VERSIONINFO string
    // input (FileVersion/ProductVersion strings below). The updater const
    // is unchanged because `full` is the same value either way.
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
    res.set_icon(icon.to_str().expect("repo path is utf-8"));
    res.set("ProductName", "Avro Keyboard");
    res.set("FileDescription", "Avro Keyboard tray host");
    res.set("FileVersion", &full);
    res.set("ProductVersion", &full);
    res.compile()
        .expect("compile VERSIONINFO resource (rc.exe from the Windows SDK)");
}
