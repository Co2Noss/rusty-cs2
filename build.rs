//! Embeds the app icon and version info into the Windows executable, so
//! Explorer, the taskbar and Alt+Tab show the RustRPC icon.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico");
    res.set("ProductName", "RustRPC");
    res.set("FileDescription", "RustRPC — CS2 Rich Presence Controller");
    res.set("ProductVersion", &version);
    res.set("FileVersion", &format!("{version}.0"));
    res.compile()
        .expect("failed to embed the Windows icon resource (assets/icon.ico)");
}
