mod auth;
mod child;
mod editor;
mod export;
mod interactive;
mod markdown;
mod menu;
mod oauth;
mod panels;
mod plugin_cli;
mod setup;
mod term;
mod ui;
mod update;

// The core crate holds the harness; the binary keeps its old paths.
pub use axio_core::{
    acp, agent, authlog, background, chatgpt, compact, context, cost, crypto, hooks, import, mcp,
    message, permissions, plan, plugins, print, private, profile, provider, roles, sandbox, search,
    session, settings, skills, sse, subagent, toml_lite, tools, web, workspace,
};

use agent::Agent;
use axio_core::front_end::{Event, FrontEnd};
use provider::Model;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "axio: a minimal coding agent

Usage: axio [options] [prompt...]
       axio plugin install|list|update|remove ...
       axio import   (use hooks, plugins and MCP servers from other harnesses)
       axio mcp list | login <name> | logout <name>
       axio auth list | set <provider> [field] | remove <provider>
       axio profile [name]   (show or set the default profile)
       axio update [--check]   (install the latest release)
       axio export [-s <session>] [-o <file>] [--full]   (a session as Markdown)
       axio app   (open the desktop app; macOS, in development)
       axio acp [--profile <name>] [--trust]   (serve the Agent Client Protocol)

ax is the same as axio; axio-full, axio-min (or any axio-<profile>) start
that profile.

Options:
  -p, --print           Answer one prompt (argument or stdin) and exit
      --output-format <format>  With -p: text (default), json (one object
                        at the end) or stream-json (a line for each step)
  -m, --model <model>   provider/model, e.g. anthropic/claude-opus-5-5,
                        openai/<id>, openrouter/<vendor>/<id>,
                        ollama-cloud/<model>, opencode-go/<model> (env AXIO_MODEL)
  -e, --effort <level>  low, medium, high, xhigh or max (env AXIO_EFFORT)
      --ultra           Turn ultra on, on a model whose list offers it
  -c, --continue        Continue the most recent session in this directory
  -r, --resume          Pick one of this directory's recent sessions
  -s, --session <file>  Continue a session, by its file or its id
      --no-session      Do not save this session
      --profile <name>  minimal, standard (default), full or one in
                        ~/.axio/agent/profiles/ (env AXIO_PROFILE)
      --trust           Trust this project's configuration for this run
      --permission-mode <mode>  default, acceptEdits, plan or bypassPermissions
                        (env AXIO_PERMISSION_MODE; Shift+Tab cycles it)
      --dangerously-skip-permissions  Never ask (bypassPermissions)
      --no-project-config  Ignore this project's .axio/ and .mcp.json
      --no-import       Skip hooks, plugins and servers from other harnesses
  -h, --help            Show this help
  -V, --version         Show the version

Interactive: Enter sends, Alt-Enter or a trailing \\ adds a line, Tab
completes a /command or an @path, Up/Down walk history, Ctrl-R searches it,
Esc or Ctrl-C stops a running turn, Enter during one sends what you typed to
the model at its next step, Ctrl-D exits. @path attaches a file.
Commands: /new, /undo, /rewind, /history, /output, /compact, /status, /context, /init,
/model <model>, /effort <level>, /ultra, /fast, /permissions, /settings, /mcp, /skills, /agents,
/hooks, /plugins, /session, /help, /quit, plus your own

Credentials come from the environment (ANTHROPIC_API_KEY or
ANTHROPIC_AUTH_TOKEN, OPENAI_API_KEY, OPENROUTER_API_KEY, OLLAMA_CLOUD_API_KEY,
OPENCODE_GO_API_KEY or OPENCODE_API_KEY, <NAME>_BASE_URL and <NAME>_API_KEY
for other providers) or from ~/.axio/agent/auth.json, which
`axio auth set <provider>` writes.";

/// The interactive header's name. A dev build adds a short `dev` tag.
fn program_title(dev: Option<&str>) -> &'static str {
    match dev {
        Some(sha) if !sha.is_empty() => "axio dev",
        _ => "axio",
    }
}

#[derive(Default)]
struct Args {
    print: bool,
    format: print::Format,
    model: Option<String>,
    effort: Option<String>,
    ultra: bool,
    resume_latest: bool,
    pick_session: bool,
    session: Option<PathBuf>,
    no_session: bool,
    trust: bool,
    permission_mode: Option<String>,
    profile: Option<String>,
    no_project_config: bool,
    no_import: bool,
    /// `axio mcp …`, run after configuration loads.
    mcp_command: Option<Vec<String>>,
    /// `axio agents`: list the sub-agent roles.
    list_roles: bool,
    prompt: Vec<String>,
}

impl Args {
    /// How to open the workspace for these arguments.
    fn options(&self, interactive: bool) -> workspace::Options {
        workspace::Options {
            interactive,
            trust: self.trust,
            no_project_config: self.no_project_config,
            no_import: self.no_import,
            profile: self.profile.clone().or_else(program_profile),
            model: self.model.clone(),
            effort: self.effort.clone(),
            ultra: self.ultra,
            permission_mode: self.permission_mode.clone(),
            resume: match (&self.session, self.resume_latest, self.pick_session) {
                (Some(p), _, _) => workspace::Resume::Named(p.clone()),
                (None, true, _) => workspace::Resume::Latest,
                (None, false, true) => workspace::Resume::Pick,
                _ => workspace::Resume::New,
            },
            no_session: self.no_session,
            inspect: if self.mcp_command.is_some() {
                Some(workspace::Inspect::Mcp)
            } else if self.list_roles {
                Some(workspace::Inspect::Roles)
            } else {
                None
            },
            ..workspace::Options::default()
        }
    }
}

/// The profile this program's name picks: `axio-full` picks `full`.
fn program_profile() -> Option<String> {
    std::env::args()
        .next()
        .and_then(|a| profile::from_program(&a))
}

fn version_line(release: &str, dev: Option<(&str, &str, &str)>) -> String {
    match dev {
        Some((version, source, built)) => format!("axio {version} ({source}, built {built})"),
        None => format!("axio {release}"),
    }
}

/// This executable, which sub-agents run as `axio agent --attached`.
fn axio_exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("cannot find axio itself: {e}"))
}

fn parse_args() -> Result<Option<Args>, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |flag: &str| it.next().ok_or(format!("{flag} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                let dev = option_env!("AXIO_DEV").map(|version| {
                    (
                        version,
                        option_env!("AXIO_DEV_FROM").unwrap_or("main"),
                        option_env!("AXIO_DEV_BUILT").unwrap_or("unknown"),
                    )
                });
                println!("{}", version_line(env!("CARGO_PKG_VERSION"), dev));
                return Ok(None);
            }
            "-p" | "--print" => a.print = true,
            "--output-format" => a.format = print::Format::parse(&value(&arg)?)?,
            "-m" | "--model" => a.model = Some(value(&arg)?),
            "-e" | "--effort" => a.effort = Some(value(&arg)?),
            "--ultra" => a.ultra = true,
            "-c" | "--continue" => a.resume_latest = true,
            "-r" | "--resume" => a.pick_session = true,
            "-s" | "--session" => a.session = Some(value(&arg)?.into()),
            "--no-session" => a.no_session = true,
            "--trust" => a.trust = true,
            "--permission-mode" => a.permission_mode = Some(value(&arg)?),
            "--dangerously-skip-permissions" => {
                a.permission_mode = Some("bypassPermissions".into())
            }
            "--profile" => a.profile = Some(value(&arg)?),
            "--no-project-config" => a.no_project_config = true,
            "--no-import" => a.no_import = true,
            "--" => a.prompt.extend(it.by_ref()),
            s if s.starts_with('-') && s.len() > 1 => return Err(format!("unknown option {s}")),
            _ => a.prompt.push(arg),
        }
    }
    Ok(Some(a))
}

