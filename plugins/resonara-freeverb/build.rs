use std::{env, fs, path::PathBuf};

fn main() {
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // A Linux loadable image needs no CRT constructor/destructor or libc startup.
    if os == "linux" {
        println!("cargo:rustc-link-arg-cdylib=-nostartfiles");
        println!("cargo:rustc-link-arg-cdylib=-Wl,-Bsymbolic");
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,defs");
    }
    // Native Scarlet links with the installed target and its prebuilt std.
    // scarlet-ld admits only eager binding, so -Bsymbolic (DF_SYMBOLIC) is not
    // used. -z defs keeps the object free of imports; the version script keeps
    // every symbol but clap_entry local (src/lib.rs hides std's startup symbols,
    // which rustc exports from a cdylib regardless).
    if os == "scarlet" {
        let exports = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("exports.map");
        fs::write(&exports, "{ global: clap_entry; local: *; };\n").unwrap();
        for argument in [
            "-z",
            "now",
            "-z",
            "defs",
            "-z",
            "max-page-size=4096",
            "-Bsymbolic-functions",
            "--hash-style=both",
            "-soname",
            "resonara-freeverb.clap",
        ] {
            println!("cargo:rustc-link-arg-cdylib={argument}");
        }
        println!(
            "cargo:rustc-link-arg-cdylib=--version-script={}",
            exports.display()
        );
    }
}
