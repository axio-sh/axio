//! `axio ask`: one task without a terminal. It never prompts. Calls that
//! the approval rules allow run; calls that need approval are refused,
//! and reported to the model and the user. The opt-in Desktop pipe can
//! answer a single request at a time for selected tools.

use std::cell::{RefCell, RefMut};
use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::path::Path;
use std::time::{Duration, Instant};

use axio_core::permission::{Action, Decision, Rule, Rules, Syntax, Target, Verdict};
use axio_core::{Batch, Event, History, Item, Measure, Prompt, Status, Stop, StopToken, Turn};
use axio_runtime::background::{self, Processes};
use axio_runtime::files::{self, Files, Snapshot};
use axio_runtime::outputs::{self, Outputs};
use axio_runtime::places::Places;
use axio_runtime::provider::Retry;
use axio_runtime::session::{CommandChanges, Store, Writer};
use axio_runtime::settings::{self, Entry, Layer};
use axio_runtime::shell::{self, Shell};
use axio_runtime::usage::{self, Spent, Totals};
use axio_runtime::{Cancel, Config, Runtime};
use axio_term::Sanitizer;
use serde_json::{Value, json};

use crate::compaction::{Automatic, Context, Hooks, Progress};
use crate::interactive::wording::{self, Call};
use crate::provider::{self, Provider};
use crate::reasoning::{self, View};
use crate::session::{self, Choice, Found};
use crate::{context, report, stdio};

mod desktop;
pub(crate) mod json;

const SYNTAX: Syntax = if cfg!(windows) {
    Syntax::Cmd
} else {
    Syntax::Posix
};

/// How long the result line, and events held back once the turn stopped,
/// may take to write.
const FINISH_LIMIT: Duration = Duration::from_secs(1);
/// How long commands may take to stop once the run is over.
pub(crate) const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

struct Options {
    desktop_review: bool,
    strict: bool,
    help: bool,
    json: bool,
    /// The model and rules the flags set: the highest settings layer.
    flags: Vec<Entry>,
    session: Choice,
    prompt: Option<String>,
}

fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Options, String> {
    let unsupported = || {
        crate::launcher::hint(
            "Unsupported arguments for axio ask. Run axio ask --help for its options.",
        )
        .into_owned()
    };
    let mut options = Options {
        desktop_review: false,
        strict: false,
        help: false,
        json: false,
        flags: Vec::new(),
        session: Choice::New,
        prompt: None,
    };
    let mut flags = true;
    while let Some(arg) = args.next() {
        let Some(arg) = arg.to_str() else {
            return Err("Expected UTF-8 arguments.".into());
        };
        if flags && arg == "--" {
            flags = false;
            continue;
        }
        if flags && arg.starts_with('-') && arg.len() > 1 {
            let (flag, mut inline) = match arg.split_once('=') {
                Some((flag, value)) => (flag, Some(value.to_owned())),
                None => (arg, None),
            };
            if flag == "--continue" && inline.is_some() {
                return Err(unsupported());
            }
            let value = || match inline.take() {
                Some(value) => Ok(value),
                None => match args.next().map(OsString::into_string) {
                    Some(Ok(value)) => Ok(value),
                    Some(Err(_)) => Err("Expected UTF-8 arguments.".to_string()),
                    None => Err(format!("{flag} needs a session id.")),
                },
            };
            if session::flag(&mut options.session, flag, value)? {
                continue;
            }
            let decision = match flag {
                "--help" | "-h" if inline.is_none() => {
                    options.help = true;
                    return Ok(options);
                }
                "--strict" if inline.is_none() => {
                    options.strict = true;
                    continue;
                }
                "--desktop-review" if inline.is_none() => {
                    options.desktop_review = true;
                    continue;
                }
                "--json" if inline.is_none() => {
                    options.json = true;
                    continue;
                }
                "--model" => None,
                "--max-steps" => {
                    let value = match inline {
                        Some(value) => value,
                        None => match args.next().map(OsString::into_string) {
                            Some(Ok(value)) => value,
                            Some(Err(_)) => return Err("Expected UTF-8 arguments.".into()),
                            None => {
                                return Err(
                                    "--max-steps needs a number of requests, such as 100.".into()
                                );
                            }
                        },
                    };
                    let steps = settings::steps(&value)
                        .map_err(|problem| format!("Invalid --max-steps: {problem}."))?;
                    options.flags.push(Entry::max_steps(steps, Layer::Flag));
                    continue;
                }
                "--reasoning" => {
                    let value = match inline {
                        Some(value) => value,
                        None => match args.next().map(OsString::into_string) {
                            Some(Ok(value)) => value,
                            Some(Err(_)) => return Err("Expected UTF-8 arguments.".into()),
                            None => return Err("--reasoning needs a level, such as high.".into()),
                        },
                    };
                    // The value is not repeated, in case it was meant as the
                    // prompt.
                    let level = reasoning::parse(&value).ok_or_else(|| {
                        format!(
                            "Invalid --reasoning: a level is one of {}.",
                            reasoning::choices()
                        )
                    })?;
                    options.flags.push(Entry::reasoning(level, Layer::Flag));
                    continue;
                }
                "--allow" => Some(Decision::Allow),
                "--ask" => Some(Decision::Ask),
                "--deny" => Some(Decision::Deny),
                _ => return Err(unsupported()),
            };
            let value = match inline {
                Some(value) => value,
                None => match args.next().map(OsString::into_string) {
                    Some(Ok(value)) => value,
                    Some(Err(_)) => return Err("Expected UTF-8 arguments.".into()),
                    None if decision.is_none() => return Err(format!("{flag} needs a model id.")),
                    None => return Err(format!("{flag} needs a rule, such as edit_file.")),
                },
            };
            let Some(decision) = decision else {
                options.flags.push(Entry::model(&value, Layer::Flag));
                continue;
            };
            settings::rule(decision, &value)
                .map_err(|problem| format!("Invalid {flag} rule: {problem}."))?;
            options
                .flags
                .push(Entry::rule(decision, &value, Layer::Flag));
            continue;
        }
        if options.prompt.is_some() {
            return Err("Expected one prompt. Quote a prompt that has spaces.".into());
        }
        options.prompt = Some(arg.to_owned());
    }
    Ok(options)
}

