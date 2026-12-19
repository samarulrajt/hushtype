//! macOS: screencapturekit's Swift bridge needs Swift's compatibility libraries. Point the
//! linker at the active toolchain (works with only the Command Line Tools, no Xcode).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    if let Ok(out) = std::process::Command::new("xcrun").args(["--find", "swiftc"]).output() {
        let swiftc = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if let Some(bin) = std::path::Path::new(&swiftc).parent() {
            let lib = bin.join("../lib/swift/macosx");
            println!("cargo:rustc-link-search=native={}", lib.display());
        }
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
