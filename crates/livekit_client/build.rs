fn main() {
    // WebRTC's macOS code relies on Objective-C categories, which only link
    // with -ObjC. The app sets it for its own binary; this covers examples.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg-examples=-Wl,-ObjC");
    }
}
