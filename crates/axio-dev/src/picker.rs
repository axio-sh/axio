//! The numbered menu: main, open pull requests, a combination, previous
//! builds, and the release; and which pull requests axd may install.

use crate::check::short_sha;
use crate::state::{Build, Pin};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub draft: bool,
    pub state: String,
    pub sha: String,
    /// `head.repo.full_name`; `None` when GitHub gave none (a deleted fork).
    pub head_repo: Option<String>,
    /// Whether the pull request changes a file the binary is built from.
    /// `true` until its files are known.
    pub changes_binary: bool,
}

impl Pull {
    pub fn pin(&self) -> Pin {
        Pin {
            number: self.number,
            sha: self.sha.clone(),
            head_repo: self.head_repo.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Main,
    Pull(u64),
    /// A pull request whose build would be main's binary.
    Unchanged(u64),
    Combine,
    Previous(String),
    Release(Option<PathBuf>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub action: Action,
    pub line: String,
}

/// `main`, `#173` or `#173+#175`.
pub fn label(numbers: &[u64]) -> String {
    if numbers.is_empty() {
        "main".into()
    } else {
        numbers
            .iter()
            .map(|n| format!("#{n}"))
            .collect::<Vec<_>>()
            .join("+")
    }
}

pub fn items(
    pulls: &[Pull],
    builds: &[Build],
    current: Option<&str>,
    release: Option<PathBuf>,
    allow_fork: bool,
) -> Vec<Item> {
    let mut items = vec![Item {
        action: Action::Main,
        line: "latest main".into(),
    }];
    // A pull request that changes no binary file stays visible, so it is
    // not mistaken for missing, but comes last and is not built: its build
    // would be main's binary under its number.
    // A fork is left out instead: picking it would only be refused. The
    // line under the menu says it is there and how to list it.
    let (changed, unchanged): (Vec<&Pull>, Vec<&Pull>) = pulls
        .iter()
        .filter(|pr| allow_fork || !pr.pin().is_fork())
        .partition(|pr| pr.changes_binary);
    for pr in &changed {
        items.push(Item {
            action: Action::Pull(pr.number),
            line: pull_line(pr),
        });
    }
    for pr in &unchanged {
        items.push(Item {
            action: Action::Unchanged(pr.number),
            line: format!("{}  (no binary change)", pull_line(pr)),
        });
    }
    if changed.len() >= 2 {
        items.push(Item {
            action: Action::Combine,
            line: "combine open pull requests".into(),
        });
    }
    for build in builds {
        let mut line = format!(
            "previous  {}  {}  built {}",
            short_sha(&build.sha),
            build.label,
            build.built
        );
        if current == Some(build.id.as_str()) {
            line.push_str("  (current)");
        }
        items.push(Item {
            action: Action::Previous(build.id.clone()),
            line,
        });
    }
    let line = match &release {
        Some(path) => format!("release  {}", path.display()),
        None => "release is not installed".into(),
    };
    items.push(Item {
        action: Action::Release(release),
        line,
    });
    items
}

fn pull_line(pr: &Pull) -> String {
    let state = if pr.draft { "draft" } else { pr.state.as_str() };
    let title: String = pr.title.chars().take(60).collect();
    let line = format!("#{}  {title}  {}  {state}", pr.number, pr.author);
    if pr.pin().is_fork() {
        format!("{line}  (fork: {})", fork_name(&pr.head_repo))
    } else {
        line
    }
}

fn fork_name(head_repo: &Option<String>) -> &str {
    head_repo.as_deref().unwrap_or("deleted repository")
}

pub fn render(items: &[Item]) -> String {
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        out.push_str(&format!("{:>2}  {}\n", i + 1, item.line));
    }
    out
}

pub fn choose<'a>(items: &'a [Item], input: &str) -> Result<&'a Item, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("enter a number".into());
    }
    let n: usize = input
        .parse()
        .map_err(|_| format!("not a number: {input}"))?;
    items
        .get(n.wrapping_sub(1))
        .ok_or_else(|| format!("there is no {n}"))
}

/// Whether a pull request that changes `files` changes the binary: anything
/// under `crates/`, the workspace's Cargo files, the toolchain or `.cargo/`.
/// A list GitHub cut short at its limit counts as a change.
pub fn changes_binary(files: &[String]) -> bool {
    files.len() >= crate::github::LISTED
        || files.iter().any(|path| {
            path.starts_with("crates/")
                || path.starts_with(".cargo/")
                || matches!(
                    path.as_str(),
                    "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml" | "rust-toolchain"
                )
        })
}

/// Why a pull request that changes no binary file is not built.
pub fn unchanged_line(number: u64) -> String {
    format!(
        "#{number} changes no file under crates/ or the Cargo files, so its build would be main's binary; pick latest main"
    )
}

