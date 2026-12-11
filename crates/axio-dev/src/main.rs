//! `ax-dev` runs a dev build of axio. Its own flags are `--pick`, `--status`
//! and `--update`; anything else is passed to the dev build.

use axio_dev::check::{self, Notice};
use axio_dev::compile::{self};
use axio_dev::github;
use axio_dev::keys;
use axio_dev::paths;
use axio_dev::picker::{self, Action};
use axio_dev::state::{self, Pin, Source, State};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if let Err(e) = run() {
        eprintln!("ax-dev: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--pick") if args.len() == 1 => pick(),
        Some("--status") if args.len() == 1 => status(),
        Some("--update") if args.len() == 1 => update(),
        Some("--ax-dev-rebuild") if args.len() == 1 => compile::worker(),
        Some("--pick" | "--status" | "--update" | "--ax-dev-rebuild") => {
            Err(format!("{} takes no arguments", args[0]))
        }
        _ => launch(&args),
    }
}

fn cache() -> Result<PathBuf, String> {
    let dir = paths::cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

fn pick() -> Result<(), String> {
    let cache = cache()?;
    let mut state = state::load(&cache);
    offer_keys(&cache, &mut state)?;
    state::save(&cache, &state)?;
    let pulls = github::open_pulls(&github::api_base())?;
    let release = paths::find_release(std::env::var_os("PATH").unwrap_or_default(), &cache);
    let items = picker::items(&pulls, &state.builds, state.current.as_deref(), release);
    print!("{}", picker::render(&items));
    let _ = io::stdout().flush();
    eprint!("Choice: ");
    let _ = io::stderr().flush();
    let line = read_line()?;
    let action = picker::choose(&items, &line)?.action.clone();
    match action {
        Action::Main => {
            let built = compile::provide(&cache, &[])?;
            finish(&cache, &mut state, built)
        }
        Action::Pull(number) => {
            let sha = pulls
                .iter()
                .find(|pr| pr.number == number)
                .map(|pr| pr.sha.clone())
                .unwrap_or_default();
            let built = compile::provide(&cache, &[Pin { number, sha }])?;
            finish(&cache, &mut state, built)
        }
        Action::Combine => {
            eprint!("Pull requests (173+175): ");
            let _ = io::stderr().flush();
            let spec = read_line()?;
            let open: Vec<u64> = pulls.iter().map(|pr| pr.number).collect();
            let numbers = picker::combine_plan(&spec, &open)?;
            let pins: Vec<Pin> = numbers
                .iter()
                .map(|n| Pin {
                    number: *n,
                    sha: pulls
                        .iter()
                        .find(|pr| pr.number == *n)
                        .map(|pr| pr.sha.clone())
                        .unwrap_or_default(),
                })
                .collect();
            let built = compile::provide(&cache, &pins)?;
            finish(&cache, &mut state, built)
        }
        Action::Previous(id) => {
            let build = state
                .builds
                .iter()
                .find(|b| b.id == id)
                .cloned()
                .ok_or("that build is gone")?;
            if !paths::binary(&cache, &id).is_file() {
                return Err("that build's binary is missing; pick a source to rebuild it".into());
            }
            state.current = Some(id);
            state.source = Some(Source {
                label: build.label,
                sha: build.sha,
                pulls: build.pulls,
                dev_version: build.dev_version,
            });
            state::save(&cache, &state)?;
            println!("ax-dev: next launch uses that build");
            Ok(())
        }
        Action::Release(None) => Err("the release is not installed (no axio or ax on PATH)".into()),
        Action::Release(Some(path)) => {
            state.source = Some(Source {
                label: "release".into(),
                sha: String::new(),
                pulls: vec![],
                dev_version: None,
            });
            state.current = None;
            state::save(&cache, &state)?;
            println!("ax-dev: next launch runs the release at {}", path.display());
            Ok(())
        }
    }
}

fn finish(cache: &Path, state: &mut State, built: axio_dev::state::Build) -> Result<(), String> {
    let label = built.label.clone();
    let sha = check::short_sha(&built.sha).to_string();
    compile::remember(cache, state, built)?;
    println!("ax-dev: ready {label} at {sha}; next launch uses it");
    Ok(())
}

fn status() -> Result<(), String> {
    let cache = cache()?;
    let state = state::load(&cache);
    println!("{}", status_text(&state, &cache));
    Ok(())
}

fn status_text(state: &State, cache: &Path) -> String {
    let mut lines = Vec::new();
    match &state.source {
        None => lines.push("source  none".into()),
        Some(source) => {
            lines.push(format!("source  {}", source.label));
            if !source.sha.is_empty() {
                lines.push(format!("sha     {}", check::short_sha(&source.sha)));
            }
            if let Some(version) = &source.dev_version {
                lines.push(format!("release {version}"));
            }
        }
    }
    if let Some(id) = &state.current {
        if let Some(build) = state.builds.iter().find(|b| &b.id == id) {
            lines.push(format!("built   {}", build.built));
            if let Some(run) = build.run_id {
                let commit = build.commit.as_deref().unwrap_or("");
                lines.push(format!(
                    "artifact run {run} at {}",
                    check::short_sha(commit)
                ));
            }
        }
        lines.push(format!("binary  {}", paths::binary(cache, id).display()));
    }
    if state.pending.is_some() {
        lines.push("pending a rebuild; the next launch uses it".into());
    }
    if let Some(checked) = state.checked {
        lines.push(format!("checked {}", check::age(checked, check::now())));
    }
    lines.push(format!("home    {}", paths::dev_home(cache).display()));
    lines.join("\n")
}

fn update() -> Result<(), String> {
    let cache = cache()?;
    let mut state = state::load(&cache);
    let source = state
        .source
        .clone()
        .ok_or("no build chosen; run ax-dev --pick")?;
    if source.label == "release" {
        println!("ax-dev: the release is the installed axio; axio update installs a newer one");
        return Ok(());
    }
    match check::inspect(&github::api_base(), &source)? {
        Notice::None => println!(
            "ax-dev: {} at {} is up to date",
            source.label,
            check::short_sha(&source.sha)
        ),
        Notice::Rebuild { sha, .. } => {
            let built = compile::provide(&cache, &pins_at(&source.pulls, &sha))?;
            finish(&cache, &mut state, built)?;
        }
        Notice::Fallback { number, merged, .. } => {
            println!("{}", check::fallback_line(number, merged));
            let built = compile::provide(&cache, &[])?;
            finish(&cache, &mut state, built)?;
        }
    }
    state.checked = Some(check::now());
    state::save(&cache, &state)?;
    Ok(())
}

fn launch(args: &[String]) -> Result<(), String> {
    let cache = cache()?;
    let mut state = state::load(&cache);
    promote(&cache, &mut state)?;
    offer_keys(&cache, &mut state)?;
    hourly(&cache, &mut state);
    state::save(&cache, &state)?;
    let home = paths::dev_home(&cache);
    if state.source.as_ref().is_some_and(|s| s.label == "release") {
        let path = paths::find_release(std::env::var_os("PATH").unwrap_or_default(), &cache)
            .ok_or("the release is not installed (no axio or ax on PATH)")?;
        return exec(&path, args, &home);
    }
    let id = state
        .current
        .clone()
        .ok_or("no build chosen; run ax-dev --pick")?;
    let bin = paths::binary(&cache, &id);
    if !bin.is_file() {
        return Err("the chosen build is missing; run ax-dev --pick".into());
    }
    exec(&bin, args, &home)
}

fn promote(cache: &Path, state: &mut State) -> Result<(), String> {
    let Some(pending) = state.pending.clone() else {
        return Ok(());
    };
    if !paths::binary(cache, &pending.id).is_file() {
        return Ok(());
    }
    let same = state
        .source
        .as_ref()
        .is_some_and(|s| s.label == pending.label);
    if !same {
        state.pending = None;
        compile::discard(cache, &pending.id);
        return Ok(());
    }
    compile::remember(cache, state, pending)
}

fn hourly(cache: &Path, state: &mut State) {
    if !check::check_due(state.checked, check::now()) {
        return;
    }
    let Some(source) = state.source.clone() else {
        return;
    };
    if source.label == "release" {
        state.checked = Some(check::now());
        return;
    }
    let notice = match check::inspect(&github::api_base(), &source) {
        Ok(notice) => notice,
        Err(_) => {
            state.checked = Some(check::now());
            return;
        }
    };
    state.checked = Some(check::now());
    match notice {
        Notice::None => {}
        Notice::Rebuild { label, sha } => {
            eprintln!("{}", check::rebuild_line(&label, &sha));
            let _ = compile::spawn_rebuild(cache, &pins_at(&source.pulls, &sha));
        }
        Notice::Fallback {
            number,
            merged,
            main_sha,
        } => {
            eprintln!("{}", check::fallback_line(number, merged));
            state.source = Some(Source {
                label: "main".into(),
                sha: main_sha.clone().unwrap_or_default(),
                pulls: vec![],
                dev_version: None,
            });
            if let Some(sha) = &main_sha {
                if let Some(existing) = state.builds.iter().find(|b| {
                    b.label == "main" && b.dev_version.is_none() && check::same_commit(&b.sha, sha)
                }) {
                    state.current = Some(existing.id.clone());
                    return;
                }
                eprintln!("{}", check::rebuild_line("main", sha));
            }
            let _ = compile::spawn_rebuild(cache, &[]);
        }
    }
}

fn offer_keys(cache: &Path, state: &mut State) -> Result<(), String> {
    if state.keys_offered {
        return Ok(());
    }
    let release = keys::read_auth(&paths::release_agent_dir().join("auth.json"));
    let copied = keys::api_keys(&release);
    let note = keys::signin_note(&release);
    if copied.is_empty() && note.is_none() {
        state.keys_offered = true;
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        return Ok(());
    }
    if !copied.is_empty() {
        eprint!("Copy API keys from the release install into the dev home? [y/N] ");
        let _ = io::stderr().flush();
        let line = read_line()?;
        if matches!(line.trim(), "y" | "Y" | "yes" | "Yes") {
            let path = paths::dev_home(cache).join("auth.json");
            let mut dev = keys::read_auth(&path);
            keys::merge_keys(&mut dev, &release);
            keys::write_auth(&path, &dev)?;
            eprintln!(
                "ax-dev: copied API keys into {}",
                path.parent().unwrap_or(Path::new(&path)).display()
            );
        }
    }
    if let Some(note) = note {
        eprintln!("{note}");
    }
    state.keys_offered = true;
    Ok(())
}

/// A single pull's new head, so an artifact download follows the commit that moved.
fn pins_at(pulls: &[Pin], sha: &str) -> Vec<Pin> {
    let mut pulls = pulls.to_vec();
    if pulls.len() == 1 {
        pulls[0].sha = sha.to_string();
    }
    pulls
}

fn read_line() -> Result<String, String> {
    let mut line = String::new();
    let n = io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Err("no choice".into());
    }
    Ok(line)
}

fn exec(bin: &Path, args: &[String], home: &Path) -> Result<(), String> {
    let mut cmd = Command::new(bin);
    cmd.args(args).env("AXIO_HOME", home);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        Err(format!("could not run {}: {err}", bin.display()))
    }
    #[cfg(not(unix))]
    {
        let status = cmd
            .status()
            .map_err(|e| format!("could not run {}: {e}", bin.display()))?;
        std::process::exit(status.code().unwrap_or(1));
    }
}
