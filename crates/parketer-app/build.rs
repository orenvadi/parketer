//! Embeds the application icon in parketer.exe on Windows.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icons/parketer.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        // Resource id 1: the one GPUI loads as the window class icon.
        res.set_icon("../../assets/icons/parketer.ico");
        res.compile().expect("embed the Windows icon");
    }
}
