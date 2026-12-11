//! The numbered menu: main, open pull requests, a combination, previous
//! builds, and the release.

use crate::check::short_sha;
use crate::state::Build;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub draft: bool,
    pub state: String,
    pub sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Main,
    Pull(u64),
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
) -> Vec<Item> {
    let mut items = vec![Item {
        action: Action::Main,
        line: "latest main".into(),
    }];
    for pr in pulls {
        items.push(Item {
            action: Action::Pull(pr.number),
            line: pull_line(pr),
        });
    }
    if pulls.len() >= 2 {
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
    format!("#{}  {title}  {}  {state}", pr.number, pr.author)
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

/// `173+175`, `173,175` or `173 175`. Each number must be an open pull, and
/// there must be at least two.
pub fn combine_plan(spec: &str, open: &[u64]) -> Result<Vec<u64>, String> {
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
        let items = items(&pulls, &builds, Some("abc1234"), Some(release.clone()));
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
        let items = items(&[pull(173, false)], &[], None, None);
        assert_eq!(items.len(), 3);
        assert_eq!(items[2].line, "release is not installed");
        assert_eq!(items[2].action, Action::Release(None));
    }

    #[test]
    fn combine_plan_accepts_open_pulls_in_order() {
        let open = [173, 175, 180];
        assert_eq!(combine_plan("173+175", &open).unwrap(), vec![173, 175]);
        assert_eq!(combine_plan("180, 173", &open).unwrap(), vec![180, 173]);
        assert_eq!(label(&[173, 175]), "#173+#175");
        assert_eq!(label(&[]), "main");
        assert!(
            combine_plan("173", &open)
                .unwrap_err()
                .contains("two or more")
        );
        assert!(
            combine_plan("173+999", &open)
                .unwrap_err()
                .contains("not an open")
        );
        assert!(
            combine_plan("173+173", &open)
                .unwrap_err()
                .contains("twice")
        );
    }
}
