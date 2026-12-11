//! `axd` runs a dev build of axio. Its own flags are `--pick`, `--status`,
//! `--update` and `--help`, and `--allow-fork` after `--pick` or
//! `--update`; anything else is passed to the dev build.
//!
//! A pull request is pinned to the commit that was picked. The hourly check
//! only notices a newer head. Main may update in the background.

use axio_dev::check::{self, FollowUp, Notice};
use axio_dev::compile::{self};
use axio_dev::download;
use axio_dev::github;
use axio_dev::keys;
use axio_dev::paths;
use axio_dev::picker::{self, Action, Pull};
use axio_dev::self_update::{self, Outcome};
use axio_dev::state::{self, Pin, Source, State};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if let Err(e) = run() {
        eprintln!("axd: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h") if args.len() == 1 => {
            println!("{}", axio_dev::usage());
            Ok(())
        }
        Some("--pick") => pick(allow_fork(&args)?),
        Some("--status") if args.len() == 1 => status(),
        Some("--update") => update(allow_fork(&args)?),
        Some("--axd-rebuild") if args.len() == 1 => compile::worker(),
        Some("--status" | "--help" | "-h" | "--axd-rebuild") => {
            Err(format!("{} takes no arguments", args[0]))
        }
        Some("--allow-fork") => Err("--allow-fork goes after --pick or --update".into()),
        _ => launch(&args),
    }
}

/// Whether `--pick` or `--update` was given `--allow-fork`, its only option.
fn allow_fork(args: &[String]) -> Result<bool, String> {
    match &args[1..] {
        [] => Ok(false),
        [flag] if flag == "--allow-fork" => Ok(true),
        _ => Err(format!("{} takes no arguments but --allow-fork", args[0])),
    }
}

fn cache() -> Result<PathBuf, String> {
    let dir = paths::cache_dir();
    if let Some(warning) = paths::prepare_cache(&dir)? {
        eprintln!("axd: {warning}");
    }
    Ok(dir)
}

fn pick(allow_fork: bool) -> Result<(), String> {
    let cache = cache()?;
    offer_keys(&cache)?;
    let mut pulls = github::open_pulls(&github::api_base())?;
    github::mark_binary_changes(&github::api_base(), &mut pulls);
    let state = state::load(&cache);
    let release = paths::find_release(std::env::var_os("PATH").unwrap_or_default(), &cache);
    let items = picker::items(
        &pulls,
        &state.builds,
        state.current.as_deref(),
        release,
        allow_fork,
    );
    print!("{}", picker::render(&items));
    if let Some(line) = picker::hidden_forks_line(&pulls, allow_fork) {
        println!("{line}");
    }
    let _ = io::stdout().flush();
    eprint!("Choice: ");
    let _ = io::stderr().flush();
    let line = read_line()?;
    let action = picker::choose(&items, &line)?.action.clone();
    match action {
        Action::Main => build(&cache, &[], false),
        Action::Pull(number) => build_pulls(&cache, &open_pins(&pulls, &[number])?, allow_fork),
        Action::Unchanged(number) => Err(picker::unchanged_line(number)),
        Action::Combine => {
            eprint!("Pull requests (173+175): ");
            let _ = io::stderr().flush();
            let spec = read_line()?;
            let open: Vec<u64> = pulls.iter().map(|pr| pr.number).collect();
            let unchanged: Vec<u64> = pulls
                .iter()
                .filter(|pr| !pr.changes_binary)
                .map(|pr| pr.number)
                .collect();
            let numbers = picker::combine_plan(&spec, &open, &unchanged)?;
            build_pulls(&cache, &open_pins(&pulls, &numbers)?, allow_fork)
        }
        Action::Previous(id) => {
            let missing = state::edit(&cache, |state| {
                let Some(build) = state.builds.iter().find(|b| b.id == id).cloned() else {
                    return Some("that build is gone".to_string());
                };
                if paths::managed(&cache, "bin", &id).is_err()
                    || !paths::binary(&cache, &id).is_file()
                {
                    return Some(
                        "that build's binary is missing; pick a source to rebuild it".into(),
                    );
                }
                state.generation = state.generation.saturating_add(1);
                state.current = Some(id.clone());
                state.source = Some(Source {
                    label: build.label,
                    sha: build.sha,
                    pulls: build.pulls,
                    dev_version: build.dev_version,
                });
                state.pending = None;
                state.fallback = None;
                None
            })?;
            if let Some(err) = missing {
                return Err(err);
            }
            println!("axd: next launch uses that build");
            Ok(())
        }
        Action::Release(None) => Err("the release is not installed (no axio or ax on PATH)".into()),
        Action::Release(Some(path)) => {
            state::edit(&cache, |state| {
                state.generation = state.generation.saturating_add(1);
                state.source = Some(Source {
                    label: "release".into(),
                    sha: String::new(),
                    pulls: vec![],
                    dev_version: None,
                });
                state.current = None;
                state.pending = None;
                state.fallback = None;
            })?;
            println!("axd: next launch runs the release at {}", path.display());
            Ok(())
        }
    }
}

