//! Embed a VERSIONINFO resource so the shipped PE carries the crate
//! (= workspace) version — PE stamping. winresource reads
//! `env!("CARGO_PKG_VERSION")` on its own; only the descriptive strings
//! are set here.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set("ProductName", "Avro Keyboard");
    res.set(
        "FileDescription",
        "Avro Keyboard TSF text service (Bengali phonetic IME)",
    );
    res.compile()
        .expect("compile VERSIONINFO resource (rc.exe from the Windows SDK)");
}