/// The model with its effort, for the header and /model. Ultra shows in
/// the level's place, since it is what a request then carries.
fn model_line(agent: &Agent) -> String {
    let mut s = agent.model.id.clone();
    if agent.ultra_on() {
        s.push_str(" ultra");
    } else if let Some(e) = &agent.effort {
        s.push_str(&format!(" {e}"));
    }
    let refused = agent
        .fast_refused
        .load(std::sync::atomic::Ordering::Relaxed);
    if agent.fast && !refused && agent.model.fast_mode().is_some() {
        s.push_str(" fast");
    }
    s
}

/// `/status`: what this session runs on, in a few lines.
fn status_lines(
    agent: &Agent,
    profile: &profile::Profile,
    project: Option<&std::path::Path>,
    term: &ui::Term,
    servers: &[mcp::ServerConfig],
    failed: &[String],
) -> Vec<String> {
    let fast = match (agent.model.fast_mode(), agent.fast) {
        (None, _) => "not available for this model".to_string(),
        (Some(_), true) => "on".to_string(),
        (Some(_), false) => "off (/fast)".to_string(),
    };
    let ultra = match (agent.model.ultra(), agent.ultra) {
        (None, _) => "not available for this model".to_string(),
        (Some(_), true) => "on".to_string(),
        (Some(_), false) => "off (/ultra)".to_string(),
    };
    let modules = agent.modules.names().join(", ");
    let running = agent.mcp().servers().len();
    let needs = failed.iter().filter(|f| f.contains(mcp::SIGN_IN)).count();
    let mcp = match (servers.len(), needs) {
        (0, _) => "none configured".to_string(),
        (n, 0) => format!("{running} of {n} running"),
        (n, k) => format!("{running} of {n} running, {k} need sign-in (/mcp)"),
    };
    let window = agent.model.context_window();
    let used = agent.context.max(agent.estimated_context());
    let mut lines = vec![
        format!(
            "model      {} · {}",
            agent.model,
            agent.effort.as_deref().unwrap_or("default effort")
        ),
        format!("ultra      {ultra}"),
        format!("fast mode  {fast}"),
        format!(
            "profile    {} · {}",
            profile.name,
            if modules.is_empty() {
                "no modules".into()
            } else {
                modules
            }
        ),
        format!(
            "project    {}",
            project.map_or("no trusted project configuration".to_string(), |p| p
                .display()
                .to_string())
        ),
        format!(
            "session    {}",
            agent
                .session
                .as_ref()
                .map_or("not saved".to_string(), |s| s.path.display().to_string())
        ),
        format!(
            "context    {} of {} ({}%)",
            ui::tokens(used),
            ui::tokens(window),
            used * 100 / window.max(1)
        ),
        format!(
            "this run   {} · {} out · {}",
            panels::plural(term.turns as usize, "turn"),
            ui::tokens(term.total_out),
            cost_label(agent)
        ),
        format!(
            "speed      {}",
            agent
                .session_speed()
                .label()
                .map_or("not measured yet".to_string(), |l| format!(
                    "{l} (session average)"
                ))
        ),
        format!("MCP        {mcp}"),
        format!(
            "sub-agents {}",
            if agent.has_subagents() {
                "on (/agents)"
            } else {
                "off in this profile"
            }
        ),
    ];
    // The latest sign-in problem, when a ChatGPT model could have had one.
    if agent.model.provider == chatgpt::PROVIDER
        && let Some(brief) = authlog::latest().as_deref().and_then(authlog::brief)
    {
        lines.push(format!("sign-in    {brief}"));
    }
    lines
}

/// `/context`: what fills the context window, part by part.
fn context_lines(
    agent: &Agent,
    library: &skills::Library,
    cwd: &std::path::Path,
    color: bool,
) -> Vec<String> {
    let parts = context::context_parts(agent, library, cwd);
    let mut lines = panels::context_view(
        &parts,
        agent.model.context_window(),
        agent.compact_at(),
        color,
    );
    if agent.context > 0 {
        lines.push(format!(
            "the last reply measured {} in all",
            ui::tokens(agent.context)
        ));
    }
    lines
}