fn check_prompt(prompt: String) -> Result<String, (u8, &'static str)> {
    if prompt.len() > crate::MAX_PROMPT {
        return Err((2, "Prompt exceeds 65536 bytes."));
    }
    if prompt.trim().is_empty() {
        return Err((2, "Expected a non-empty prompt."));
    }
    Ok(prompt)
}

/// Rejects the turn before it starts. An interruption that came first wins.
pub(crate) fn abandon(turn: Turn, code: u8, message: &str) -> u8 {
    if turn.reject() == Stop::Cancelled {
        report(130, "Interrupted.")
    } else {
        report(code, message)
    }
}

pub(crate) fn main(args: impl Iterator<Item = OsString>, print_mode: bool) -> u8 {
    let options = match parse(args) {
        Ok(options) if options.help => return crate::print_help(crate::help::ASK),
        Ok(options) => options,
        Err(message) => return report(2, &message),
    };
    if options.desktop_review
        && (!print_mode
            || !options.json
            || !options.strict
            || options.prompt.is_some()
            || io::stdin().is_terminal()
            || io::stdout().is_terminal())
    {
        return report(
            2,
            "Desktop review requires --print --json --strict and piped input and output.",
        );
    }
    let places = match Places::from_env() {
        Ok(places) => places,
        Err(error) => return report(2, &format!("{error}.")),
    };
    let mut files = match std::env::current_dir().and_then(Files::new) {
        Ok(files) => files,
        Err(_) => return report(1, "Could not open the working directory."),
    };
    // Settings may name the model, so they are read first. A headless run
    // never asks about trust: an untrusted folder's settings are listed
    // and not applied. Nothing is created until a model is set up.
    let loaded = crate::settings::load(files.root(), &places, options.flags);
    let trusted = loaded.trusted();
    let mut notices = loaded.notices.clone();
    notices.extend(loaded.untrusted());
    for notice in &notices {
        stdio::diagnostic(notice);
    }
    let applied = loaded.settings(trusted);
    let provider = match provider::choose(&applied) {
        Ok(provider) => provider,
        Err(message) => return report(2, &message),
    };
    if let Some(notice) = View::of(&provider).notice() {
        stdio::diagnostic(&notice);
    }
    let store = match Store::locate() {
        Ok(store) => store,
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
            return report(2, &format!("{error}."));
        }
        Err(error) => {
            return report(1, &format!("Could not use a folder for sessions: {error}."));
        }
    };
    let workspace = files.root().to_string_lossy().into_owned();
    let found = match session::find(&store, options.session, &workspace) {
        Ok(Found::NoLatest) => {
            return report(
                2,
                "No session to continue in this folder. Start one without --continue.",
            );
        }
        Ok(Found::Elsewhere(elsewhere)) => return report(2, &elsewhere.refusal()),
        Ok(found) => found,
        Err(message) => return report(2, &message),
    };
    let turn = match crate::start_turn() {
        Ok(turn) => turn,
        Err(code) => return code,
    };
    let token = turn.stop_token();
    let prompt = match options.prompt {
        Some(prompt) => check_prompt(prompt),
        // A headless run never waits for someone to type.
        None if io::stdin().is_terminal() => {
            Err((2, "Expected a prompt as an argument or on stdin."))
        }
        None if options.desktop_review => desktop::prompt(&token),
        None if print_mode => crate::read_print_prompt(stdio::input(&token)),
        None => crate::read_prompt(stdio::input(&token)),
    };
    let mut prompt = match prompt {
        Ok(prompt) => prompt,
        Err((code, message)) => return abandon(turn, code, message),
    };
    let runtime = match Runtime::start(Config::default()) {
        Ok(runtime) => runtime,
        Err(_) => return abandon(turn, 1, "Could not start the I/O thread."),
    };
    let shell = Shell::new(files.root(), provider::environment(&applied));
    let (store, mut session, mut branch, spent, environment, resumed) = match found {
        Found::Existing { store, id } => match session::open(&store, &id, Some(&workspace)) {
            Ok(session::Opened {
                writer: Ok(writer),
                branch,
                spent,
                environment,
                ..
            }) => (store, writer, branch, spent, environment, true),
            Ok(session::Opened {
                writer: Err(reason),
                ..
            }) => {
                return abandon(
                    turn,
                    1,
                    &format!(
                        "{reason} {} ask cannot continue it.",
                        crate::launcher::name()
                    ),
                );
            }
            Err(message) => return abandon(turn, 1, &message),
        },
        Found::New(id) => {
            // Gathered once, as the session starts, and recorded with it.
            let environment = context::environment(
                files.root(),
                trusted,
                true,
                &runtime,
                &provider,
                shell.interpreter(),
            );
            match store.create_with_environment(id.as_deref(), &workspace, &environment) {
                Ok(session) => (
                    store,
                    session,
                    context::initial_branch(&provider),
                    Totals::default(),
                    Some(environment),
                    false,
                ),
                Err(error) => {
                    return abandon(turn, 1, &format!("Could not start a session: {error}."));
                }
            }
        }
        Found::NoLatest | Found::Elsewhere(_) => unreachable!("reported before the prompt"),
    };
    let outputs = store.outputs(&session);
    files.restore(&branch.seen);
    shell.processes().follow(branch.background);
    for (call_id, name, _) in session::uncertain(&branch) {
        stdio::diagnostic(&format!(
            "{name} ({call_id}) may have partly run when the session last stopped; it was not \
             run again."
        ));
    }
    let resume_summary = resumed.then(|| files::summarize_resume(&branch.changes));
    if let Some(summary) = &resume_summary
        && let Some(outside) = session::resume_lines(files.root(), summary).outside
    {
        stdio::diagnostic(&outside);
    }
    let limits = applied.limits();
    let found = context::load(files.root(), &places, limits);
    for warning in context::warnings(&found, limits) {
        stdio::diagnostic(&warning);
    }
    // Written after `turn.started`.
    let mut listed = Vec::new();
    if let Some(summary) = &resume_summary
        && !summary.is_empty()
    {
        listed.push(json::resume_files(files.root(), summary));
    }
    if !notices.is_empty() || loaded.found.waiting().next().is_some() {
        listed.push(json::settings(&notices, trusted, loaded.found.waiting()));
    }
    if !found.files.is_empty() || !found.skipped.is_empty() {
        listed.push(json::instructions(&found));
    }
    let listing = context::listing(&found);
    if !listing.is_empty()
        && let Err(error) = session.instructions(&listing)
    {
        return abandon(turn, 1, &format!("Could not record the session: {error}."));
    }
    let draft_bytes = prompt.len();
    let mut latest = branch.reasoning;
    let recorded = reasoning::record(&provider, &mut session, &mut latest).and_then(|()| {
        context::record_prompt(
            &provider,
            &mut session,
            &mut branch,
            &mut prompt,
            draft_bytes,
            &[],
        )
    });
    let seq = match recorded {
        Ok(seq) => seq,
        Err(error) => {
            return abandon(turn, 1, &format!("Could not record the session: {error}."));
        }
    };
    let run = Run {
        threshold: provider.threshold(provider.threshold_setting(&applied)),
        max_steps: applied.max_steps(),
        seq,
        rules: Rules::new(applied.rules()),
        store,
        tools: Tools {
            shell: shell.outputs(outputs.clone()),
            outputs,
        },
        files,
        runtime,
        provider: provider.session(session.id()),
        history: branch.history,
    };
    let instructions = context::instructions(&found, environment.as_deref());
    let output = Output {
        review: options.desktop_review.then_some(0),
        strict: options.strict,
        json: options.json,
        listed,
        spent,
    };
    run.execute(turn, &token, &prompt, &instructions, output, session)
}

