fn main() {
    // The page's files are compiled into the program. Without this line a file added under ui/
    // isn't noticed until something else makes the app crate rebuild.
    println!("cargo:rerun-if-changed=ui");
    tauri_build::build()
}