/// The line under the menu when fork pull requests were left out of it.
pub fn hidden_forks_line(pulls: &[Pull], allow_fork: bool) -> Option<String> {
    if allow_fork {
        return None;
    }
    match pulls.iter().filter(|pr| pr.pin().is_fork()).count() {
        0 => None,
        1 => Some("1 pull request from a fork is hidden; axd --pick --allow-fork lists it".into()),
        n => Some(format!(
            "{n} pull requests from forks are hidden; axd --pick --allow-fork lists them"
        )),
    }
}

/// Refuses `pins` when one comes from a fork, unless `allow_fork`. With it,
/// returns the warning to print before the fork's code is compiled here.
/// Nothing for pins that all come from axio-sh/axio.
pub fn fork_policy(pins: &[Pin], allow_fork: bool) -> Result<Option<String>, String> {
    let forks: Vec<&Pin> = pins.iter().filter(|pin| pin.is_fork()).collect();
    let Some(first) = forks.first() else {
        return Ok(None);
    };
    if !allow_fork {
        return Err(format!(
            "#{} comes from a fork ({}); axd does not install forks. Use --allow-fork to build it yourself",
            first.number,
            fork_name(&first.head_repo)
        ));
    }
    let named: Vec<String> = forks
        .iter()
        .map(|pin| format!("#{} ({})", pin.number, fork_name(&pin.head_repo)))
        .collect();
    let from = if forks.len() == 1 {
        format!(
            "#{} comes from a fork ({})",
            first.number,
            fork_name(&first.head_repo)
        )
    } else {
        format!("{} come from forks", named.join(" and "))
    };
    Ok(Some(format!(
        "warning: {from}; axd compiles it here from its own clone, which runs the fork's code, build.rs included, on this machine"
    )))
}

/// What follows when a pull request from axio-sh/axio, or its CI run, fails
/// a check before its artifact is downloaded: what a fork gets. An error
/// without `allow_fork`; with it, the warning to print before compiling.
pub fn unverified(number: u64, why: &str, allow_fork: bool) -> Result<String, String> {
    if !allow_fork {
        return Err(format!(
            "#{number} {why}, so axd handles it like a fork and does not install it. Use --allow-fork to build it yourself"
        ));
    }
    Ok(format!(
        "warning: #{number} {why}, so axd does not download its artifact; it compiles that commit here, which runs its code, build.rs included, on this machine"
    ))
}