struct Run {
    rules: Rules,
    store: Store,
    files: Files,
    tools: Tools,
    runtime: Runtime,
    provider: Provider,
    /// The conversation a continued session holds, with its compactions
    /// applied.
    history: History,
    /// The context use over which the turn compacts first, if any.
    threshold: Option<u64>,
    /// The most requests the turn may send.
    max_steps: u32,
    /// The sequence number of the prompt's record.
    seq: u64,
}

/// The tools besides the file tools.
struct Tools {
    shell: Shell,
    /// The session's saved command output, which `read_output` reads.
    outputs: Outputs,
}

/// How the run reports: as text, or as JSON events starting with `listed`
/// after `turn.started`. `spent` is what the session spent before.
struct Output {
    review: Option<u64>,
    strict: bool,
    json: bool,
    listed: Vec<Value>,
    spent: Totals,
}

/// A call the rules did not let run.
struct Refusal {
    call_id: String,
    tool: String,
    verdict: Verdict,
}

/// A call as the result reports it.
struct Called {
    call_id: String,
    name: String,
    status: Option<Status>,
}

/// Check every attempt. A later success cannot prove it repaired an earlier failure.
fn strict_error(calls: &[Called], lingering: bool) -> Option<String> {
    let incomplete = calls
        .iter()
        .filter(|call| call.status != Some(Status::Done))
        .count();
    if incomplete > 0 {
        return Some(format!(
            "Strict mode: {incomplete} of {} tool {} did not succeed.",
            calls.len(),
            if calls.len() == 1 { "call" } else { "calls" }
        ));
    }
    lingering.then(|| "Strict mode: command cleanup was incomplete.".to_owned())
}

/// What the run reports and records, shared by the event sink and the
/// executor.
struct Host<'t> {
    review: Option<u64>,
    json: bool,
    /// The `settings` and `instructions` events, written after
    /// `turn.started`.
    listed: Vec<Value>,
    out: Out<'t>,
    store: Store,
    session: Writer,
    session_error: Option<String>,
    ended: bool,
    /// The assistant text of the latest request.
    text: String,
    calls: Vec<Called>,
    /// How many of `calls` came before the latest request.
    step_calls: usize,
    /// The ids of a broken reply's items, which the next `step.retrying`
    /// event names.
    discarded: Vec<u32>,
    refusals: Vec<Refusal>,
    /// What the turn's replies used and cost, and the session's with them.
    turn: Totals,
    spent: Totals,
    /// `step.usage` events, written once the reply's items are.
    replies: Vec<Value>,
}

