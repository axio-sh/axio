//! `axio work`: the minimal worker. One task, run in this process over the
//! sub-agent machinery (`child`), with a short worker prompt, only the tools
//! named, and no AGENTS.md, skills, plugins, hooks, MCP servers or session
//! file unless asked. It ends with one result.

use crate::child::{Sees, Spec};
use crate::front_end::{Event, FrontEnd};
use crate::message::Message;
use crate::provider::{Model, Usage};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const USAGE: &str = "Usage: axio work [options] <task>

Runs one task with the smallest axio that can finish it: a short worker
prompt, only the tools named, and no AGENTS.md, skills, plugins, hooks, MCP
servers or session file unless asked.

Options:
  -m, --model <provider/model|cheap>  the model; cheap is the provider's small one
  --effort <level>                    reasoning effort
  --tools <A,B,...>                   tools to offer (default Read,Edit,Write,Grep,Glob)
  --max-turns <n>                     stop after n model replies (default 10)
  --rules                             include the project's AGENTS.md
  --session                           keep a session file
  --json                              print the result as one JSON object

Exit status: 0 done, 1 error, 3 stopped at --max-turns.";

pub const DEFAULT_TOOLS: [&str; 5] = ["Read", "Edit", "Write", "Grep", "Glob"];
pub const MAX_TURNS: usize = 10;

#[derive(Debug, Default, PartialEq)]
pub struct Options {
    pub task: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub tools: Vec<String>,
    pub max_turns: usize,
    pub rules: bool,
    pub session: bool,
    pub json: bool,
}

/// Reads `axio work`'s arguments. Words that are not options make the task;
/// after `--`, every word does.
pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        tools: DEFAULT_TOOLS.iter().map(|t| t.to_string()).collect(),
        max_turns: MAX_TURNS,
        ..Options::default()
    };
    let mut task: Vec<&str> = Vec::new();
    let mut words_only = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let next = args.get(i + 1).cloned();
        let value = || next.clone().ok_or_else(|| format!("{a} needs a value"));
        if words_only {
            task.push(a);
            i += 1;
            continue;
        }
        match a {
            "--" => words_only = true,
            "-m" | "--model" => {
                o.model = Some(value()?);
                i += 1;
            }
            "--effort" => {
                o.effort = Some(value()?);
                i += 1;
            }
            "--tools" => {
                o.tools = value()?
                    .split(',')
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(String::from)
                    .collect();
                i += 1;
            }
            "--max-turns" => {
                o.max_turns = value()?
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or_else(|| "--max-turns needs a number above 0".to_string())?;
                i += 1;
            }
            "--rules" => o.rules = true,
            "--session" => o.session = true,
            "--json" => o.json = true,
            f if f.starts_with('-') && f.len() > 1 => {
                return Err(format!("unknown option {f} (see axio work --help)"));
            }
            word => task.push(word),
        }
        i += 1;
    }
    o.task = task.join(" ");
    if o.task.trim().is_empty() {
        return Err("axio work needs a task (see axio work --help)".into());
    }
    if o.tools.is_empty() {
        return Err("--tools needs at least one tool".into());
    }
    Ok(o)
}

/// The model `--model` names, the configured one, or the default; `cheap`
/// is the small model of that one's provider, as a role's `fast` is.
pub fn model(asked: Option<&str>, settings: &crate::settings::Settings) -> String {
    let configured = settings
        .model
        .clone()
        .unwrap_or_else(|| crate::provider::DEFAULT_MODEL.to_string());
    match asked {
        Some("cheap") => crate::roles::fast_model(&settings.subagents, &Model::parse(&configured)),
        Some(m) => m.to_string(),
        None => configured,
    }
}

/// Counts what the model replies cost.
#[derive(Default)]
struct Tally {
    usage: Usage,
}

impl FrontEnd for Tally {
    fn event(&mut self, event: Event<'_>) {
        if let Event::Usage(u) = event {
            self.usage.input += u.input;
            self.usage.output += u.output;
            self.usage.cache_read += u.cache_read;
            self.usage.cache_write += u.cache_write;
        }
    }
}