/// The status line under the prompt: model, context and what the session
/// has cost so far.
fn footer(agent: &Agent, items: &[&str]) -> String {
    let window = agent.model.context_window().max(1);
    let used = agent.context.max(agent.estimated_context());
    // The permission mode shows whenever it is not the default.
    let mode = match agent.permissions().mode {
        permissions::Mode::Default => None,
        m => Some(format!("{} (shift+tab)", m.label())),
    };
    mode.into_iter()
        .chain(items.iter().map(|item| match *item {
            "model" => model_line(agent),
            "context" => format!("{}% context", used * 100 / window),
            _ => cost_label(agent),
        }))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The line after a turn, with the chosen items; those not measured this
/// turn are left out.
fn turn_line(term: &ui::Term, agent: &Agent, items: &[&str]) -> String {
    let t = &term.turn;
    let speed = agent.turn_speed();
    let parts: Vec<String> = items
        .iter()
        .filter_map(|item| match *item {
            "context" => Some(format!(
                "{} of {} context",
                ui::tokens(agent.context),
                ui::tokens(agent.model.context_window())
            )),
            "output" => Some(format!("{} out", ui::tokens(t.output))),
            "cache" => {
                let sent = t.input + t.cache_read + t.cache_write;
                (t.cache_read * 100)
                    .checked_div(sent)
                    .filter(|p| *p > 0)
                    .map(|p| format!("{p}% cached"))
            }
            "time" => Some(format!("{:.1}s", term.turn_started.elapsed().as_secs_f64())),
            "speed" => speed.rate().map(|r| format!("{r:.0} tok/s")),
            "first" => speed.first_token().map(|f| format!("first token {f:.1}s")),
            _ => None,
        })
        .collect();
    parts.join(" · ")
}

/// What the session has cost, or how this model is paid for before any
/// call has been priced.
fn cost_label(agent: &Agent) -> String {
    let spent = agent.spent();
    if spent != cost::Spend::default() {
        return spent.label();
    }
    if agent.model.provider == chatgpt::PROVIDER {
        "ChatGPT plan".into()
    } else if cost::price(&agent.model, false, 0).is_none() && !cost::reports(&agent.model) {
        "no price list".into()
    } else {
        spent.label()
    }
}

/// `/ultra`: turns ultra on or off for this session, on a model whose list
/// offers it, and says what the list says it does.
fn toggle_ultra(agent: &mut Agent) -> String {
    let Some(note) = agent.model.ultra() else {
        agent.ultra = false;
        return format!("{} has no ultra", agent.model);
    };
    agent.ultra = !agent.ultra;
    match (agent.ultra, note.is_empty()) {
        (false, _) => "ultra off for this session".into(),
        (true, true) => "ultra on for this session".into(),
        (true, false) => format!("ultra on for this session: {note}"),
    }
}

/// `/effort <level>` and `--effort`: sets the level. Ultra is a switch and
/// not a level, so asking for it here turns the switch on and keeps the
/// level.
fn set_effort(agent: &mut Agent, level: &str) -> String {
    if level == provider::ULTRA {
        agent.ultra = false;
        return toggle_ultra(agent);
    }
    agent.effort = Some(level.to_string());
    format!("effort: {level} for this session")
}

/// `/fast`: turns fast mode on or off for this session, on models that
/// have it, and says what it costs.
fn toggle_fast(agent: &mut Agent) -> String {
    let Some(f) = agent.model.fast_mode() else {
        return format!(
            "fast mode is not available for {}; it runs on Claude Opus 5.5, Fable 5.2 and Mythos 5.2 (research preview on Opus 5 and Opus 4.8)",
            agent.model
        );
    };
    agent.fast = !agent.fast;
    agent
        .fast_refused
        .store(false, std::sync::atomic::Ordering::Relaxed);
    if !agent.fast {
        return "fast mode off for this session".into();
    }
    format!(
        "fast mode on for this session: up to 2.5x faster output at ${} / ${} per million tokens{}",
        f.price.0,
        f.price.1,
        if f.preview { " (research preview)" } else { "" }
    )
}

fn history_path() -> std::path::PathBuf {
    context::home().join("history.jsonl")
}

fn load_history() -> Vec<String> {
    let text = std::fs::read_to_string(history_path()).unwrap_or_default();
    let mut all: Vec<String> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let skip = all.len().saturating_sub(500);
    all.drain(..skip);
    all
}

fn save_history(entry: &str) {
    let path = history_path();
    if let Some(dir) = path.parent() {
        let _ = private::dir(dir);
    }
    if let Ok(mut f) = private::append(&path) {
        let _ = writeln!(f, "{}", serde_json::Value::String(entry.into()));
    }
}

enum Input {
    Line(String),
    Exit,
}

/// Edits one prompt until Enter. Ctrl-C twice on an empty line, or Ctrl-D,
/// exits.
/// `cycle` is Shift+Tab: it moves to the next permission mode and returns
/// the new status line.
fn read_prompt(
    editor: &mut editor::Editor,
    keys: &mut term::Keys,
    cycle: &mut dyn FnMut() -> String,
) -> Input {
    let mut width = term::width();
    let mut drawn = editor.layout(width);
    print!("{}", drawn.redraw(0));
    let _ = io::stdout().flush();
    let mut last_interrupt: Option<Instant> = None;
    loop {
        let Some(key) = keys.next() else {
            return Input::Exit;
        };
        let outcome = editor.handle(key);
        let previous = drawn.cursor_row;
        match outcome {
            editor::Outcome::Submit(text) => {
                // Leave the submitted text on screen, then start below it.
                let mut done = editor::Editor::default();
                done.echo = true;
                done.handle(term::Key::Paste(text.clone()));
                println!("{}", done.layout(width).redraw(previous));
                let _ = io::stdout().flush();
                return Input::Line(text);
            }
            editor::Outcome::Exit => {
                println!();
                return Input::Exit;
            }
            editor::Outcome::Interrupt => {
                if last_interrupt.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    println!();
                    return Input::Exit;
                }
                last_interrupt = Some(Instant::now());
                print!("\r\x1b[J\x1b[2m(Ctrl-C again or Ctrl-D to exit)\x1b[0m\n");
                drawn = editor.layout(width);
                print!("{}", drawn.redraw(0));
                let _ = io::stdout().flush();
                continue;
            }
            editor::Outcome::CycleMode => {
                editor.footer = cycle();
            }
            editor::Outcome::Redraw => {
                width = term::width();
                print!("\x1b[2J\x1b[H");
                drawn = editor.layout(width);
                print!("{}", drawn.redraw(0));
                let _ = io::stdout().flush();
                continue;
            }
            editor::Outcome::Editing => {}
        }
        drawn = editor.layout(width);
        print!("{}", drawn.redraw(previous));
        let _ = io::stdout().flush();
    }
}

/// The command after a leading `!`, which runs in the shell without the
/// model.
fn shell_command(input: &str) -> Option<&str> {
    Some(input.strip_prefix('!')?.trim()).filter(|c| !c.is_empty())
}

/// Runs a `!` command, printing its output line by line as it arrives.
/// Esc or Ctrl-C stops it.
fn run_shell(command: &str, cwd: &std::path::Path, term: &mut ui::Term) -> Result<String, String> {
    let mut pending = Vec::new();
    let print = |bytes: &[u8]| {
        let line = term::clean(&String::from_utf8_lossy(bytes));
        println!("{}", line.trim_end_matches('\n'));
    };
    let keys = &mut term.keys;
    let result = tools::shell(
        command,
        cwd,
        &mut || keys.as_mut().is_some_and(|k| k.stop_requested()),
        &mut |chunk| {
            pending.extend_from_slice(chunk);
            while let Some(i) = pending.iter().position(|b| *b == b'\n') {
                print(&pending.drain(..=i).collect::<Vec<u8>>());
            }
        },
    );
    if !pending.is_empty() {
        print(&pending);
    }
    match &result {
        Ok(_) => {}
        Err(e) if e.ends_with(tools::STOPPED) => eprintln!("{}", term.dim("stopped")),
        Err(e) => {
            let last = e.lines().last().unwrap_or_default();
            let status = last.trim_start_matches('[').trim_end_matches(']');
            eprintln!("{}", term.paint("\x1b[33m", status));
        }
    }
    let text = match &result {
        Ok(t) | Err(t) => t.clone(),
    };
    term.last_output = Some((format!("$ {command}"), text));
    result
}

/// Built-in commands: name, arguments, what each does and its section in
/// /help.
const BUILTINS: [(&str, &str, &str, &str); 30] = [
    ("new", "", "start a new session", "Session"),
    ("resume", "", "pick a saved session to continue", "Session"),
    ("compact", "", "summarize the conversation now", "Session"),
    (
        "undo",
        "",
        "put back the files the last turn wrote or edited",
        "Session",
    ),
    (
        "output",
        "",
        "show the last tool call's full result",
        "Session",
    ),
    (
        "status",
        "",
        "model, profile, context and servers at a glance",
        "Session",
    ),
    ("context", "", "what fills the context window", "Session"),
    (
        "rewind",
        "",
        "go back to an earlier message (or Esc twice)",
        "Session",
    ),
    ("history", "", "pick a prompt you typed before", "Session"),
    (
        "init",
        "[notes]",
        "write or improve this project's AGENTS.md",
        "Session",
    ),
    ("session", "", "show the session file", "Session"),
    (
        "model",
        "[provider/model]",
        "pick or switch the model",
        "Model",
    ),
    ("permissions", "", "the permission mode and rules", "Model"),
    ("effort", "[level]", "pick or set reasoning effort", "Model"),
    (
        "ultra",
        "",
        "ultra on or off, on models that have it",
        "Model",
    ),
    (
        "fast",
        "",
        "fast mode on or off, on models that have it",
        "Model",
    ),
    (
        "login",
        "[provider]",
        "save an API key for a provider",
        "Model",
    ),
    (
        "logout",
        "[provider]",
        "remove a provider's saved key",
        "Model",
    ),
    (
        "mcp",
        "",
        "MCP servers: status, tools, sign-in",
        "Extensions",
    ),
    (
        "skills",
        "",
        "skills and commands; run or inspect one",
        "Extensions",
    ),
    ("agents", "", "sub-agent roles", "Extensions"),
    ("hooks", "", "configured hooks by event", "Extensions"),
    (
        "plugins",
        "",
        "installed plugins and what they provide",
        "Extensions",
    ),
    (
        "profile",
        "",
        "show the profile, modules and plugins",
        "Extensions",
    ),
    (
        "settings",
        "",
        "change settings for new sessions",
        "Extensions",
    ),
    ("help", "", "list the commands", "Help"),
    ("quit", "", "exit (or Ctrl-D)", "Help"),
    ("exit", "", "exit (or Ctrl-D)", "Help"),
    ("clear", "", "start a new session", "Session"),
    ("models", "", "pick the model", "Model"),
];

