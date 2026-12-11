//! `axio settings`: read and change settings.json without starting a
//! session, so it works offline and before any sign-in.

use crate::settings;
use std::path::Path;
use std::process::ExitCode;

pub const USAGE: &str = "Usage: axio settings [--project] get <key>
       axio settings [--project] set <key> <value>
       axio settings [--project] list [--json]
       axio settings path

With no arguments at a terminal, the list /settings shows; Esc leaves it.

  get    a setting's value as the files in effect give it
  set    the value is JSON when it parses, otherwise text; null removes it
  list   every setting that is set, or the whole object with --json
  path   the settings files in effect, in the order they apply

Keys are dotted, such as statusLine.afterTurn. Writes go to
~/.axio/agent/settings.json, or this project's .axio/settings.json with
--project, which also makes get and list read only that file.";

pub fn main(args: &[String], home: &Path, cwd: &Path) -> Result<ExitCode, String> {
    let project = args.iter().any(|a| a == "--project");
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--project")
        .collect();
    let root = settings::project_root(cwd);
    let project_file = root.join(".axio").join("settings.json");
    let files = if project {
        vec![project_file.clone()]
    } else {
        settings::files(home, cwd)
    };
    match rest.as_slice() {
        [] => return interactive(home, cwd),
        ["get", key] => {
            settings::check_key(key)?;
            match settings::get(&files, key)? {
                Some(serde_json::Value::String(s)) => println!("{s}"),
                Some(v) => println!("{v}"),
                None => return Err(format!("{key} is not set")),
            }
        }
        ["set", key, value] => {
            let file = if project {
                &project_file
            } else {
                &home.join("settings.json")
            };
            settings::write(file, key, settings::value(value))?;
            if project && settings::Trust::load(home).decision(&root) != settings::Decision::Trusted
            {
                eprintln!(
                    "axio: saved; this project is not trusted yet, so its settings apply once you trust it at the next start"
                );
            }
        }
        ["list"] => {
            for (key, value) in settings::flat(&settings::merged(&files)?) {
                println!("{key} = {value}");
            }
        }
        ["list", "--json"] => println!("{:#}", settings::merged(&files)?),
        ["path"] => {
            for f in &files {
                println!("{}", f.display());
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(ExitCode::SUCCESS)
}

/// The `/settings` list at a terminal; elsewhere there is nothing to show.
fn interactive(home: &Path, cwd: &Path) -> Result<ExitCode, String> {
    #[cfg(feature = "tui")]
    {
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            axio_tui::settings(home, cwd)?;
            return Ok(ExitCode::SUCCESS);
        }
    }
    let _ = (home, cwd);
    Err(USAGE.into())
}