impl Run {
    fn execute(
        mut self,
        turn: Turn,
        token: &StopToken,
        prompt: &str,
        instructions: &str,
        output: Output,
        session: Writer,
    ) -> u8 {
        let json = output.json;
        let host = RefCell::new(Host {
            review: output.review,
            json,
            listed: output.listed,
            out: Out {
                token,
                hold: json,
                held: Vec::new(),
                broken: false,
                last: None,
                terminal: (!json && io::stdout().is_terminal()).then(Sanitizer::new),
                safe: String::new(),
                reply: (!json && !io::stdout().is_terminal()).then(Vec::new),
                written: None,
            },
            store: self.store,
            session,
            session_error: None,
            ended: false,
            text: String::new(),
            calls: Vec::new(),
            step_calls: 0,
            discarded: Vec::new(),
            refusals: Vec::new(),
            turn: Totals::default(),
            spent: output.spent,
            replies: Vec::new(),
        });
        let tools = [
            Files::tools(),
            vec![self.tools.shell.tool(), Processes::tool(), Outputs::tool()],
        ]
        .concat();
        let scope = Cancel::new();
        // A run has no count from a provider yet, so its first request is
        // estimated whole.
        let measure = Measure::estimated(instructions, &tools, self.history.entries(), prompt, 0);
        let mut automatic = Automatic::new(
            self.threshold,
            &self.history,
            &self.runtime,
            measure,
            self.seq,
        );
        let prompt = Prompt {
            instructions,
            history: self.history.entries(),
            text: prompt,
        };
        let name = self.provider.name().to_owned();
        let window = self.provider.window();
        let session = || RefMut::map(host.borrow_mut(), |host| &mut host.session);
        let ended = turn.run_steps(
            prompt,
            &tools,
            self.max_steps,
            |request, stream| {
                let step = request.step;
                automatic.step(
                    request,
                    stream,
                    &mut self.provider,
                    &session,
                    &mut Hooks {
                        progress: &mut |progress| host.borrow_mut().compaction(progress),
                        retry: &mut |retry| {
                            host.borrow_mut().retrying(step, usage::TURN, &name, retry);
                        },
                        summary_retry: &mut |retry| {
                            host.borrow_mut()
                                .retrying(step, usage::COMPACTION, &name, retry);
                        },
                    },
                )?;
                // The reply is complete, so its text can no longer be
                // discarded.
                if host.borrow_mut().out.release().is_err() {
                    return Err(Stop::Output);
                }
                let spent = self.provider.spent(usage::TURN);
                automatic.replied(request.items, spent.as_ref());
                if let Some(spent) = spent {
                    let context = automatic.context(request.items, window);
                    host.borrow_mut().spent(request.step, &spent, &context);
                }
                Ok(())
            },
            |batch| {
                answer(
                    batch,
                    &self.rules,
                    &mut self.files,
                    &self.tools,
                    &self.runtime,
                    &scope,
                    &host,
                )
            },
            |event| host.borrow_mut().event(event),
        );
        // The script has no model, so no context to fill.
        let context =
            (self.provider.model().is_some()).then(|| automatic.context(&ended.items, window));
        let overflow = automatic.failure().map(str::to_owned);
        drop(automatic);
        let mut host = host.into_inner();
        if !host.ended {
            // A turn stopped before it started reports no events.
            host.record(Event::TurnEnded {
                outcome: ended.outcome,
            });
        }
        if let Err(error) = host.session.commit() {
            host.session_error.get_or_insert_with(|| error.to_string());
        }
        // What the last reply streamed before the turn stopped.
        host.out.finish_reply();
        // Commands and everything they started end before the result.
        let lingering = self.runtime.shutdown(SHUTDOWN_GRACE).is_err();

        let (mut code, message) = match ended.outcome {
            Ok(()) => (0, None),
            Err(Stop::Cancelled) => (
                130,
                Some(stopped(Stop::Cancelled, &self.provider, self.max_steps)),
            ),
            Err(Stop::Output) if host.out.broken => (1, None),
            Err(Stop::Output) if host.session_error.is_some() => (1, None),
            Err(Stop::Provider) if overflow.is_some() => (1, overflow),
            Err(stop) => (1, Some(stopped(stop, &self.provider, self.max_steps))),
        };
        let mut error = message.clone();
        if let Some(problem) = &host.session_error {
            let message = format!("Could not record the session: {problem}.");
            stdio::diagnostic(&message);
            error.get_or_insert(message);
            if code == 0 {
                code = 1;
            }
        }
        if lingering {
            stdio::diagnostic("Some commands were still stopping when Axio exited.");
        }
        if output.strict
            && code == 0
            && let Some(problem) = strict_error(&host.calls, lingering)
        {
            code = 1;
            stdio::diagnostic(&problem);
            error = Some(problem);
        }
        if !json && let Some(line) = crate::usage::line(&host.turn, &host.spent, context.as_ref()) {
            stdio::diagnostic(&line);
        }
        if let Some(message) = &message {
            stdio::diagnostic(message);
        }
        if json && !host.out.broken {
            let mut result = host.result(
                ended.outcome,
                ended.steps,
                code,
                error.as_deref(),
                &self.provider,
            );
            result["max_steps"] = self.max_steps.into();
            result["strict"] = output.strict.into();
            result["turn_outcome"] = json::outcome_name(ended.outcome).into();
            result["cleanup"] = if lingering { "lingering" } else { "complete" }.into();
            result["context"] = context.as_ref().map_or(Value::Null, json::context);
            let mut bytes = std::mem::take(&mut host.out.held);
            bytes.extend_from_slice(&json::line(&result));
            match stdio::finish(&bytes, FINISH_LIMIT) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
                    code = code.max(1);
                }
                Err(_) => code = report(code.max(1), "Could not write the result."),
            }
        }
        code
    }
}

/// Why a turn stopped, for the user. `max_steps` is the turn's step limit.
pub(crate) fn stopped(stop: Stop, provider: &Provider, max_steps: u32) -> String {
    match stop {
        Stop::Cancelled => "Interrupted.".into(),
        Stop::Output => "Could not write the response.".into(),
        Stop::Provider => provider
            .failure()
            .unwrap_or_else(|| "Provider failed.".into()),
        Stop::StepLimit => format!(
            "Reached the step limit of {max_steps} requests; the last reply still called tools."
        ),
        Stop::Tool => "A tool could not run.".into(),
        Stop::Input => "Could not read stdin.".into(),
    }
}