/// Other names for built-ins, which work but stay out of the menu and help.
const ALIASES: [&str; 3] = ["exit", "clear", "models"];

/// Every slash command with what it does, built-ins first.
fn command_list(lib: &skills::Library) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = BUILTINS
        .iter()
        .filter(|(n, ..)| !ALIASES.contains(n))
        .map(|(n, _, about, _)| (n.to_string(), about.to_string()))
        .collect();
    for c in &lib.commands {
        rows.push((c.name.clone(), c.description.clone()));
    }
    for k in lib.skills.iter().filter(|k| k.invocable) {
        let about: String = k.description.chars().take(70).collect();
        rows.push((k.name.clone(), format!("{about} (skill)")));
    }
    rows
}

fn help(lib: &skills::Library) -> String {
    let usage = |n: &str, args: &str| {
        if args.is_empty() {
            format!("/{n}")
        } else {
            format!("/{n} {args}")
        }
    };
    let mut sections: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (n, args, about, group) in BUILTINS.iter().filter(|(n, ..)| !ALIASES.contains(n)) {
        let row = (usage(n, args), about.to_string());
        match sections.iter_mut().find(|(g, _)| g == group) {
            Some((_, rows)) => rows.push(row),
            None => sections.push((group.to_string(), vec![row])),
        }
    }
    let mut yours: Vec<(String, String)> = lib
        .commands
        .iter()
        .map(|c| (format!("/{}", c.name), c.description.clone()))
        .collect();
    for k in lib.skills.iter().filter(|k| k.invocable) {
        let about: String = k.description.chars().take(70).collect();
        yours.push((format!("/{}", k.name), format!("{about} (skill)")));
    }
    if !yours.is_empty() {
        sections.push(("Yours".into(), yours));
    }
    let width = sections
        .iter()
        .flat_map(|(_, rows)| rows.iter().map(|(a, _)| a.chars().count()))
        .max()
        .unwrap_or(0);
    let mut s = String::new();
    for (group, rows) in &sections {
        s.push_str(&format!("  {group}\n"));
        for (a, b) in rows {
            s.push_str(&format!("    {a:width$}  {b}\n"));
        }
    }
    s.push_str(
        "\n  / opens the command menu · Tab completes · Up/Down history · Ctrl-R searches it",
    );
    s.push_str("\n  Enter sends · Alt-Enter or a trailing \\ adds a line · Esc stops a turn");
    s.push_str(
        "\n  !command runs in your shell without the model; the output goes with your next message",
    );
    s
}

/// `axio mcp list | login <name> | logout <name>`.
fn mcp_command(sub: &[String], servers: &mcp::Config) -> Result<(), String> {
    let find = |name: &str| {
        servers
            .servers
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| format!("no MCP server named {name}; `axio mcp list` shows them"))
    };
    let remote = |name: &str| -> Result<String, String> {
        find(name)?
            .url
            .clone()
            .ok_or_else(|| format!("{name} is a local server; only HTTP servers sign in"))
    };
    match sub
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["list"] | [] => {
            for s in &servers.servers {
                let how = match &s.url {
                    Some(url) => format!(
                        "{url}{}",
                        if oauth::signed_in(url) {
                            " (signed in)"
                        } else {
                            ""
                        }
                    ),
                    None => [s.command.as_str()]
                        .into_iter()
                        .chain(s.args.iter().map(String::as_str))
                        .collect::<Vec<_>>()
                        .join(" "),
                };
                println!("{}  {how}", s.name);
            }
            for skipped in &servers.skipped {
                println!("skipped: {skipped}");
            }
            Ok(())
        }
        ["login", name] => {
            let url = remote(name)?;
            oauth::login(&url, &oauth::open_browser)?;
            println!("signed in to {name}");
            Ok(())
        }
        ["logout", name] => {
            let url = remote(name)?;
            if oauth::logout(&url)? {
                println!("signed out of {name}");
            } else {
                println!("{name} was not signed in");
            }
            Ok(())
        }
        _ => Err("usage: axio mcp list | login <name> | logout <name>".into()),
    }
}

/// `axio agents`: the sub-agent roles.
fn list_roles(roles: &[roles::Role]) {
    for r in roles {
        let pick = |p: &roles::Pick| match p {
            roles::Pick::Inherit => "inherit".to_string(),
            roles::Pick::Choose => "choose".to_string(),
            roles::Pick::Value(v) => v.clone(),
        };
        let tools = r
            .tools
            .as_ref()
            .map_or("the main agent's".into(), |t| t.join(", "));
        println!(
            "{}  model {} · effort {} · tools {tools}\n    {}\n    {}",
            r.name,
            pick(&r.model),
            pick(&r.effort),
            r.description,
            r.source
        );
    }
}

