use std::{env, path::PathBuf, process::Command};
fn main() {
    let include = env::var("MYSQL_INCLUDE_DIR")
        .expect("MYSQL_INCLUDE_DIR must name official MariaDB Connector/C headers");
    let lib =
        env::var("MYSQL_LIB_DIR").expect("MYSQL_LIB_DIR must name matching Connector/C libraries");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    assert!(Command::new("cc")
        .args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fPIC",
            "-c",
            "c/client.c",
            "-I",
            &include,
            "-o"
        ])
        .arg(out.join("client.o"))
        .status()
        .unwrap()
        .success());
    assert!(Command::new("ar")
        .arg("crs")
        .arg(out.join("libpackmysql.a"))
        .arg(out.join("client.o"))
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-search=native={lib}");
    println!("cargo:rustc-link-lib=static=packmysql");
    println!("cargo:rustc-link-lib=dylib:+verbatim=libmariadb.so.3");
    println!("cargo:rerun-if-changed=c/client.c");
    println!("cargo:rerun-if-env-changed=MYSQL_INCLUDE_DIR");
    println!("cargo:rerun-if-env-changed=MYSQL_LIB_DIR");
}