/// `173+175`, `173,175` or `173 175`. Each number must be an open pull that
/// changes the binary, and there must be at least two.
pub fn combine_plan(spec: &str, open: &[u64], unchanged: &[u64]) -> Result<Vec<u64>, String> {
    let mut numbers = Vec::new();
    for part in spec.split(|c: char| c == '+' || c == ',' || c.is_whitespace()) {
        if part.is_empty() {
            continue;
        }
        let n: u64 = part
            .parse()
            .map_err(|_| format!("not a pull request: {part}"))?;
        if !open.contains(&n) {
            return Err(format!("#{n} is not an open pull request"));
        }
        if unchanged.contains(&n) {
            return Err(unchanged_line(n));
        }
        if numbers.contains(&n) {
            return Err(format!("#{n} is listed twice"));
        }
        numbers.push(n);
    }
    if numbers.len() < 2 {
        return Err("combine two or more pull requests, for example 173+175".into());
    }
    Ok(numbers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(number: u64, draft: bool) -> Pull {
        Pull {
            number,
            title: format!("Change {number}"),
            author: "ada".into(),
            draft,
            state: "open".into(),
            sha: "abc1234dead".into(),
            head_repo: Some(crate::github::REPO.into()),
            changes_binary: true,
        }
    }

    fn previous(id: &str) -> Build {
        Build {
            id: id.into(),
            sha: "abc1234deadbeef".into(),
            label: "#173".into(),
            built: "2026-12-11 05:57:00Z".into(),
            pulls: vec![],
            dev_version: None,
            run_id: None,
            commit: None,
            digest: None,
        }
    }

    #[test]
    fn menu_offers_main_pulls_combine_previous_and_the_release() {
        let pulls = vec![pull(173, false), pull(175, true)];
        let builds = vec![previous("abc1234")];
        let release = PathBuf::from("/usr/local/bin/axio");
        let items = items(
            &pulls,
            &builds,
            Some("abc1234"),
            Some(release.clone()),
            false,
        );
        let lines: Vec<String> = items.iter().map(|i| i.line.clone()).collect();
        assert_eq!(
            lines,
            vec![
                "latest main".to_string(),
                "#173  Change 173  ada  open".to_string(),
                "#175  Change 175  ada  draft".to_string(),
                "combine open pull requests".to_string(),
                "previous  abc1234  #173  built 2026-12-11 05:57:00Z  (current)".to_string(),
                format!("release  {}", release.display()),
            ]
        );
        assert!(matches!(items[0].action, Action::Main));
        assert!(matches!(items[1].action, Action::Pull(173)));
        assert!(matches!(
            choose(&items, "2").unwrap().action,
            Action::Pull(173)
        ));
        assert_eq!(choose(&items, "9").unwrap_err(), "there is no 9");
        assert_eq!(choose(&items, "").unwrap_err(), "enter a number");
    }

    #[test]
    fn one_pull_has_no_combine_row_and_a_missing_release_is_said() {
        let items = items(&[pull(173, false)], &[], None, None, false);
        assert_eq!(items.len(), 3);
        assert_eq!(items[2].line, "release is not installed");
        assert_eq!(items[2].action, Action::Release(None));
    }

    #[test]
    fn combine_plan_accepts_open_pulls_in_order() {
        let open = [173, 175, 180];
        assert_eq!(combine_plan("173+175", &open, &[]).unwrap(), vec![173, 175]);
        assert_eq!(
            combine_plan("180, 173", &open, &[]).unwrap(),
            vec![180, 173]
        );
        assert_eq!(label(&[173, 175]), "#173+#175");
        assert_eq!(label(&[]), "main");
        assert!(
            combine_plan("173", &open, &[])
                .unwrap_err()
                .contains("two or more")
        );
        assert!(
            combine_plan("173+999", &open, &[])
                .unwrap_err()
                .contains("not an open")
        );
        assert!(
            combine_plan("173+173", &open, &[])
                .unwrap_err()
                .contains("twice")
        );
    }

    #[test]
    fn a_pull_that_changes_no_binary_file_is_listed_last_and_not_built() {
        let mut ci = pull(170, false);
        ci.title = "ci: add a gate job".into();
        ci.changes_binary = false;
        let pulls = vec![ci, pull(173, false), pull(175, false)];
        let items = items(&pulls, &[], None, None, false);
        let lines: Vec<&str> = items.iter().map(|i| i.line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "latest main",
                "#173  Change 173  ada  open",
                "#175  Change 175  ada  open",
                "#170  ci: add a gate job  ada  open  (no binary change)",
                "combine open pull requests",
                "release is not installed",
            ]
        );
        assert_eq!(items[3].action, Action::Unchanged(170));
        // One pull request that changes the binary has nothing to combine.
        let mut docs = pull(171, false);
        docs.changes_binary = false;
        let items = super::items(&[docs, pull(173, false)], &[], None, None, false);
        assert!(!items.iter().any(|i| i.action == Action::Combine));
        let err = combine_plan("173+170", &[170, 173], &[170]).unwrap_err();
        assert!(err.contains("#170 changes no file"), "{err}");
    }

    fn fork(number: u64, repo: Option<&str>) -> Pull {
        Pull {
            head_repo: repo.map(str::to_string),
            ..pull(number, false)
        }
    }

    #[test]
    fn a_fork_is_refused_by_default_and_the_message_names_its_head_repository() {
        let refused = fork_policy(&[fork(123, Some("someone/axio")).pin()], false).unwrap_err();
        assert_eq!(
            refused,
            "#123 comes from a fork (someone/axio); axd does not install forks. Use --allow-fork to build it yourself"
        );
        // One fork refuses the whole combination, wherever it is listed.
        let combined = [
            pull(173, false).pin(),
            fork(180, Some("someone/axio")).pin(),
        ];
        let refused = fork_policy(&combined, false).unwrap_err();
        assert!(
            refused.starts_with("#180 comes from a fork (someone/axio)"),
            "{refused}"
        );
    }

    #[test]
    fn forks_are_hidden_from_the_menu_unless_allowed_and_then_marked() {
        let pulls = vec![
            pull(173, false),
            fork(180, Some("someone/axio")),
            fork(181, None),
        ];
        let hidden = items(&pulls, &[], None, None, false);
        let lines: Vec<&str> = hidden.iter().map(|i| i.line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "latest main",
                "#173  Change 173  ada  open",
                "release is not installed",
            ]
        );
        assert_eq!(
            hidden_forks_line(&pulls, false).as_deref(),
            Some("2 pull requests from forks are hidden; axd --pick --allow-fork lists them")
        );
        let listed = items(&pulls, &[], None, None, true);
        let lines: Vec<&str> = listed.iter().map(|i| i.line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "latest main",
                "#173  Change 173  ada  open",
                "#180  Change 180  ada  open  (fork: someone/axio)",
                "#181  Change 181  ada  open  (fork: deleted repository)",
                "combine open pull requests",
                "release is not installed",
            ]
        );
        assert_eq!(listed[2].action, Action::Pull(180));
        assert_eq!(hidden_forks_line(&pulls, true), None);
        assert_eq!(hidden_forks_line(&[pull(173, false)], false), None);
    }

    #[test]
    fn only_crates_and_the_build_files_change_the_binary() {
        let files = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<_>>();
        assert!(!changes_binary(&files(&[
            ".github/workflows/ci.yml",
            "README.md",
            "e2e/all.sh",
            "scripts/dev-version.sh",
            "docs/crates/notes.md",
        ])));
        assert!(!changes_binary(&[]));
        for changed in [
            "crates/axio-core/src/agent.rs",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
        ] {
            assert!(changes_binary(&files(&[changed])), "{changed}");
        }
        let many: Vec<String> = (0..300).map(|i| format!("docs/{i}.md")).collect();
        assert!(changes_binary(&many), "a cut-short list counts as a change");
    }
}