/// `axio acp`: serves the Agent Client Protocol on stdin and stdout. Each
/// session is configured as a `-p` run in its folder would be.
fn acp_main(flags: &[String]) -> Result<(), String> {
    let mut trust = false;
    let mut profile = None;
    let mut it = flags.iter();
    while let Some(f) = it.next() {
        match f.as_str() {
            "--trust" => trust = true,
            "--profile" => profile = Some(it.next().ok_or("--profile needs a name")?.clone()),
            other => return Err(format!("axio acp: unknown option {other}")),
        }
    }
    let home = context::home();
    oauth::set_home(&home);
    let _ = private::dir(&home);
    private::set_logs(home.join("logs"));
    authlog::set_launch("acp");
    let sessions_home = home.clone();
    let (preview_home, preview_profile) = (home.clone(), profile.clone());
    let preview: acp::Preview = Box::new(move |cwd| {
        let options = workspace::Options {
            trust,
            profile: preview_profile.clone().or_else(program_profile),
            no_session: true,
            preview: true,
            ..workspace::Options::default()
        };
        match workspace::prepare(&preview_home, cwd, &options, &mut setup::Console)? {
            workspace::Opened::Ready(p) => Ok(p.agent),
            _ => Err("nothing to run".into()),
        }
    });
    let make: acp::Make = Box::new(move |cwd, resume, mcp| {
        let session = match resume {
            Some(id) => {
                let path = session::dir_for(&home, cwd).join(format!("{id}.jsonl"));
                if !path.is_file() {
                    return Err(format!("no session {id} in {}", cwd.display()));
                }
                Some(path)
            }
            None => None,
        };
        let options = workspace::Options {
            trust,
            profile: profile.clone().or_else(program_profile),
            resume: session.map_or(workspace::Resume::New, workspace::Resume::Named),
            client_mcp: Some(mcp.clone()),
            ..workspace::Options::default()
        };
        let workspace::Opened::Ready(p) =
            workspace::prepare(&home, cwd, &options, &mut setup::Console)?
        else {
            return Err("nothing to run".into());
        };
        let root = settings::project_root(cwd);
        let root = root.canonicalize().unwrap_or(root);
        // The sandbox is set once per process, for the first folder.
        if sandbox::active().is_some_and(|s| !s.writable.contains(&root)) {
            return Err(format!(
                "this axio acp process is sandboxed to another project; start another for {}",
                root.display()
            ));
        }
        Ok((p.agent, p.library))
    });
    let peer = acp::Peer::new(Box::new(io::stdout()));
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = peer.clone();
    let to_server = tx.clone();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str(&line) {
                Ok(msg) => {
                    if let Some(m) = reader.route(msg) {
                        let _ = to_server.send(m);
                    }
                }
                Err(e) => eprintln!("axio acp: ignored a line that is not JSON: {e}"),
            }
        }
        reader.close();
    });
    // Model lists need the network; sessions start without waiting.
    std::thread::spawn(move || {
        let models: Vec<String> = provider::signed_in()
            .iter()
            .filter_map(|p| provider::models(p).ok())
            .flatten()
            .collect();
        let _ =
            tx.send(serde_json::json!({"method": "_axio/models", "params": {"models": models}}));
    });
    acp::Server::new(peer, make, sessions_home)
        .with_preview(preview)
        .run(rx);
    background::stop_all();
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("axio: {}", term::clean(&e));
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let all: Vec<String> = std::env::args().skip(1).collect();
    if all.first().is_some_and(|a| a == "import") {
        let home = context::home();
        let accepted = workspace::imports(&home, true, true, &mut setup::Console)?;
        // Scanning is off until the user opts in; accepting something
        // turns it on so those items load and new ones are offered.
        if !accepted.is_empty() {
            settings::set(&home, "importFromOtherHarnesses", serde_json::json!("ask"))?;
        }
        println!(
            "{} item(s) from other harnesses in use{}",
            accepted.len(),
            if accepted.is_empty() {
                ""
            } else {
                "; axio now checks for new ones at start"
            }
        );
        return Ok(ExitCode::SUCCESS);
    }
    // Hidden: a sub-agent's process, started by a parent axio.
    if all.first().is_some_and(|a| a == "agent") {
        return Ok(if child::main(&all[1..])? {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    if all.first().is_some_and(|a| a == "acp") {
        acp_main(&all[1..])?;
        return Ok(ExitCode::SUCCESS);
    }
    if all.first().is_some_and(|a| a == "update") {
        return update::main(&all[1..]);
    }
    if all.first().is_some_and(|a| a == "app") {
        open_app(std::env::consts::OS, |program, args| {
            std::process::Command::new(program)
                .args(args)
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })?;
        return Ok(ExitCode::SUCCESS);
    }
    if all.first().is_some_and(|a| a == "export") {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        export::main(&all[1..], &context::home(), &cwd)?;
        return Ok(ExitCode::SUCCESS);
    }
    if all.first().is_some_and(|a| a == "profile") {
        let home = context::home();
        match all.get(1) {
            Some(name) => println!(
                "default profile is now {}",
                profile::set_default(&home, name)?
            ),
            None => {
                let current = settings::Settings::load(&home, None)?
                    .profile
                    .unwrap_or_else(|| profile::DEFAULT.into());
                println!("default profile: {current}");
                println!(
                    "built in: minimal (min), standard, full; your own: ~/.axio/agent/profiles/<name>.json"
                );
                println!("one run: axio --profile <name>, or the axio-<name> / ax-<name> commands");
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if all.first().is_some_and(|a| a == "auth") {
        auth::main(&all[1..], &context::home())?;
        return Ok(ExitCode::SUCCESS);
    }
    if all.first().is_some_and(|a| a == "plugin") {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let home = context::home();
        let importing = settings::Settings::load(&home, None)?
            .import_from_other_harnesses
            .is_some_and(|v| v == "ask");
        let imported = if importing {
            workspace::imports(&home, false, false, &mut setup::Console)?
        } else {
            Vec::new()
        };
        plugin_cli::main(&all[1..], &home, &cwd, imported)?;
        return Ok(ExitCode::SUCCESS);
    }
    let args = if all.first().is_some_and(|a| a == "agents") {
        Args {
            list_roles: true,
            print: true,
            no_session: true,
            ..Args::default()
        }
    } else if all.first().is_some_and(|a| a == "mcp") {
        Args {
            mcp_command: Some(all[1..].to_vec()),
            print: true,
            no_session: true,
            ..Args::default()
        }
    } else {
        let Some(args) = parse_args()? else {
            return Ok(ExitCode::SUCCESS);
        };
        args
    };
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let home = context::home();
    oauth::set_home(&home);
    // Transcripts, history and tool output can hold anything a tool saw;
    // keep the whole folder private, including files from older versions.
    let _ = private::dir(&home);
    private::set_logs(home.join("logs"));
    // For the sign-in diagnostic log: how this axio was started.
    authlog::set_launch(if args.print { "cli" } else { "tui" });
    let interactive = !args.print && io::stdin().is_terminal();
    if interactive && args.format != print::Format::Text {
        return Err("--output-format json and stream-json need -p".into());
    }
    let opened = workspace::prepare(&home, &cwd, &args.options(interactive), &mut setup::Console)?;
    let prepared = match opened {
        workspace::Opened::Ready(p) => *p,
        workspace::Opened::Mcp(servers) => {
            mcp_command(args.mcp_command.as_deref().unwrap_or_default(), &servers)?;
            return Ok(ExitCode::SUCCESS);
        }
        workspace::Opened::Roles(roles) => {
            list_roles(&roles);
            return Ok(ExitCode::SUCCESS);
        }
    };
    let workspace::Prepared {
        mut agent,
        library,
        sources,
        project,
        profile,
        mut status_line,
        servers,
        mcp_failed,
        role_list,
        resumed,
        source,
    } = prepared;
    let sessions = session::dir_for(&home, &cwd);

    let no_color = std::env::var_os("NO_COLOR").is_some();
    let mut term = ui::Term::new(
        &cwd,
        io::stderr().is_terminal() && !no_color,
        io::stdout().is_terminal() && !no_color,
    );

    let mut prompt = args.prompt.join(" ");
    if args.print || !io::stdin().is_terminal() {
        // With a prompt argument, stdin is extra input (`git diff | axio -p
        // "review"`); wait a little for it rather than forever.
        let has_input = prompt.is_empty() || term::input_within(Duration::from_secs(3));
        if !has_input {
            eprintln!("axio: nothing arrived on stdin within 3s; going on without it");
        }
        if has_input && (prompt.is_empty() || !io::stdin().is_terminal()) {
            let mut piped = String::new();
            io::stdin()
                .read_to_string(&mut piped)
                .map_err(|e| e.to_string())?;
            prompt = [prompt, piped].join("\n").trim().to_string();
        }
        if prompt.is_empty() {
            return Err("no prompt".into());
        }
        let expand = |prompt: String| match skills::command(&library, &prompt) {
            Some(Ok(expanded)) => Ok(expanded),
            Some(Err(e)) => Err(e),
            None => Ok(prompt),
        };
        if args.format != print::Format::Text {
            let prompt = expand(prompt)?;
            let out = &mut io::stdout().lock();
            let ok = print::run(&mut agent, source, &prompt, args.format, out, &mut |text| {
                eprintln!("axio: {text}")
            });
            background::stop_all();
            return Ok(if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        agent.start(source, &mut term)?;
        let prompt = expand(prompt)?;
        let result = agent.prompt(&prompt, &mut term);
        agent.end("other", &mut term);
        background::stop_all();
        result?;
        return Ok(ExitCode::SUCCESS);
    }

    let _raw = term::RawMode::enter().ok_or("could not configure the terminal (stty failed)")?;
    term.keys = Some(term::Keys::spawn());
    agent.start(source, &mut term)?;
    eprintln!(
        "{} {}",
        term.paint("\x1b[1m", program_title(option_env!("AXIO_DEV"))),
        term.dim(&format!(
            "{} · {} · {}",
            model_line(&agent),
            profile.name,
            ui::short_path(
                &cwd.display().to_string(),
                std::path::Path::new("/nonexistent")
            )
        ))
    );
    let resumed = match resumed {
        0 => String::new(),
        n => format!("resumed {n} message{} · ", if n == 1 { "" } else { "s" }),
    };
    eprintln!(
        "{}",
        term.dim(&format!("{resumed}Esc stops a turn · /help · Ctrl-D exits"))
    );
    let recap = ui::recap(&agent.messages);
    if !recap.is_empty() {
        eprintln!();
        for line in recap {
            eprintln!("{}", term.dim(&line));
        }
    }
    // `!` commands run since the last message, for the model with the next.
    let mut shell_notes: Vec<String> = Vec::new();
    let mut editor = editor::Editor::default();
    editor.history = load_history();
    editor.cwd = Some(cwd.clone());
    editor.commands = command_list(&library);
    let mut models = interactive::ModelCache::new();
    editor.color = term.color;
    // With no credential for the model's provider there is nothing to talk
    // to yet: offer every way to sign in, a subscription included, before
    // the first prompt. Leaving the list still gets a prompt.
    if auth::missing_key(&agent.model.provider) {
        eprintln!(
            "{}",
            term.dim(&format!("not signed in to {} yet", agent.model.provider))
        );
        interactive::login(&mut agent, &mut term, &mut models, "");
        if auth::missing_key(&agent.model.provider) {
            eprintln!(
                "{}",
                term.dim("still not signed in: /login signs in, and /model picks another provider's model")
            );
        }
    }
    loop {
        if prompt.is_empty() {
            println!();
            editor.footer = footer(
                &agent,
                &panels::shown(&status_line.under_prompt, &panels::UNDER_PROMPT),
            );
            let keys = term.keys.as_mut().expect("keys");
            let items = panels::shown(&status_line.under_prompt, &panels::UNDER_PROMPT);
            let mut cycle = || {
                agent.set_mode(agent.permissions().mode.next());
                footer(&agent, &items)
            };
            match read_prompt(&mut editor, keys, &mut cycle) {
                Input::Line(line) => {
                    save_history(&line);
                    prompt = line;
                }
                Input::Exit => break,
            }
        }
        let input = std::mem::take(&mut prompt);
        let input = input.trim();
        if input.starts_with('!') {
            if let Some(command) = shell_command(input) {
                let result = run_shell(command, &agent.cwd, &mut term);
                shell_notes.push(tools::shell_note(command, &result));
            }
            continue;
        }
        match input
            .split_once(' ')
            .map_or((input, ""), |(c, r)| (c, r.trim()))
        {
            ("", _) => continue,
            ("/quit" | "/exit", _) => break,
            ("/model" | "/models", "") => {
                interactive::pick_model(&mut agent, &mut term, &mut models, None);
            }
            ("/login", p) => interactive::login(&mut agent, &mut term, &mut models, p),
            ("/logout", p) => interactive::logout(&mut term, &mut models, p),
            ("/effort", "") => interactive::pick_effort(&mut agent, &mut term),
            ("/resume", _) => interactive::resume(&mut agent, &mut term, &sessions),
            ("/new" | "/clear", _) => {
                shell_notes.clear();
                agent.messages.clear();
                agent.context = 0;
                if agent.session.is_some() {
                    agent.session = Some(session::Session::create(&sessions, &cwd)?);
                }
                eprintln!("{}", term.dim("new session"));
            }
            ("/compact", _) => match agent.compact("manual", &mut term) {
                Ok(true) => {}
                Ok(false) => eprintln!("{}", term.dim("nothing older to compact")),
                Err(e) => eprintln!("axio: {}", term::clean(&e)),
            },
            ("/output", _) => match &term.last_output {
                Some((title, text)) => {
                    eprintln!("{}", term.dim(&format!("── {title}")));
                    println!("{}", text.trim_end());
                }
                None => eprintln!("{}", term.dim("no tool has run yet")),
            },
            ("/undo", _) => match agent.undo() {
                Ok(done) => {
                    for (path, restored) in done {
                        let what = if restored { "restored" } else { "removed" };
                        let path = ui::short_path(&path.display().to_string(), &cwd);
                        eprintln!("{}", term.dim(&format!("{what} {path}")));
                    }
                }
                Err(e) => eprintln!("{}", term.dim(&e)),
            },
            ("/fast", _) => eprintln!("{}", term.dim(&toggle_fast(&mut agent))),
            ("/ultra", _) => eprintln!("{}", term.dim(&toggle_ultra(&mut agent))),
            ("/mcp", _) => interactive::mcp(&agent, &mut term, &servers.servers, &mcp_failed),
            ("/skills", _) => {
                if let Some(run) = interactive::skills(&mut term, &library) {
                    prompt = run;
                }
            }
            ("/agents", _) => interactive::agents(&mut term, &role_list, agent.has_subagents()),
            ("/hooks", _) => {
                for l in panels::hook_lines(&agent.hooks.list()) {
                    eprintln!("  {l}");
                }
            }
            ("/plugins", _) => {
                let plugins = sources.all_plugins();
                if plugins.is_empty() {
                    eprintln!(
                        "{}",
                        term.dim("no plugins installed; `axio plugin install <git url>` adds one")
                    );
                }
                for (name, version, root) in plugins {
                    let provides = panels::plugin_provides(&root).join(", ");
                    eprintln!(
                        "  {name}{}  {}",
                        version.map(|v| format!(" {v}")).unwrap_or_default(),
                        term.dim(&format!(
                            "{} · {}",
                            if provides.is_empty() {
                                "nothing axio uses"
                            } else {
                                &provides
                            },
                            root.display()
                        ))
                    );
                }
            }
            ("/permissions", _) => {
                let p = agent.permissions();
                eprintln!(
                    "  mode   {}  {}",
                    p.mode.name(),
                    term.dim(
                        "(Shift+Tab cycles default → acceptEdits → plan; defaultMode in /settings)"
                    )
                );
                let list = |rules: &[permissions::Rule]| match rules.len() {
                    0 => term.dim("none"),
                    _ => rules
                        .iter()
                        .map(|r| r.to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                };
                eprintln!("  allow  {}", list(&p.allow));
                eprintln!("  deny   {}", list(&p.deny));
                eprintln!(
                    "{}",
                    term.dim("  rules: \"permissions\": {\"allow\": [...], \"deny\": [...]} in settings.json; project answers in ~/.axio/agent/permissions.json")
                );
            }
            ("/settings", _) => {
                interactive::settings(&mut agent, &mut term, &home, &mut models);
                // Status line changes apply at once.
                if let Ok(c) = settings::Settings::load(&home, project.as_deref()) {
                    status_line = c.status_line;
                }
            }
            ("/rewind", _) => {
                if let Some(text) = interactive::rewind(&mut agent, &mut term) {
                    editor.prefill(&text);
                }
            }
            ("/history", _) => {
                if let Some(text) = interactive::history(&mut term, &editor.history.clone()) {
                    editor.prefill(&text);
                }
            }
            ("/context", _) => {
                for l in context_lines(&agent, &library, &cwd, term.color) {
                    eprintln!("  {l}");
                }
            }
            ("/init", extra) => prompt = context::init_prompt(&settings::project_root(&cwd), extra),
            ("/status", _) => {
                for l in status_lines(
                    &agent,
                    &profile,
                    project.as_deref(),
                    &term,
                    &servers.servers,
                    &mcp_failed,
                ) {
                    eprintln!("  {l}");
                }
            }
            ("/effort", level) => eprintln!("{}", term.dim(&set_effort(&mut agent, level))),
            ("/model", m) => {
                agent.model = Model::parse(m);
                eprintln!("{}", term.dim(&format!("model: {}", agent.model)));
            }
            ("/session", _) => match &agent.session {
                Some(s) => eprintln!("{}", s.path.display()),
                None => eprintln!("not saved"),
            },
            ("/help", _) => eprintln!("{}", help(&library)),
            ("/profile", _) => eprintln!(
                "{} · modules: {} · plugins: {}",
                profile.name,
                match agent.modules.names().join(", ") {
                    n if n.is_empty() => "none".to_string(),
                    n => n,
                },
                profile
                    .plugins
                    .as_ref()
                    .map_or("all".to_string(), |p| p.join(", "))
            ),
            _ => {
                let text = match skills::command(&library, input) {
                    Some(Ok(expanded)) => expanded,
                    Some(Err(e)) => {
                        eprintln!("axio: {e}");
                        continue;
                    }
                    None => input.to_string(),
                };
                term.begin_turn();
                let notes = shell_notes
                    .drain(..)
                    .map(|text| message::Block::Text { text });
                match agent.prompt_with(&text, notes.collect(), &mut term) {
                    Ok(()) => {}
                    Err(e) if e == agent::ABORTED => {
                        term.event(Event::Notice("stopped"));
                    }
                    Err(e) => {
                        term.event(Event::Notice(""));
                        let e = term::clean(&e);
                        eprintln!("{}", term.paint("\x1b[31m", &format!("axio: {e}")));
                    }
                }
                let line = turn_line(
                    &term,
                    &agent,
                    &panels::shown(&status_line.after_turn, &panels::AFTER_TURN),
                );
                if !line.is_empty() {
                    eprintln!("{}", term.dim(&line));
                }
                let left = term.take_queued();
                if !left.is_empty() {
                    prompt = left.join("\n");
                    println!();
                    println!("{}{prompt}", editor::PROMPT);
                }
            }
        }
    }
    agent.end("prompt_input_exit", &mut term);
    background::stop_all();
    eprintln!(
        "{}",
        term.farewell(agent.session.as_ref().map(|s| s.path.as_path()))
    );
    Ok(ExitCode::SUCCESS)
}

/// `axio app`: opens the desktop app, which is a Mac app so far. `run`
/// starts a program and says whether it succeeded.
fn open_app(os: &str, run: impl FnOnce(&str, &[&str]) -> bool) -> Result<(), String> {
    if os != "macos" {
        return Err("the desktop app is in development and runs on macOS only so far".into());
    }
    if run("open", &["-b", "me.umbra.axio"]) {
        return Ok(());
    }
    Err("the desktop app is not installed. It is in development and has no download yet: https://axio.sh/products/agent#app".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dev_builds_tag_the_header() {
        assert_eq!(program_title(None), "axio");
        assert_eq!(program_title(Some("")), "axio");
        assert_eq!(program_title(Some("0.13.2-dev.4+ff5c632")), "axio dev");
        assert_eq!(program_title(Some("0.13.1-pr.175+ff5c632")), "axio dev");
    }

    #[test]
    fn version_line_distinguishes_release_main_and_pr_builds() {
        let built = "2026-12-11T04:05:06Z";
        assert_eq!(version_line("0.13.1", None), "axio 0.13.1");
        assert_eq!(
            version_line("0.13.1", Some(("0.13.2-dev.4+ff5c632", "main", built))),
            "axio 0.13.2-dev.4+ff5c632 (main, built 2026-12-11T04:05:06Z)"
        );
        assert_eq!(
            version_line("0.13.1", Some(("0.13.1-pr.175+ff5c632", "#175", built))),
            "axio 0.13.1-pr.175+ff5c632 (#175, built 2026-12-11T04:05:06Z)"
        );
    }

    #[test]
    fn app_opens_the_desktop_app_by_its_identifier() {
        let mut seen = Vec::new();
        let opened = open_app("macos", |program, args| {
            seen.push((program.to_string(), args.join(" ")));
            true
        });
        assert_eq!(opened, Ok(()));
        assert_eq!(seen, [("open".to_string(), "-b me.umbra.axio".to_string())]);
        // Not installed: `open` fails, and the message says where it stands.
        let missing = open_app("macos", |_, _| false).unwrap_err();
        assert!(
            missing.contains("not installed") && missing.contains("https://axio.sh"),
            "{missing}"
        );
        // Anywhere else nothing is run.
        let mut ran = false;
        let other = open_app("linux", |_, _| {
            ran = true;
            true
        })
        .unwrap_err();
        assert!(!ran && other.contains("macOS"), "{other}");
    }

    #[test]
    fn status_counts_one_turn_in_the_singular() {
        let tmp = std::env::temp_dir();
        let a = Agent::new(
            Model::parse("anthropic/claude-opus-5-5"),
            tmp.clone(),
            String::new(),
        );
        let profile = profile::load(&tmp, "standard").unwrap();
        let mut term = ui::Term::new(&tmp, false, false);
        term.turns = 1;
        let lines = status_lines(&a, &profile, None, &term, &[], &[]);
        let run = lines.iter().find(|l| l.starts_with("this run")).unwrap();
        assert!(run.contains("1 turn ·"), "{run}");
        term.turns = 2;
        let lines = status_lines(&a, &profile, None, &term, &[], &[]);
        assert!(lines.iter().any(|l| l.contains("2 turns ·")));
    }

    #[test]
    fn status_lines_show_only_the_chosen_items() {
        let tmp = std::env::temp_dir();
        let mut a = Agent::new(
            Model::parse("anthropic/claude-opus-5-5"),
            tmp.clone(),
            String::new(),
        );
        a.set_permissions(permissions::Permissions::default());
        assert_eq!(footer(&a, &["model", "cost"]), "claude-opus-5-5 · $0.00");
        a.set_mode(permissions::Mode::Plan);
        assert_eq!(
            footer(&a, &["model"]),
            "plan mode (shift+tab) · claude-opus-5-5",
            "the mode shows whenever it is not the default"
        );
        a.set_mode(permissions::Mode::Default);
        assert_eq!(footer(&a, &[]), "", "no items, no line");
        let term = ui::Term::new(&tmp, false, false);
        let line = turn_line(&term, &a, &["output", "time"]);
        assert!(
            line.starts_with("0 out · ") && line.ends_with('s'),
            "{line}"
        );
        assert!(!line.contains("context"));
        assert_eq!(
            turn_line(&term, &a, &["speed", "first"]),
            "",
            "nothing measured yet"
        );
    }

    #[test]
    fn status_shows_the_latest_sign_in_problem_only_for_chatgpt() {
        let tmp = std::env::temp_dir();
        let profile = profile::load(&tmp, "standard").unwrap();
        let term = ui::Term::new(&tmp, false, false);
        let a = Agent::new(
            Model::parse("chatgpt/gpt-6-luna"),
            tmp.clone(),
            String::new(),
        );
        let log = private::logs().unwrap().join("auth.log");
        let _ = std::fs::remove_file(&log);
        let entry = r#"{"time":"2026-12-11T06:24:09Z","version":"0.13.1","launch":"tui","what":"refresh","status":400,"error":"invalid_grant"}"#;
        std::fs::write(&log, entry).unwrap();
        let lines = status_lines(&a, &profile, None, &term, &[], &[]);
        let sign_in = lines.iter().find(|l| l.starts_with("sign-in")).unwrap();
        assert!(
            sign_in.contains(
                "last ChatGPT sign-in problem: 2026-12-11T06:24:09Z refresh 400 invalid_grant"
            ),
            "{sign_in}"
        );
        let legacy = serde_json::json!({
            "time": "2026-12-11T06:24:09Z",
            "what": "refresh",
            "status": 400,
            "error": "fixture-access fixture-refresh fixture-id Authorization: Bearer fixture-bearer",
            "error_description": "fixture-description"
        });
        std::fs::write(&log, legacy.to_string()).unwrap();
        let legacy_lines = status_lines(&a, &profile, None, &term, &[], &[]);
        std::fs::write(&log, entry).unwrap();
        // Other models never show it, and without a log nothing is added.
        let other = Agent::new(
            Model::parse("anthropic/claude-opus-5-5"),
            tmp.clone(),
            String::new(),
        );
        assert!(
            status_lines(&other, &profile, None, &term, &[], &[])
                .iter()
                .all(|l| !l.starts_with("sign-in"))
        );
        let _ = std::fs::remove_file(&log);
        assert!(
            status_lines(&a, &profile, None, &term, &[], &[])
                .iter()
                .all(|l| !l.starts_with("sign-in")),
            "no log, no line"
        );
        let sign_in = legacy_lines
            .iter()
            .find(|l| l.starts_with("sign-in"))
            .unwrap();
        assert!(!sign_in.contains("fixture-"));
        assert!(!sign_in.contains("Authorization: Bearer"));
        assert!(sign_in.ends_with("refresh 400 other"));
    }

    #[test]
    fn the_cost_label_suits_the_model_before_any_call() {
        let at = |spec: &str| {
            let a = Agent::new(Model::parse(spec), std::env::temp_dir(), String::new());
            cost_label(&a)
        };
        assert_eq!(at("anthropic/claude-opus-5-5"), "$0.00");
        assert_eq!(at("chatgpt/gpt-6-luna"), "ChatGPT plan");
        // OpenRouter says what each reply cost, so its spend is known.
        assert_eq!(at("openrouter/x/y"), "$0.00");
        assert_eq!(at("openai/gpt-x"), "no price list");
        // Subscription models have no per-token price to list.
        assert_eq!(at("ollama-cloud/gemma4:31b"), "no price list");
        assert_eq!(at("opencode-go/kimi-k3"), "no price list");
    }

    #[test]
    fn the_help_names_each_builtin_providers_key() {
        assert!(USAGE.contains("openrouter/<vendor>/<id>"));
        for key in [
            "OLLAMA_CLOUD_API_KEY",
            "OPENCODE_GO_API_KEY",
            "OPENCODE_API_KEY",
        ] {
            assert!(USAGE.contains(key), "the help does not name {key}");
        }
        // A local Ollama's key is not Ollama Cloud's.
        assert!(!USAGE.contains("OLLAMA_API_KEY"));
    }

    #[test]
    fn fast_mode_toggles_only_on_models_that_have_it() {
        let mut a = Agent::new(
            Model::parse("anthropic/claude-opus-5-5"),
            std::env::temp_dir(),
            String::new(),
        );
        assert_eq!(model_line(&a), "claude-opus-5-5");
        assert!(toggle_fast(&mut a).contains("$8 / $40"));
        assert!(a.fast);
        assert_eq!(model_line(&a), "claude-opus-5-5 fast");
        assert_eq!(toggle_fast(&mut a), "fast mode off for this session");
        assert!(!a.fast);
        a.model = Model::parse("anthropic/claude-opus-4-8");
        assert!(toggle_fast(&mut a).ends_with("(research preview)"));
        a.model = Model::parse("anthropic/claude-sonnet-5-5");
        assert!(toggle_fast(&mut a).contains("not available"));
        assert_eq!(
            model_line(&a),
            "claude-sonnet-5-5",
            "no label where it has no effect"
        );
    }

    #[test]
    fn ultra_toggles_only_on_models_that_list_it() {
        provider::learn(
            "chatgpt/gpt-ultra-main",
            provider::Info {
                efforts: vec!["low".into(), "high".into(), "ultra".into()],
                notes: vec!["quick".into(), "deep".into(), "the most reasoning".into()],
                ..Default::default()
            },
        );
        let mut a = Agent::new(
            Model::parse("chatgpt/gpt-ultra-main"),
            std::env::temp_dir(),
            String::new(),
        );
        a.effort = Some("high".into());
        assert_eq!(model_line(&a), "gpt-ultra-main high");
        assert_eq!(
            toggle_ultra(&mut a),
            "ultra on for this session: the most reasoning"
        );
        assert!(a.ultra);
        assert_eq!(
            model_line(&a),
            "gpt-ultra-main ultra",
            "it replaces the level"
        );
        assert_eq!(toggle_ultra(&mut a), "ultra off for this session");
        assert_eq!(model_line(&a), "gpt-ultra-main high");
        // Ultra asked for as an effort level turns the switch on instead.
        assert!(set_effort(&mut a, "ultra").contains("ultra on"));
        assert!(a.ultra);
        assert_eq!(a.effort.as_deref(), Some("high"), "the level is kept");
        a.model = Model::parse("anthropic/claude-opus-5-5");
        assert!(toggle_ultra(&mut a).contains("has no ultra"));
        assert!(!a.ultra);
        assert_eq!(model_line(&a), "claude-opus-5-5 high");
    }

    #[test]
    fn a_leading_bang_runs_the_rest_in_the_shell() {
        assert_eq!(shell_command("!ls -la"), Some("ls -la"));
        assert_eq!(shell_command("!  git status "), Some("git status"));
        assert_eq!(shell_command("!"), None, "nothing to run");
        assert_eq!(shell_command("!   "), None);
        assert_eq!(shell_command("why does !x fail"), None);
    }
}
