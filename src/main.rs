use std::process::ExitCode;

const HELP: &str = "Axio

Usage: axio [--help | --version]

  -h, --help       Show this help
  -V, --version    Print the installed version";

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    match (args.next(), args.next()) {
        (None, None) => println!("{HELP}"),
        (Some(flag), None) if flag == "--help" || flag == "-h" => println!("{HELP}"),
        (Some(flag), None) if flag == "--version" || flag == "-V" => {
            println!("axio {}", env!("CARGO_PKG_VERSION"));
        }
        _ => {
            eprintln!("Unsupported arguments. Run axio --help for usage.");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