/// The pins for `numbers`, each with the commit and head repository GitHub
/// listed for it.
fn open_pins(pulls: &[Pull], numbers: &[u64]) -> Result<Vec<Pin>, String> {
    numbers
        .iter()
        .map(|n| {
            pulls
                .iter()
                .find(|pr| pr.number == *n)
                .map(Pull::pin)
                .ok_or_else(|| format!("#{n} is not an open pull request"))
        })
        .collect()
}

/// [`build`] for pull requests: a fork is refused unless `allow_fork`, and
/// with it axd warns before compiling the fork's code here.
fn build_pulls(cache: &Path, pins: &[Pin], allow_fork: bool) -> Result<(), String> {
    if let Some(warning) = picker::fork_policy(pins, allow_fork)? {
        eprintln!("axd: {warning}");
    }
    build(cache, pins, allow_fork)
}

/// Builds or downloads `pulls`, installs it and removes what it replaced,
/// all under one hold of the build lock.
fn build(cache: &Path, pulls: &[Pin], allow_fork: bool) -> Result<(), String> {
    let built = compile::build_and_install(cache, |lock| {
        compile::provide_locked(cache, pulls, allow_fork, lock)
    })?;
    println!(
        "axd: ready {} at {}; next launch uses it",
        built.label,
        check::short_sha(&built.sha)
    );
    Ok(())
}

fn status() -> Result<(), String> {
    let cache = cache()?;
    let state = state::load(&cache);
    let extra = match state.source.as_ref() {
        Some(source) if source.label == "main" => {
            let recorded = state.current.as_ref().and_then(|id| {
                state
                    .builds
                    .iter()
                    .find(|build| &build.id == id)
                    .and_then(|build| build.commit.clone())
            });
            check::main_status(&github::api_base(), source, recorded.as_deref())
        }
        _ => Vec::new(),
    };
    println!("{}", status_text(&state, &cache, &extra));
    Ok(())
}

fn status_text(state: &State, cache: &Path, extra: &[String]) -> String {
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
    if let Some(fallback) = &state.fallback {
        let why = if fallback.merged { "merged" } else { "closed" };
        lines.push(format!(
            "fallback #{} {why}; waiting for a main build",
            fallback.number
        ));
    }
    if state.pending.is_some() {
        lines.push("pending a rebuild; the next launch uses it".into());
    }
    if let Some(checked) = state.checked {
        lines.push(format!("checked {}", check::age(checked, check::now())));
    }
    lines.extend(extra.iter().cloned());
    lines.push(format!("home    {}", paths::dev_home(cache).display()));
    lines.join("\n")
}

fn update(allow_fork: bool) -> Result<(), String> {
    let cache = cache()?;
    update_self(&cache);
    let state = state::load(&cache);
    let source = state
        .source
        .clone()
        .ok_or("no build chosen; run axd --pick")?;
    if source.label == "release" {
        println!("axd: the release is the installed axio; axio update installs a newer one");
        return Ok(());
    }
    match check::inspect(&github::api_base(), &source)? {
        Notice::None => println!(
            "axd: {} at {} is up to date",
            source.label,
            check::short_sha(&source.sha)
        ),
        Notice::Ahead { pulls, .. } => build_pulls(&cache, &pulls, allow_fork)?,
        Notice::Rebuild { .. } => build(&cache, &[], false)?,
        Notice::Fallback { number, merged, .. } => {
            println!("{}", check::fallback_line(number, merged));
            build(&cache, &[], false)?;
        }
        // provide prints the ahead, behind, or diverged line, then builds.
        Notice::Local { .. } => build(&cache, &[], false)?,
        Notice::Unchecked { line } => println!("{line}"),
    }
    state::edit(&cache, |state| {
        state.checked = Some(check::now());
    })?;
    Ok(())
}

