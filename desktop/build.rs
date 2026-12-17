use std::{env, path::PathBuf, process::Command};

fn main() {
    for name in ["TextView", "Transcript"] {
        let source = format!("src/{name}.m");
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(format!("{name}.o"));
        println!("cargo:rerun-if-changed={source}");
        assert!(
            Command::new("xcrun")
                .args([
                    "clang",
                    "-fobjc-arc",
                    "-Wall",
                    "-Werror",
                    "-c",
                    &source,
                    "-o"
                ])
                .arg(&out)
                .status()
                .unwrap()
                .success()
        );
        println!("cargo:rustc-link-arg={}", out.display());
    }
    println!("cargo:rustc-link-lib=framework=AppKit");
}
