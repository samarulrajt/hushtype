// Windows: build the icon into Hushtype.exe (assets/hushtype.rc). Nothing to do on other systems.
fn main() {
    println!("cargo:rerun-if-changed=assets/hushtype.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/hushtype.rc", embed_resource::NONE).manifest_required().unwrap();
    }
}
