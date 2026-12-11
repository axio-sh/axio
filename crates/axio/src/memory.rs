//! The manual memory commands. This entry point needs neither workspace
//! setup nor provider configuration.

use axio_core::memory::{Scope, Store};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub fn main(args: &[String]) -> Result<ExitCode, String> {
    let cli = Args::parse(args)?;
    let scope = match cli.project {
        Some(root) => {
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            let root = root.map_or_else(|| axio_core::settings::project_root(&cwd), |root| axio_core::path::resolve(&cwd, root));
            Scope::project(&root)?
        }
        None => Scope::global(),
    };
    let home = axio_core::context::home();
    let store = Store::new(&home);
    let snapshot = store.read(&scope)?;
    let revision = snapshot.revision;
    match cli.command {
        "list" if !cli.json => {
            if snapshot.entries.is_empty() {
                println!("No memory entries in this scope.");
            }
            for entry in snapshot.entries {
                println!("{}  {}", entry.id, axio_core::text::clean(&entry.text));
            }
        }
        "list" | "export" => {
            let mut stdout = io::stdout().lock();
            serde_json::to_writer_pretty(&mut stdout, &snapshot).map_err(|e| e.to_string())?;
            writeln!(stdout).map_err(|e| e.to_string())?;
        }
        "add" => println!("{}", store.add(&scope, revision, cli.words[0])?.id),
        "edit" => {
            let id = cli.words[0];
            let text = match cli.words.get(1) {
                Some(text) => text.to_string(),
                None => {
                    let entry = snapshot.entries.iter().find(|entry| entry.id == id)
                        .ok_or("memory entry not found in this scope")?;
                    editor(&entry.text)?
                }
            };
            store.edit(&scope, revision, id, &text)?;
        }
        "rm" => store.remove(&scope, revision, cli.words[0])?,
        "delete-all" => {
            if !cli.yes {
                let stdin = io::stdin();
                if !stdin.is_terminal() {
                    return Err("memory delete-all needs --yes when stdin is not a terminal".into());
                }
                eprint!("Delete all {} memory entries in this scope? [y/N] ", snapshot.entries.len());
                let mut answer = String::new();
                stdin.read_line(&mut answer).map_err(|e| e.to_string())?;
                if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    return Ok(ExitCode::SUCCESS);
                }
            }
            let count = store.delete_all(&scope, revision)?;
            println!("Deleted {count} memory entries.");
        }
        _ => unreachable!("checked while parsing"),
    }
    Ok(ExitCode::SUCCESS)
}

struct Args<'a> {
    command: &'a str,
    project: Option<Option<&'a str>>,
    words: Vec<&'a str>,
    json: bool,
    yes: bool,
}

impl<'a> Args<'a> {
    fn parse(args: &'a [String]) -> Result<Self, String> {
        const USAGE: &str = "invalid memory arguments; see axio memory --help";
        let (command, rest) = args.split_first().map_or(("list", &[][..]), |(verb, rest)| (verb.as_str(), rest));
        let mut parsed = Self { command, project: None, words: Vec::new(), json: false, yes: false };
        let min_words = match command {
            "list" | "export" | "delete-all" => 0,
            "add" | "edit" | "rm" => 1,
            _ => return Err(USAGE.into()),
        };
        let mut scoped = false;
        let mut args = rest.iter().map(String::as_str).peekable();
        while let Some(arg) = args.next() {
            match arg {
                "--" => {
                    parsed.words.extend(args);
                    break;
                }
                "--global" | "--project" if scoped => return Err("select only one memory scope".into()),
                "--global" => scoped = true,
                "--project" => {
                    let root = if parsed.words.len() >= min_words && args.peek().is_some_and(|arg| !arg.starts_with('-')) {
                        args.next()
                    } else {
                        None
                    };
                    parsed.project = Some(root);
                    scoped = true;
                }
                "--set" if command == "edit" && parsed.words.len() == 1 => {
                    parsed.words.push(args.next().filter(|word| !word.starts_with("--")).ok_or(USAGE)?);
                }
                "--json" if command == "list" && !parsed.json => parsed.json = true,
                "--yes" if command == "delete-all" && !parsed.yes => parsed.yes = true,
                flag if flag.starts_with('-') => return Err(USAGE.into()),
                word => parsed.words.push(word),
            }
        }
        let max_words = if command == "edit" { 2 } else { min_words };
        if !(min_words..=max_words).contains(&parsed.words.len()) {
            return Err(USAGE.into());
        }
        Ok(parsed)
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        let id = axio_core::crypto::base64url(&axio_core::crypto::random(12)?);
        let path = std::env::temp_dir().join(format!("axio-memory-editor-{id}"));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn editor(previous: &str) -> Result<String, String> {
    let program = std::env::var_os("EDITOR").ok_or("set EDITOR or pass new text with --set")?;
    let scratch = Scratch::new()?;
    let path = scratch.0.join("memory.txt");
    axio_core::private::write(&path, previous.as_bytes()).map_err(|e| e.to_string())?;
    let status = Command::new(program).arg(&path).status().map_err(|e| format!("could not open EDITOR: {e}"))?;
    if !status.success() {
        return Err("memory editor exited unsuccessfully".into());
    }
    read_edited(&path)
}

fn read_edited(path: &Path) -> Result<String, String> {
    if !std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
        return Err("memory editor did not leave a regular file".into());
    }
    // Four bytes per Unicode scalar, plus one byte to spot overflow.
    const LIMIT: u64 = 4_000;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text).map_err(|_| "could not read memory editor text")?;
    if text.len() as u64 > LIMIT {
        return Err("memory editor text is too large".into());
    }
    Ok(text)
}