/// What the user and the model are told about a call the rules refused.
/// A call that needs approval is refused only where no one can answer.
pub(crate) fn refusal(call_id: &str, tool: &str, verdict: &Verdict) -> (String, String) {
    let reason = &verdict.reason;
    if verdict.decision == Decision::Deny {
        (
            format!("Refused {tool} ({call_id}): {reason}."),
            format!("Refused: {reason}. Do not try the same call again."),
        )
    } else {
        (
            format!("Refused {tool} ({call_id}): {reason}, and a headless run cannot ask."),
            format!(
                "Refused: {reason}, and this run cannot ask the user. Do not try the same \
                 call again; continue without it, or say which approval the task needs."
            ),
        )
    }
}

/// Lines of a failed command's result shown below its row on stderr, as
/// below its row in the interactive session.
const RESULT_TAIL: usize = 5;

/// The executor: checks each call against the rules, refuses what they do
/// not allow and runs the rest. Without `--json`, each call is reported on
/// stderr in the interactive session's words.
fn answer(
    batch: &mut Batch<'_>,
    rules: &Rules,
    files: &mut Files,
    tools: &Tools,
    runtime: &Runtime,
    scope: &Cancel,
    host: &RefCell<Host<'_>>,
) -> Result<(), Stop> {
    for index in 0..batch.calls().len() {
        batch.check()?;
        let call = batch.calls()[index];
        let (call_id, name) = (call.call_id.to_owned(), call.name.to_owned());
        let words = Call::new(&call_id, &name, call.arguments);
        let verdict = match gate(rules, files, &name, call.arguments) {
            Ok(verdict) => verdict,
            // The path is unusable; the tool would fail the same way.
            Err(failure) => {
                host.borrow_mut()
                    .activity(&wording::failed(&words), &failure);
                batch.report(index, Err(failure))?;
                continue;
            }
        };
        let verdict = desktop::review(
            &mut host.borrow_mut(),
            files,
            &name,
            call.arguments,
            &call_id,
            verdict,
        )?;
        batch.check()?;
        if verdict.decision != Decision::Allow {
            let message = host.borrow_mut().refuse(call_id, name, verdict);
            batch.refuse(index, message)?;
            continue;
        }
        let search = [files::FIND, files::SEARCH].contains(&name.as_str());
        if name == shell::NAME || search {
            host.borrow_mut().activity(&wording::running(&words), "");
        }
        if name == shell::NAME {
            let ledger_paths = files.seen_paths();
            let before = Snapshot::capture(files.root(), rules, &ledger_paths, &Cancel::new());
            let started = Instant::now();
            let ran =
                tools
                    .shell
                    .answer_shown(runtime, batch, index, scope, &mut |result, stopped| {
                        let stopped = result.is_err() && stopped;
                        let title =
                            wording::ran(&words, started.elapsed(), result.is_ok(), stopped);
                        let body = match result {
                            Err(text) if !stopped => wording::tail(text, RESULT_TAIL),
                            _ => String::new(),
                        };
                        host.borrow_mut().activity(&title, &body);
                    });
            let after = if batch.check().is_err() {
                Snapshot::capture_ledger_only(&ledger_paths)
            } else {
                Snapshot::capture(files.root(), rules, &ledger_paths, &Cancel::new())
            };
            let diff = before.diff(&after, files.root(), rules);
            if !diff.paths.is_empty() || diff.incomplete {
                let mut host = host.borrow_mut();
                if let Err(error) = host.session.command_changes(&CommandChanges {
                    call_id,
                    paths: diff.paths,
                    incomplete: diff.incomplete,
                }) {
                    host.session_error.get_or_insert_with(|| error.to_string());
                }
            }
            ran?;
        } else if name == background::NAME {
            // Interrupting the turn ends a wait, not the command.
            let cancel = Cancel::new();
            let registration = batch.stop_token().register({
                let cancel = cancel.clone();
                move || cancel.cancel()
            })?;
            let result = tools.shell.processes().call(call.arguments, &cancel);
            drop(registration);
            batch.report(index, result)?;
        } else {
            // Worked out only to word the row, as the interactive session
            // shows an applied change with its counts.
            let preview = match host.borrow().json {
                true => None,
                false => files.preview(&name, call.arguments).and_then(Result::ok),
            };
            // A search stops early when the turn is interrupted.
            let cancel = Cancel::new();
            let registration = batch.stop_token().register({
                let cancel = cancel.clone();
                move || cancel.cancel()
            })?;
            let result = match files.call(&name, call.arguments, &cancel, rules) {
                None if name == outputs::NAME => {
                    let result = tools.outputs.call(call.arguments, &cancel);
                    if result.is_ok() {
                        host.borrow_mut().activity(&wording::done(&words, None), "");
                    }
                    result
                }
                Some(Ok(done)) => {
                    let mut host = host.borrow_mut();
                    if let Some(seen) = &done.seen {
                        host.session.seen(&call_id, seen);
                    }
                    if let Some(applied) = &done.change {
                        let Host { store, session, .. } = &mut *host;
                        if let Err(error) =
                            session::record_file_change(store, session, &call_id, applied)
                        {
                            host.session_error.get_or_insert_with(|| error.to_string());
                        }
                    }
                    let title = match &done.found {
                        Some(found) => wording::searched(&words, found, false),
                        None => wording::done(&words, preview.as_ref()),
                    };
                    host.activity(&title, "");
                    Ok(done.output)
                }
                Some(Err(failure)) => Err(failure.to_string()),
                None => Err(format!("{name} is not a file tool.")),
            };
            drop(registration);
            if let Err(failure) = &result {
                host.borrow_mut()
                    .activity(&wording::failed(&words), failure);
            }
            batch.report(index, tools.shell.processes().noted(result))?;
        }
    }
    Ok(())
}