/// A failure here is reported and the dev build is still updated.
fn update_self(cache: &Path) {
    let manual = self_update::manual_command();
    match self_update::update(cache) {
        Ok(Outcome::Current) => {}
        Ok(Outcome::Updated(sha)) => {
            println!("axd: updated axd itself to {sha}; the next run uses it")
        }
        Ok(Outcome::Skipped(why)) => {
            eprintln!("axd: not updating axd itself: {why}; to reinstall it from main: {manual}")
        }
        Err(e) => {
            eprintln!("axd: could not update axd itself: {e}; to reinstall it from main: {manual}")
        }
    }
}

fn launch(args: &[String]) -> Result<(), String> {
    let cache = cache()?;
    promote(&cache)?;
    offer_keys(&cache)?;
    hourly(&cache)?;
    let state = state::load(&cache);
    let home = paths::dev_home(&cache);
    if state.source.as_ref().is_some_and(|s| s.label == "release") {
        let path = paths::find_release(std::env::var_os("PATH").unwrap_or_default(), &cache)
            .ok_or("the release is not installed (no axio or ax on PATH)")?;
        download::guard_launch(&path)?;
        return exec(&path, args, &home);
    }
    let id = state
        .current
        .clone()
        .ok_or("no build chosen; run axd --pick")?;
    paths::managed(&cache, "bin", &id)?;
    let bin = paths::binary(&cache, &id);
    let digest = state
        .builds
        .iter()
        .find(|build| build.id == id)
        .and_then(|build| build.digest.clone());
    if let Err(err) = download::guard_cached(&bin, digest.as_deref()) {
        // Without the lock a build may be writing this id; the rejected
        // build stays in state and the next launch removes it.
        let lock = if download::rejects_cached(&err) {
            compile::try_lock(&cache)?
        } else {
            None
        };
        if let Some(lock) = lock {
            let discarded = compile::discard(&cache, &id, &lock);
            let _ = state::edit(&cache, |st| {
                if st.current.as_deref() == Some(id.as_str()) {
                    st.current = None;
                }
                st.builds.retain(|build| build.id != id);
                if st.pending.as_ref().is_some_and(|build| build.id == id) {
                    st.pending = None;
                }
            });
            if let Err(discard_err) = discarded {
                return Err(format!("{err} ({discard_err})"));
            }
        }
        return Err(err);
    }
    // The digest was just compared to the file. The cache root is private to
    // this user, so another account cannot swap the binary before exec.
    // A process running as this user still can: exec takes a path, not the
    // file descriptor that was hashed. That remaining window is accepted.
    exec(&bin, args, &home)
}

/// Installs a finished background build. Skipped while another build holds
/// the lock: the pending build stays and the next launch installs it.
fn promote(cache: &Path) -> Result<(), String> {
    let Some(lock) = compile::try_lock(cache)? else {
        return Ok(());
    };
    let action = state::edit(cache, |state| {
        let Some(pending) = state.pending.clone() else {
            return Promote::None;
        };
        if paths::managed(cache, "bin", &pending.id).is_err() {
            state.pending = None;
            return Promote::None;
        }
        if !paths::binary(cache, &pending.id).is_file() {
            return Promote::None;
        }
        let fallback_main = state.fallback.is_some() && pending.label == "main";
        let same = state
            .source
            .as_ref()
            .is_some_and(|source| source.label == pending.label);
        if !same && !fallback_main {
            let id = pending.id.clone();
            state.pending = None;
            return Promote::Discard(id);
        }
        let dropped = compile::install(state, pending);
        state.fallback = None;
        Promote::Dropped(dropped)
    })?;
    match action {
        Promote::None => Ok(()),
        Promote::Discard(id) => compile::discard(cache, &id, &lock),
        Promote::Dropped(dropped) => {
            for old in dropped {
                compile::discard(cache, &old.id, &lock)?;
            }
            Ok(())
        }
    }?;
    if let Err(err) = compile::sweep_trees_locked(cache, &lock) {
        eprintln!("axd: {err}");
    }
    Ok(())
}

enum Promote {
    None,
    Discard(String),
    Dropped(Vec<axio_dev::state::Build>),
}

