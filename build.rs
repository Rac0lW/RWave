/// Embeds Info.plist. As a LaunchAgent rwasr asks for the microphone in its own name, and macOS
/// refuses that to a program without a usage description.
fn main() {
    println!("cargo:rerun-if-changed=Info.plist");
    let plist = format!("{}/Info.plist", env!("CARGO_MANIFEST_DIR"));
    println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{plist}");
}
