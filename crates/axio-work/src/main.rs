//! Experiment only (not for merging): `axio work` as its own binary, so a
//! hosted run can measure what a worker-only build weighs.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", axio_core::work::USAGE);
        return ExitCode::SUCCESS;
    }
    let options = match axio_core::work::parse(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("axio-work: {e}");
            return ExitCode::from(2);
        }
    };
    let home = axio_core::context::home();
    axio_core::auth::set_home(&home);
    axio_core::private::set_logs(home.join("logs"));
    axio_core::authlog::set_launch("work");
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("axio-work: {e}");
            return ExitCode::FAILURE;
        }
    };
    let (report, code) = axio_core::work::run(&options, &home, cwd);
    if options.json {
        println!("{report}");
    } else {
        println!("{}", report["answer"].as_str().unwrap_or_default());
        eprintln!("{}", axio_core::work::summary(&report));
    }
    ExitCode::from(code)
}