fn hourly(cache: &Path) -> Result<(), String> {
    let state = state::load(cache);
    if !check::check_due(state.checked, check::now()) {
        return Ok(());
    }
    let Some(source) = state.source.clone() else {
        return Ok(());
    };
    if source.label == "release" {
        return state::edit(cache, |state| {
            state.checked = Some(check::now());
        });
    }
    let notice = match check::inspect(&github::api_base(), &source) {
        Ok(notice) => notice,
        Err(_) => {
            state::edit(cache, |state| {
                state.checked = Some(check::now());
            })?;
            if state.fallback.is_some() {
                let generation = state::load(cache).generation;
                let _ = compile::spawn_rebuild(cache, &[], generation, true);
            }
            return Ok(());
        }
    };
    state::edit(cache, |state| {
        state.checked = Some(check::now());
    })?;
    match check::follow_up(&source, notice) {
        FollowUp::Nothing => Ok(()),
        FollowUp::Notice(line) => {
            eprintln!("{line}");
            Ok(())
        }
        FollowUp::BuildMain { line } => {
            eprintln!("{line}");
            let generation = state::load(cache).generation;
            let _ = compile::spawn_rebuild(cache, &[], generation, false);
            Ok(())
        }
        FollowUp::StartFallback {
            line,
            number,
            merged,
            sha,
        } => {
            eprintln!("{line}");
            let switched = state::edit(cache, |state| {
                if switch_to_installed_main(state, cache, &sha) {
                    true
                } else {
                    state.fallback = Some(state::Fallback {
                        number,
                        merged,
                        sha,
                    });
                    false
                }
            })?;
            if !switched {
                let generation = state::load(cache).generation;
                let _ = compile::spawn_rebuild(cache, &[], generation, true);
            }
            Ok(())
        }
    }
}

/// Points the running build at an installed main binary for `sha`.
/// Does nothing when that binary is not on disk, so status cannot claim main
/// while the pull request build is still what launches.
fn switch_to_installed_main(state: &mut State, cache: &Path, sha: &str) -> bool {
    if sha.is_empty() {
        return false;
    }
    let Some(existing) = state
        .builds
        .iter()
        .find(|build| build.label == "main" && check::same_commit(&build.sha, sha))
        .cloned()
    else {
        return false;
    };
    let bin = paths::binary(cache, &existing.id);
    if paths::managed(cache, "bin", &existing.id).is_err()
        || download::guard_cached(&bin, existing.digest.as_deref()).is_err()
    {
        return false;
    }
    state.current = Some(existing.id.clone());
    state.source = Some(Source {
        label: existing.label.clone(),
        sha: existing.sha.clone(),
        pulls: existing.pulls.clone(),
        dev_version: existing.dev_version.clone(),
    });
    state.pending = None;
    state.fallback = None;
    true
}