/// Decides one call. A file call whose path cannot be resolved returns
/// the failure the tool would report.
pub(crate) fn gate(
    rules: &Rules,
    files: &Files,
    name: &str,
    arguments: &str,
) -> Result<Verdict, String> {
    let arguments: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    let text = |key: &str| arguments.get(key).and_then(Value::as_str);
    let verdict = match name {
        shell::NAME => match text("command") {
            Some(line) => rules.check_with(
                name,
                Action::Command {
                    line,
                    syntax: SYNTAX,
                },
                &|folder| inside(files.root(), folder),
            ),
            None => rules.check(name, Action::Other),
        },
        files::READ | files::EDIT | files::WRITE => {
            let Some(path) = text("path") else {
                return Ok(rules.check(name, Action::Other));
            };
            let resolved = files.locate(path).map_err(|failure| failure.to_string())?;
            let absolute = files::rule_path(&resolved);
            let relative = resolved
                .strip_prefix(files.root())
                .ok()
                .map(files::rule_path);
            let target = Target {
                absolute: &absolute,
                relative: relative.as_deref(),
            };
            if name == files::READ {
                rules.check(name, Action::Read(target))
            } else {
                rules.check(name, Action::Change(target))
            }
        }
        // A search reads names, or lines, below one folder or of one file,
        // so rules judge it as a read of that path; no path searches the
        // working directory.
        files::FIND | files::SEARCH => {
            let path = text("path").unwrap_or("");
            let folder = match name {
                files::FIND => files.folder(path),
                _ => files.searched(path),
            }
            .map_err(|failure| failure.to_string())?;
            let absolute = files::rule_path(&folder);
            let relative = folder.strip_prefix(files.root()).ok().map(files::rule_path);
            rules.check(
                name,
                Action::Read(Target {
                    absolute: &absolute,
                    relative: relative.as_deref(),
                }),
            )
        }
        axio_runtime::tasks::NAME => rules.check(name, Action::Tasks),
        outputs::NAME => rules.check(name, Action::SavedOutput),
        // Input can make a command do anything, so it needs approval.
        background::NAME if text("action") == Some("write") => rules.check(name, Action::Other),
        background::NAME => rules.check(name, Action::OwnProcess),
        _ => rules.check(name, Action::Other),
    };
    Ok(verdict)
}

/// The exact rules that would let a shell call run without asking, as
/// [`Rules::exact_rules`] finds them, or `None` for any other call.
pub(crate) fn exact_rules(
    rules: &Rules,
    files: &Files,
    name: &str,
    arguments: &str,
) -> Option<Vec<Rule>> {
    if name != shell::NAME {
        return None;
    }
    let arguments: Value = serde_json::from_str(arguments).ok()?;
    let line = arguments.get("command")?.as_str()?;
    let action = Action::Command {
        line,
        syntax: SYNTAX,
    };
    rules.exact_rules(name, action, &|folder| inside(files.root(), folder))
}

/// Whether a `cd` to `folder` at the start of a command line stays inside
/// `root`, the canonical workspace where every command starts: the folder
/// exists and, through any links, is `root` or inside it. A relative
/// folder that the shell would look for in `CDPATH` first, which commands
/// inherit, does not count. The answer can go stale if the file system
/// changes before the command runs.
fn inside(root: &Path, folder: &str) -> bool {
    let searched = !Path::new(folder).is_absolute()
        && folder != "."
        && !folder.starts_with("./")
        && std::env::var_os("CDPATH").is_some_and(|path| !path.is_empty());
    !searched
        && std::fs::canonicalize(root.join(folder))
            .is_ok_and(|resolved| resolved.is_dir() && resolved.starts_with(root))
}

