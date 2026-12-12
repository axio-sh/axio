use std::process::{Command, Output};

fn axio(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_axio"))
        .args(args)
        .output()
        .expect("start axio")
}

#[test]
fn version_matches_the_package() {
    for flag in ["--version", "-V"] {
        let output = axio(&[flag]);
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            concat!("axio ", env!("CARGO_PKG_VERSION"))
        );
    }
}

#[test]
fn no_arguments_and_help_show_the_same_usage() {
    let help = axio(&["--help"]);
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--version"));
    assert_eq!(axio(&[]), help);
    assert_eq!(axio(&["-h"]), help);
}

#[test]
fn unsupported_input_fails_without_echoing_it() {
    for args in [&["sample-prompt"][..], &["--version", "sample-prompt"]] {
        let output = axio(args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("--help"));
        assert!(!error.contains("sample-prompt"));
    }
}
