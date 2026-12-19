// Compile the real build script once and run it without an Apple toolchain.
#[test]
fn portable_targets_never_compile_or_link_apple_code() {
    use std::process::Command;
    let exe = std::env::temp_dir().join(format!(
        "axio-platform-{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    let mut build = Command::new("rustc");
    assert!(
        build
            .args(["--edition=2024", "build.rs", "-o"])
            .arg(&exe)
            .status()
            .unwrap()
            .success()
    );
    let results = ["linux", "windows", "macos"].map(|os| {
        let mut child = Command::new(&exe);
        child
            .env("CARGO_CFG_TARGET_OS", os)
            .env("PATH", "")
            .env("OUT_DIR", exe.parent().unwrap())
            .env("CARGO_FEATURE_VOICE_LOCAL", "1");
        if os == "macos" {
            child.env("CARGO_FEATURE_PORTABLE_UI", "1");
        }
        child.output().unwrap()
    });
    let windows = |host: &str, shaders: bool| {
        let mut child = Command::new(&exe);
        child
            .env("CARGO_CFG_TARGET_OS", "windows")
            .env("HOST", host)
            .env_remove("GPUI_SHADERS_DIR");
        if shaders {
            child.env("GPUI_SHADERS_DIR", exe.parent().unwrap());
        }
        String::from_utf8(child.output().unwrap().stdout).unwrap()
    };
    let absent = windows("aarch64-apple-darwin", false);
    let supplied = windows("x86_64-unknown-linux-gnu", true);
    let native = windows("x86_64-pc-windows-msvc", false);
    std::fs::remove_file(exe).unwrap();
    assert!(
        absent
            .lines()
            .any(|l| l.starts_with("cargo:warning=") && l.contains("GPUI_SHADERS_DIR"))
    );
    assert!(!supplied.contains("cargo:warning="));
    assert!(!native.contains("cargo:warning="));
    for out in results {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let lines = String::from_utf8(out.stdout).unwrap();
        assert!(
            !lines.contains("framework=")
                && !lines.contains("swiftc")
                && !lines.contains("rustc-link-arg=")
        );
    }
}