/// Runs the task in `cwd` and returns the result and the exit status.
pub fn run(o: &Options, home: &Path, cwd: PathBuf) -> (Value, u8) {
    let started = Instant::now();
    let settings = crate::settings::Settings::load(home, None).unwrap_or_default();
    let spec = Spec {
        task: o.task.clone(),
        tools: o.tools.clone(),
        cwd: Some(cwd.clone()),
        model: Some(model(o.model.as_deref(), &settings)),
        effort: o.effort.clone(),
        context: if o.rules { Sees::Rules } else { Sees::Brief },
        max_turns: Some(o.max_turns),
        no_session: !o.session,
        ..Spec::default()
    };
    let mut agent = match crate::child::agent(&spec, home, cwd.clone(), None) {
        Ok(a) => a,
        Err(e) => {
            let report = json!({
                "answer": "", "stopped": "error", "error": e, "turns": 0,
                "model": spec.model, "tools": spec.tools,
                "seconds": started.elapsed().as_secs_f64(),
            });
            return (report, 1);
        }
    };
    agent.system = crate::context::worker_prompt(&cwd, o.rules);
    let mut tally = Tally::default();
    let before = agent.messages.len();
    let result = agent.prompt(&o.task, &mut tally);
    let turns = agent.messages[before..]
        .iter()
        .filter(|m| matches!(m, Message::Assistant { .. }))
        .count();
    let answer = agent
        .messages
        .last()
        .filter(|m| matches!(m, Message::Assistant { .. }))
        .map(|m| m.text())
        .unwrap_or_default();
    let (stopped, code) = match &result {
        Ok(()) => ("done", 0),
        Err(e) if e.starts_with("reached the turn limit") => ("max_turns", 3),
        Err(_) => ("error", 1),
    };
    let u = tally.usage;
    let spend = agent.spent();
    let mut report = json!({
        "answer": answer,
        "stopped": stopped,
        "turns": turns,
        "tokens": {"input": u.input, "output": u.output,
                   "cache_read": u.cache_read, "cache_write": u.cache_write},
        "cost_usd": spend.usd,
        "on_plan": spend.on_plan,
        "model": format!("{}/{}", agent.model.provider, agent.model.id),
        "tools": agent.tool_names(),
        "session": agent.session.as_ref().map(|s| s.path.display().to_string()),
        "seconds": started.elapsed().as_secs_f64(),
    });
    if let Err(e) = result {
        report["error"] = json!(e);
    }
    (report, code)
}

/// The result without `--json`: the answer, then one line on stderr.
pub fn summary(report: &Value) -> String {
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let mut line = format!(
        "axio work: {} after {} turn(s) on {}, {} tokens in, {} out",
        report["stopped"].as_str().unwrap_or("error"),
        n(&report["turns"]),
        report["model"].as_str().unwrap_or("?"),
        n(&report["tokens"]["input"]),
        n(&report["tokens"]["output"]),
    );
    if let Some(e) = report["error"].as_str() {
        line.push_str(&format!(": {}", crate::text::clean(e)));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_task_is_every_word_that_is_not_an_option() {
        let o = parse(&args(&["--json", "fix", "the", "-m", "x/y", "parser"])).unwrap();
        assert_eq!(o.task, "fix the parser");
        assert_eq!(o.model.as_deref(), Some("x/y"));
        assert!(o.json);
        assert_eq!(o.tools, DEFAULT_TOOLS);
        assert_eq!(o.max_turns, MAX_TURNS);
    }

    #[test]
    fn after_a_double_dash_options_are_words() {
        let o = parse(&args(&["--", "explain", "--json"])).unwrap();
        assert_eq!(o.task, "explain --json");
        assert!(!o.json);
    }

    #[test]
    fn tools_are_a_comma_list() {
        let o = parse(&args(&["--tools", "Read, Grep,", "t"])).unwrap();
        assert_eq!(o.tools, ["Read", "Grep"]);
    }

    #[test]
    fn bad_arguments_say_why() {
        for (a, want) in [
            (
                &["--tools", ",", "t"][..],
                "--tools needs at least one tool",
            ),
            (
                &["--max-turns", "0", "t"][..],
                "--max-turns needs a number above 0",
            ),
            (&["--max-turns"][..], "--max-turns needs a value"),
            (&["--frob", "t"][..], "unknown option --frob"),
            (&["--json"][..], "needs a task"),
        ] {
            let e = parse(&args(a)).unwrap_err();
            assert!(e.contains(want), "{a:?}: {e}");
        }
    }

    #[test]
    fn cheap_is_the_configured_providers_small_model() {
        let mut s = crate::settings::Settings {
            model: Some("anthropic/claude-opus-5-5".into()),
            ..Default::default()
        };
        assert_eq!(model(Some("cheap"), &s), "anthropic/claude-haiku-4-5");
        assert_eq!(model(Some("openai/gpt-x"), &s), "openai/gpt-x");
        assert_eq!(model(None, &s), "anthropic/claude-opus-5-5");
        s.subagents.fast_model = Some("openai/mini".into());
        assert_eq!(model(Some("cheap"), &s), "openai/mini");
    }

    #[test]
    fn the_summary_names_how_it_ended() {
        let r = json!({"stopped": "max_turns", "turns": 3, "model": "a/b",
                       "tokens": {"input": 9, "output": 4}, "error": "reached the turn limit (3)"});
        assert_eq!(
            summary(&r),
            "axio work: max_turns after 3 turn(s) on a/b, 9 tokens in, 4 out: reached the turn limit (3)"
        );
    }
}
