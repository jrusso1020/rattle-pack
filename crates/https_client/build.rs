use std::{env, process::Command};
fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let obj = format!("{out}/tls.o");
    println!("cargo:rerun-if-changed=tls.c");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=AR");
    assert!(Command::new(env::var("CC").unwrap_or_else(|_| "cc".into()))
        .args([
            "-std=c11", "-Wall", "-Wextra", "-Werror", "-fPIC", "-O2", "-c", "tls.c", "-o", &obj
        ])
        .status()
        .unwrap()
        .success());
    assert!(Command::new(env::var("AR").unwrap_or_else(|_| "ar".into()))
        .args(["rcs", &format!("{out}/libpack_tls.a"), &obj])
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static=pack_tls");
    println!("cargo:rustc-link-lib=ssl");
    println!("cargo:rustc-link-lib=crypto");
}
