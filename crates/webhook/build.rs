use std::{env, process::Command};
fn main() {
    let out = env::var("OUT_DIR").unwrap();
    let obj = format!("{out}/webhook.o");
    println!("cargo:rerun-if-changed=webhook.c");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=AR");
    assert!(Command::new(env::var("CC").unwrap_or_else(|_| "cc".into()))
        .args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fPIC",
            "-O2",
            "-c",
            "webhook.c",
            "-o",
            &obj
        ])
        .status()
        .unwrap()
        .success());
    assert!(Command::new(env::var("AR").unwrap_or_else(|_| "ar".into()))
        .args(["rcs", &format!("{out}/libpack_webhook.a"), &obj])
        .status()
        .unwrap()
        .success());
    println!("cargo:rustc-link-search=native={out}");
    println!("cargo:rustc-link-lib=static=pack_webhook");
    println!("cargo:rustc-link-lib=crypto");
}