fn offer_keys(cache: &Path) -> Result<(), String> {
    if state::load(cache).keys_offered {
        return Ok(());
    }
    let release = keys::read_auth(&paths::release_agent_dir().join("auth.json"));
    let copied = keys::api_keys(&release);
    let note = keys::signin_note(&release);
    if copied.is_empty() && note.is_none() {
        return state::edit(cache, |state| {
            state.keys_offered = true;
        });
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
            keys::merge_into(&path, &release)?;
            eprintln!(
                "{}",
                keys::copied_line(path.parent().unwrap_or(path.as_path()))
            );
        }
    }
    if let Some(note) = note {
        eprintln!("{note}");
    }
    state::edit(cache, |state| {
        state.keys_offered = true;
    })?;
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use axio_dev::state::{Build, Fallback};

    #[test]
    fn allow_fork_goes_only_after_pick_or_update() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert_eq!(allow_fork(&args(&["--pick"])), Ok(false));
        assert_eq!(allow_fork(&args(&["--update", "--allow-fork"])), Ok(true));
        assert!(allow_fork(&args(&["--pick", "--allow-fork", "x"])).is_err());
        assert!(allow_fork(&args(&["--pick", "x"])).is_err());
    }

    #[test]
    fn the_binary_is_axd() {
        assert_eq!(env!("CARGO_BIN_NAME"), "axd");
    }

    #[test]
    fn status_reports_the_build_that_is_running_while_main_is_pending() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let mut state = State {
            source: Some(Source {
                label: "#173".into(),
                sha: sha.into(),
                pulls: vec![Pin {
                    number: 173,
                    sha: sha.into(),
                    head_repo: None,
                }],
                dev_version: None,
            }),
            current: Some(sha.into()),
            ..State::default()
        };
        state.builds.push(Build {
            id: sha.into(),
            sha: sha.into(),
            label: "#173".into(),
            built: "2026-12-11 00:00:00Z".into(),
            pulls: vec![],
            dev_version: None,
            run_id: None,
            commit: None,
            digest: None,
        });
        state.fallback = Some(Fallback {
            number: 173,
            merged: true,
            sha: "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef".into(),
        });
        let text = status_text(&state, Path::new("/tmp/axio-dev-cache"), &[]);
        assert!(text.contains("source  #173"), "{text}");
        assert!(
            !text.lines().any(|line| line.starts_with("source  main")),
            "{text}"
        );
        assert!(
            text.contains("fallback #173 merged; waiting for a main build"),
            "{text}"
        );
        assert!(text.contains(sha), "{text}");
    }

    #[test]
    fn status_shows_the_running_commit_and_that_main_moved_past_it() {
        let state = State {
            source: Some(Source {
                label: "main".into(),
                sha: "0.13.2-dev.22".into(),
                pulls: vec![],
                dev_version: Some("0.13.2-dev.22".into()),
            }),
            ..State::default()
        };
        let extra = vec![
            "commit  7b6081f".into(),
            "main    5 commits ahead (abc1234)".into(),
        ];
        let text = status_text(&state, Path::new("/tmp/axio-dev-cache"), &extra);
        assert!(text.contains("source  main"), "{text}");
        assert!(text.contains("sha     0.13.2-dev.22"), "{text}");
        assert!(text.contains("release 0.13.2-dev.22"), "{text}");
        assert!(text.contains("commit  7b6081f"), "{text}");
        assert!(text.contains("main    5 commits ahead (abc1234)"), "{text}");
        let unchecked = status_text(
            &state,
            Path::new("/tmp/axio-dev-cache"),
            &["main    could not be checked".into()],
        );
        assert!(unchecked.contains("could not be checked"), "{unchecked}");
        assert!(
            !unchecked.contains("up to date"),
            "status claimed main was up to date: {unchecked}"
        );
    }

    #[test]
    fn an_installed_main_build_can_replace_the_pull_and_a_missing_one_cannot() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let root = std::env::temp_dir().join(format!(
            "axd-switch-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("cache");
        let bin = paths::binary(&cache, sha);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, b"axio").unwrap();
        let mut state = State {
            source: Some(Source {
                label: "#173".into(),
                sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                pulls: vec![Pin {
                    number: 173,
                    sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                    head_repo: None,
                }],
                dev_version: None,
            }),
            current: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
            builds: vec![Build {
                id: sha.into(),
                sha: sha.into(),
                label: "main".into(),
                built: "2026-12-11 00:00:00Z".into(),
                pulls: vec![],
                dev_version: None,
                run_id: None,
                commit: None,
                digest: Some(axio_dev::hash::hex(b"axio")),
            }],
            ..State::default()
        };
        assert!(switch_to_installed_main(&mut state, &cache, sha));
        assert_eq!(state.source.as_ref().unwrap().label, "main");
        assert_eq!(state.current.as_deref(), Some(sha));
        assert!(state.fallback.is_none());

        let missing = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        state.source = Some(Source {
            label: "#173".into(),
            sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            pulls: vec![],
            dev_version: None,
        });
        state.current = Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
        state.builds[0].id = missing.into();
        state.builds[0].sha = missing.into();
        assert!(!switch_to_installed_main(&mut state, &cache, missing));
        assert_eq!(state.source.as_ref().unwrap().label, "#173");
        assert_eq!(
            state.current.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_cached_binary_is_not_treated_as_installed() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let root = std::env::temp_dir().join(format!(
            "axd-switch-link-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("cache");
        let bin = paths::binary(&cache, sha);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        let outside = root.join("outside");
        std::fs::write(&outside, b"other").unwrap();
        std::os::unix::fs::symlink(&outside, &bin).unwrap();
        let mut state = State {
            source: Some(Source {
                label: "#173".into(),
                sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                pulls: vec![],
                dev_version: None,
            }),
            current: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
            builds: vec![Build {
                id: sha.into(),
                sha: sha.into(),
                label: "main".into(),
                built: "2026-12-11 00:00:00Z".into(),
                pulls: vec![],
                dev_version: None,
                run_id: None,
                commit: None,
                digest: Some(axio_dev::hash::hex(b"other")),
            }],
            ..State::default()
        };
        assert!(
            !switch_to_installed_main(&mut state, &cache, sha),
            "a symlink was accepted as the installed binary"
        );
        assert_eq!(state.source.as_ref().unwrap().label, "#173");
        assert_eq!(std::fs::read(&outside).unwrap(), b"other");
        let _ = std::fs::remove_dir_all(&root);
    }
}
