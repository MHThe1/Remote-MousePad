fn main() {
    // The phone UI is compiled into the binary (see http_server.rs). Rebuild when it changes,
    // including the first time the folder appears after an initial build without it.
    println!("cargo:rerun-if-changed=../mobile/dist");
    // Editions of Windows without Media Foundation (the "N" ones, some servers) lack this library.
    // Load it on first use (see video/h264.rs), or the app wouldn't even start there.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DELAYLOAD:mfplat.dll");
        println!("cargo:rustc-link-arg=delayimp.lib");
    }
    tauri_build::build()
}
