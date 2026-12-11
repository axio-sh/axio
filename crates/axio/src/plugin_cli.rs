//! `axio plugin install | list | remove | update`: the command-line half —
//! the usage and the messages it prints. The plugin management itself is in
//! axio-core.

use crate::plugins;
use axio_core::plugin_cli::{describe, install, list, parse_source, remove, update};
use std::path::Path;

pub const USAGE: &str = "Usage: axio plugin install <git-url | owner/repo | git:host/owner/repo[@ref] | path> [--project]
       axio plugin list
       axio plugin update [name] [--project]
       axio plugin remove <name> [--project]";

/// Entry point for `axio plugin …`.
/// `imported` holds the accepted items from other harnesses, when importing is on.
pub fn main(
    args: &[String],
    home: &Path,
    cwd: &Path,
    imported: Vec<crate::import::Item>,
) -> Result<(), String> {
    let project = args.iter().any(|a| a == "--project");
    let rest: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--project")
        .collect();
    let root = crate::settings::project_root(cwd);
    let dir = if project {
        root.join(".axio/plugins")
    } else {
        home.join("plugins")
    };
    match rest.as_slice() {
        ["install", source] => {
            let p = install(&dir, &parse_source(source, cwd), source)?;
            println!(
                "installed {} {} into {}",
                p.name,
                p.version.as_deref().unwrap_or(""),
                p.root.display()
            );
            let what = describe(&p.root);
            if what.is_empty() {
                println!("it declares nothing axio uses yet");
            }
            for line in what {
                println!("  {line}");
            }
            println!(
                "Hooks and MCP servers run with your permissions from the next session; `axio plugin remove {}` undoes this.",
                p.name
            );
            if project {
                println!("Project plugins load only in trusted projects.");
            }
            Ok(())
        }
        ["list"] => {
            println!(
                "{}",
                list(
                    &[
                        ("global", home.join("plugins")),
                        ("project", root.join(".axio/plugins"))
                    ],
                    &imported
                )
            );
            Ok(())
        }
        ["update"] => {
            for p in plugins::list(&dir, None) {
                match update(&dir, &p.name) {
                    Ok(m) => println!("{m}"),
                    Err(e) => println!("{}: {e}", p.name),
                }
            }
            Ok(())
        }
        ["update", name] => update(&dir, name).map(|m| println!("{m}")),
        ["remove", name] => remove(&dir, name).map(|m| println!("{m}")),
        _ => Err(USAGE.into()),
    }
}
