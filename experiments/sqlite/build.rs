fn main() {
    assert_eq!(
        std::env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("linux"),
        "experimental pack_sqlite currently supports Linux only"
    );
    println!("cargo:rustc-link-lib=dylib:+verbatim=libsqlite3.so.0");
}
