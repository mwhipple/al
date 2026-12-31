//! Build script for `al`.
//!
//! Compiles the vendored tr7 scheme interpreter into a static library so that
//! the crate can call tr7's C API. tr7 is a single translation unit (`tr7.c`),
//! and the source is referenced in place from the vendored checkout rather than
//! committed into this repository.

use std::path::PathBuf;

fn main() {
    let home = std::env::var("HOME").expect("HOME must be set to locate the vendored tr7 source");
    let tr7_dir = PathBuf::from(home).join("vendor").join("tr7");
    let tr7_c = tr7_dir.join("tr7.c");

    println!("cargo:rerun-if-changed={}", tr7_c.display());

    // tr7 ships no default library search path, so an engine cannot resolve a
    // library such as `scheme/base` unless one is supplied. The vendored
    // checkout's own library directory is passed through for the crate to use.
    println!(
        "cargo:rustc-env=TR7_LIB_PATH={}",
        tr7_dir.join("tr7libs").display()
    );

    cc::Build::new()
        .file(&tr7_c)
        .flag("-std=c11")
        .flag("-D_POSIX_C_SOURCE=200809L")
        // tr7's own Makefile passes -Wno-unused-parameter; the vendored source
        // is not ours to clean up, and its warnings would otherwise bury the
        // diagnostics of the code that is.
        .flag("-Wno-unused-parameter")
        .compile("tr7");
}