impl Host<'_> {
    /// Records one reply's usage and cost, and holds its `step.usage`
    /// event until the reply's items are written.
    fn spent(&mut self, step: u32, spent: &Spent, context: &Context) {
        self.session.usage(spent);
        self.turn.add(spent);
        self.spent.add(spent);
        if self.json {
            let mut reply = json::step_usage(step, spent);
            reply["context"] = json::context(context);
            self.replies.push(reply);
        }
    }

    /// Reports an automatic compaction: as events, or as lines on stderr.
    /// Its summary request counts toward the turn and the session.
    fn compaction(&mut self, progress: Progress<'_>) {
        let report = match progress {
            Progress::Started {
                step,
                tokens,
                threshold,
                trigger,
            } => {
                if self.json {
                    let _ = self.replied();
                    let _ = self.out.line(&json!({
                        "type": "compaction.started",
                        "step": step,
                        "automatic": true,
                        "trigger": trigger.name(),
                        "tokens": tokens,
                        "threshold": threshold,
                    }));
                }
                return;
            }
            Progress::Ended(report) => report,
        };
        if let Some(used) = &report.used {
            self.turn.add(used);
            self.spent.add(used);
            if self.json {
                let _ = self.out.line(&json::step_usage(report.step, used));
            }
        }
        if let Some(problem) = &report.unrecorded {
            self.session_error.get_or_insert_with(|| problem.clone());
        }
        if self.json {
            let _ = self.out.line(&json::compaction(report));
            return;
        }
        let (title, body, _) = report.row();
        stdio::diagnostic(&title);
        if !body.is_empty() {
            stdio::diagnostic(&body);
        }
    }

    /// Writes the held `step.usage` events.
    fn replied(&mut self) -> io::Result<()> {
        let mut shown = Ok(());
        for reply in std::mem::take(&mut self.replies) {
            shown = shown.and(self.out.line(&reply));
        }
        shown
    }

    fn record(&mut self, event: Event<'_>) {
        if let Err(error) = self.session.record(event) {
            self.session_error.get_or_insert_with(|| error.to_string());
        }
    }

    fn event(&mut self, event: Event<'_>) -> io::Result<()> {
        self.record(event);
        match event {
            Event::StepStarted { .. } => {
                self.text.clear();
                self.step_calls = self.calls.len();
            }
            // Every item the request's reply started so far is gone, so
            // is all it added.
            Event::ReplyDiscarded { ids } => {
                self.text.clear();
                self.calls.truncate(self.step_calls);
                self.discarded.extend(ids.iter().map(|id| id.get()));
                self.out.discard_reply();
            }
            Event::ItemCompleted { item, .. } => match item {
                Item::Message { text } => self.text.push_str(text),
                Item::ToolCall { call_id, name, .. } => self.calls.push(Called {
                    call_id: call_id.clone(),
                    name: name.clone(),
                    status: None,
                }),
                Item::ToolResult {
                    call_id, status, ..
                } => {
                    if let Some(call) = self
                        .calls
                        .iter_mut()
                        .rev()
                        .find(|call| call.call_id == *call_id)
                    {
                        call.status = Some(*status);
                    }
                }
                _ => {}
            },
            Event::TurnEnded { .. } => self.ended = true,
            _ => {}
        }
        let shown = if self.json {
            // Core completes what a reply left open after it returns; the
            // next event follows the reply.
            let mut shown = match event {
                Event::ItemCompleted { .. } => Ok(()),
                _ => self.replied(),
            };
            if let Some(value) = json::event(event, self.session.id()) {
                shown = shown.and(self.out.line(&value));
            }
            if matches!(event, Event::TurnStarted) {
                for listed in std::mem::take(&mut self.listed) {
                    shown = shown.and_then(|()| self.out.line(&listed));
                }
            }
            shown
        } else {
            match event {
                Event::ItemStarted {
                    item: Item::Message { .. },
                    ..
                } if self.out.last.is_some_and(|last| last != b'\n') => self.out.write(b"\n"),
                Event::ItemDelta {
                    kind: axio_core::Kind::Message,
                    delta,
                    ..
                } => self.out.text(delta),
                Event::ItemCompleted {
                    item: Item::Message { .. },
                    ..
                } => self.out.end_text(),
                _ => Ok(()),
            }
        };
        // A step that cannot be recorded must not go on to run tools.
        if self.session_error.is_some() {
            return Err(io::Error::other("the session could not be recorded"));
        }
        shown
    }

    /// Reports a call's row on stderr without `--json`, with `body`
    /// indented below it. On a terminal, an answer line still open on
    /// stdout ends first, so the row does not run into it.
    fn activity(&mut self, title: &str, body: &str) {
        if self.json {
            return;
        }
        if self.out.terminal.is_some() && self.out.last.is_some_and(|last| last != b'\n') {
            let _ = self.out.write(b"\n");
        }
        let mut text = title.to_owned();
        for line in body.lines() {
            text.push('\n');
            if !line.is_empty() {
                text.push_str("  ");
                text.push_str(line);
            }
        }
        stdio::diagnostic(&text);
    }

    /// Reports that the step's request is sent again after a wait. On a
    /// terminal, the text of a reply that broke off stays above the line,
    /// which says it is discarded.
    fn retrying(&mut self, step: u32, purpose: &str, name: &str, retry: &Retry) {
        let discarded = std::mem::take(&mut self.discarded);
        if self.json {
            let _ = self.replied();
            let _ = self
                .out
                .line(&json::step_retrying(step, purpose, retry, &discarded));
        } else if self.out.terminal.is_some() {
            let _ = self.out.end_text();
            if self.out.last.is_some_and(|last| last != b'\n') {
                let _ = self.out.write(b"\n");
            }
        }
        stdio::diagnostic(&provider::retrying(name, retry, Some(retry.delay), true));
    }

    /// Reports a refusal to the user and returns what the model is told.
    fn refuse(&mut self, call_id: String, tool: String, verdict: Verdict) -> String {
        let reason = &verdict.reason;
        let (user, model) = refusal(&call_id, &tool, &verdict);
        if self.json {
            let _ = self.replied();
            let _ = self.out.line(&json!({
                "type": "tool.refused",
                "call_id": call_id,
                "tool": tool,
                "decision": verdict.decision.as_str(),
                "reason": reason,
            }));
        }
        stdio::diagnostic(&user);
        self.refusals.push(Refusal {
            call_id,
            tool,
            verdict,
        });
        model
    }

    fn result(
        &self,
        outcome: Result<(), Stop>,
        steps: u32,
        code: u8,
        error: Option<&str>,
        provider: &Provider,
    ) -> Value {
        let calls: Vec<Value> = self
            .calls
            .iter()
            .map(|call| {
                let (status, reason) = match call.status {
                    Some(status) => json::status_names(status),
                    None => ("unanswered", None),
                };
                let mut value = json!({
                    "call_id": call.call_id,
                    "name": call.name,
                    "status": status,
                });
                if let Some(reason) = reason {
                    value["reason"] = reason.into();
                }
                value
            })
            .collect();
        let refusals: Vec<Value> = self
            .refusals
            .iter()
            .map(|refusal| {
                json!({
                    "call_id": refusal.call_id,
                    "tool": refusal.tool,
                    "decision": refusal.verdict.decision.as_str(),
                    "reason": refusal.verdict.reason,
                })
            })
            .collect();
        let name = match (outcome, error) {
            (Ok(()), Some(_)) => "failed",
            (outcome, _) => json::outcome_name(outcome),
        };
        json!({
            "type": "result",
            "version": json::VERSION,
            "outcome": name,
            "stop": outcome.err().map(json::stop_name),
            "error": error,
            "exit_code": code,
            "text": self.text,
            "steps": steps,
            "tool_calls": calls,
            "refusals": refusals,
            "session": self.session.id(),
            "provider": provider.name(),
            "model": provider.model(),
            "reasoning": View::of(provider).json(),
            "usage": json::usage(self.turn.usage),
            "cost": json::cost(self.turn.cost()),
            "session_usage": json::usage(self.spent.usage),
            "session_cost": json::cost(self.spent.cost()),
        })
    }
}

