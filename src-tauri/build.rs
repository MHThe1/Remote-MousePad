fn main() {
    // The phone UI is compiled into the binary (see http_server.rs). Rebuild when it changes,
    // including the first time the folder appears after an initial build without it.
    println!("cargo:rerun-if-changed=../mobile/dist");
    tauri_build::build()
}
