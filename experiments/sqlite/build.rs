fn main() {
    match std::env::var("CARGO_CFG_TARGET_OS").unwrap().as_str() {
        "linux" => println!("cargo:rustc-link-lib=dylib:+verbatim=libsqlite3.so.0"),
        "macos" => println!("cargo:rustc-link-lib=dylib=sqlite3"),
        _ => panic!("experimental pack_sqlite supports Linux and macOS only"),
    }
}