/// Standard output for one run. With `hold`, output the stopped turn no
/// longer admits is kept, finishing any line it cut short, and written
/// with the result.
struct Out<'t> {
    token: &'t StopToken,
    hold: bool,
    held: Vec<u8>,
    broken: bool,
    last: Option<u8>,
    /// Set when the answer goes to a terminal, which must not receive the
    /// model's escape sequences and controls. Redirected output keeps the
    /// model's bytes, so `axio ask … > answer.md` saves what it wrote.
    terminal: Option<Sanitizer>,
    /// The safe form of the latest delta, kept for the next.
    safe: String,
    /// Answer text of the reply in progress, held while stdout is not a
    /// terminal until the reply completes, so a reply that breaks off and
    /// is sent again leaves nothing of itself in a saved answer. `None`
    /// when answer text goes out as it arrives.
    reply: Option<Vec<u8>>,
    /// `last` as of the latest byte written out, which discarding a held
    /// reply restores.
    written: Option<u8>,
}

impl Out<'_> {
    fn line(&mut self, value: &Value) -> io::Result<()> {
        self.write(&json::line(value))
    }

    /// Writes answer text, made safe first for a terminal even when a
    /// sequence is split across deltas.
    fn text(&mut self, delta: &str) -> io::Result<()> {
        let Some(sanitizer) = &mut self.terminal else {
            return self.write(delta.as_bytes());
        };
        let mut safe = std::mem::take(&mut self.safe);
        sanitizer.push(delta, &mut safe);
        self.write_safe(safe)
    }

    /// Ends a message's text. On a terminal, a sequence it left open goes
    /// no further and the next message starts afresh.
    fn end_text(&mut self) -> io::Result<()> {
        let Some(sanitizer) = &mut self.terminal else {
            return Ok(());
        };
        let mut safe = std::mem::take(&mut self.safe);
        std::mem::take(sanitizer).finish(&mut safe);
        self.write_safe(safe)
    }

    fn write_safe(&mut self, mut safe: String) -> io::Result<()> {
        let written = self.write(safe.as_bytes());
        safe.clear();
        self.safe = safe;
        written
    }

    /// Writes the held reply out, once the reply is complete.
    fn release(&mut self) -> io::Result<()> {
        let Some(reply) = self.reply.as_mut().filter(|reply| !reply.is_empty()) else {
            return Ok(());
        };
        let bytes = std::mem::take(reply);
        match stdio::output_counted(self.token, &bytes) {
            Ok(()) => {
                self.written = self.last;
                Ok(())
            }
            Err((error, accepted)) => {
                if error.kind() == io::ErrorKind::BrokenPipe {
                    self.broken = true;
                } else if let Some(reply) = &mut self.reply {
                    reply.extend_from_slice(&bytes[accepted..]);
                }
                Err(error)
            }
        }
    }

    /// Drops the held text of a reply that broke off.
    fn discard_reply(&mut self) {
        if let Some(reply) = &mut self.reply {
            reply.clear();
            self.last = self.written;
        }
    }

    /// Writes what is still held once the turn has ended: the text of a
    /// reply the turn stopped in, as it would have streamed.
    fn finish_reply(&mut self) {
        if let Some(reply) = self.reply.take()
            && !reply.is_empty()
            && !self.broken
            && stdio::finish(&reply, FINISH_LIMIT).is_ok()
        {
            self.written = reply.last().copied();
        }
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if let Some(reply) = &mut self.reply {
            reply.extend_from_slice(bytes);
            self.last = bytes.last().copied().or(self.last);
            return Ok(());
        }
        if !self.held.is_empty() {
            self.held.extend_from_slice(bytes);
            return Err(io::Error::other(stdio::Stopped));
        }
        match stdio::output_counted(self.token, bytes) {
            Ok(()) => {
                self.last = bytes.last().copied().or(self.last);
                Ok(())
            }
            Err((error, accepted)) => {
                if error.kind() == io::ErrorKind::BrokenPipe {
                    self.broken = true;
                } else if self.hold && stdio::stopped(&error) {
                    self.held.extend_from_slice(&bytes[accepted..]);
                }
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Called, Status, strict_error};
    #[test]
    fn strict_requires_finished_tools_and_complete_cleanup() {
        let mut call = Called {
            call_id: "example".into(),
            name: "read_file".into(),
            status: Some(Status::Done),
        };
        assert!(strict_error(std::slice::from_ref(&call), false).is_none());
        assert!(strict_error(&[], true).unwrap().contains("cleanup"));
        for status in [
            Some(Status::Running),
            Some(Status::Failed),
            Some(Status::Interrupted),
            None,
        ] {
            call.status = status;
            assert!(strict_error(std::slice::from_ref(&call), false).is_some());
        }
    }
}
