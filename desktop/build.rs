use std::{env, path::PathBuf, process::Command};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("TextView.o");
    println!("cargo:rerun-if-changed=src/TextView.m");
    assert!(
        Command::new("xcrun")
            .args([
                "clang",
                "-fobjc-arc",
                "-Wall",
                "-Werror",
                "-c",
                "src/TextView.m",
                "-o"
            ])
            .arg(&out)
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg={}", out.display());
    println!("cargo:rustc-link-lib=framework=AppKit");
}
