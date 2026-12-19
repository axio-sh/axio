use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(axio_appkit)");
    println!("cargo:rustc-check-cfg=cfg(axio_apple_voice)");
    let target = env::var("CARGO_CFG_TARGET_OS");
    if target.as_deref() == Ok("windows") {
        println!("cargo:rerun-if-env-changed=GPUI_SHADERS_DIR");
        if env::var("HOST").is_ok_and(|host| !host.contains("-windows-"))
            && env::var_os("GPUI_SHADERS_DIR").is_none()
        {
            // GPUI permits cross-target checks with empty shader objects.
            println!(
                "cargo:warning=This Windows build can run tests but cannot open a desktop window. Set GPUI_SHADERS_DIR to the matching compiled shaders or build on Windows."
            );
        }
    }
    if target.as_deref() == Ok("macos") && env::var_os("CARGO_FEATURE_WINDOW_TRIAL").is_some() {
        compile_view("Accessibility", "tests/window/Accessibility.m", false);
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
    if target.as_deref() != Ok("macos") || env::var_os("CARGO_FEATURE_PORTABLE_UI").is_some() {
        return;
    }
    println!("cargo:rustc-cfg=axio_appkit");
    let local = env::var_os("CARGO_FEATURE_VOICE_LOCAL").is_some();
    if local {
        println!("cargo:rustc-cfg=axio_apple_voice");
    }
    println!("cargo:rerun-if-changed=src/Match.h");
    println!("cargo:rerun-if-changed=src/TextScale.h");
    for name in ["TextView", "Transcript", "Find"] {
        compile_view(name, &format!("src/{name}.m"), local);
    }
    println!("cargo:rustc-link-lib=framework=AppKit");
    if local {
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("LocalSpeech.o");
        println!("cargo:rerun-if-changed=src/LocalSpeech.swift");
        println!("cargo:rerun-if-changed=src/Conversation.swift");
        let target = env::var("TARGET")
            .unwrap()
            .replace("aarch64", "arm64")
            .replace("darwin", "macosx26.0");
        assert!(
            Command::new("xcrun")
                .args([
                    "swiftc",
                    "-target",
                    &target,
                    "-warnings-as-errors",
                    "-parse-as-library",
                    "-whole-module-optimization",
                    "-module-name",
                    "AxioSpeech",
                    "-emit-object",
                    "src/Conversation.swift",
                    "src/LocalSpeech.swift",
                    "-o"
                ])
                .arg(&out)
                .status()
                .unwrap()
                .success()
        );
        println!("cargo:rustc-link-arg={}", out.display());
        let sdk = Command::new("xcrun")
            .arg("--show-sdk-path")
            .output()
            .unwrap();
        println!(
            "cargo:rustc-link-search=native={}/usr/lib/swift",
            String::from_utf8(sdk.stdout).unwrap().trim()
        );
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}

fn compile_view(name: &str, source: &str, local: bool) {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join(format!("{name}.o"));
    println!("cargo:rerun-if-changed={source}");
    assert!(
        Command::new("xcrun")
            .args([
                "clang",
                if local {
                    "-DAXIO_VOICE_LOCAL=1"
                } else {
                    "-DAXIO_VOICE_LOCAL=0"
                },
                "-fobjc-arc",
                "-Wall",
                "-Werror",
                "-c",
                source,
                "-o"
            ])
            .arg(&out)
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg={}", out.display());
}
