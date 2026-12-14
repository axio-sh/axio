//! The interactive session: `axio` with no arguments in a terminal.
//!
//! The transcript is inline and scrollback-first, with the prompt editor
//! below it, drawn by `axio-term`. Each prompt runs as a turn on the
//! worker thread with the same engine, tools, approval rules and session
//! records as `axio ask`. Where `ask` refuses a call because no one can
//! answer, the session asks: the approval shows the command, or the diff
//! of the change, and is answered with keys after a 300 ms guard. Keys
//! mean what [`Control`] says: Esc stops a command and the turn goes on,
//! Ctrl+C stops the turn, Ctrl+D or Ctrl+C twice exits and Ctrl+Z
//! suspends.
//!
//! Three threads share the work. This one owns the terminal and draws.
//! An input thread reads standard input, so a lone Esc can time out on
//! every platform. The worker thread runs turns and blocks on approvals.
//! Input and updates arrive on one channel.
//!
//! Every request carries the built-in prompt and the instruction files
//! found at start, and each turn continues the conversation before it.
//! `/compact`, with an optional note on what to keep, replaces older
//! entries with a summary between turns; the log keeps every record. A
//! draft sent while Axio works waits as a follow-up and is sent when the
//! turn ends, since a turn cannot take steering yet.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use axio_core::permission::Rules;
use axio_core::{History, Stop};
use axio_runtime::files::Files;
use axio_runtime::instructions::Instructions;
use axio_runtime::session::Store;
use axio_runtime::shell::{Environment, Shell};
use axio_runtime::{Config, Runtime};
use axio_term::{
    BlockId, Capabilities, Colour, Command, Control, Cursor, Decoder, Drawn, Event, Inline,
    KeyCode, Modifiers, Notice, Outcome, Size, Span, Style, Terminal, Transcript, Work,
};

use crate::provider::{self, Provider};
use crate::{context, report, stdio};

mod wording;
mod worker;

use wording::Shade;
use worker::{Answer, Approval, Job, Running, Tools, Uncompacted, Update, Worker};

const NO_MODEL: &str = "No model is configured. Set AXIO_MODEL and put an API key in \
                        OPENAI_API_KEY, then start Axio again. Ctrl+D exits.";
const DUMB: &str = "The interactive session needs a terminal that can redraw, and TERM=dumb \
                    cannot. Use axio ask instead.";
const COMPACT: &str = "/compact";
const BUSY: &str = "Compaction waits for the turn to end. Send /compact again when it has.";
/// How often the loop wakes without input, to notice a resize, a resume
/// and the end of the exit warning.
const TICK: Duration = Duration::from_millis(250);
/// How long the exit warning shows; Ctrl+C again within it exits.
const WARNING: Duration = Duration::from_secs(2);
/// How long exit waits for the worker to stop its commands and close the
/// session before restoring the terminal anyway.
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

const BOLD: Style = Style::PLAIN.bold();
const DIM: Style = Style::PLAIN.dim();
const ADDED: Style = Style::PLAIN.fg(Colour::Green);
const REMOVED: Style = Style::PLAIN.fg(Colour::Red);
const CHOSEN: Style = Style::PLAIN.reverse();

/// What the interface thread waits for.
enum Message {
    Input(Vec<u8>),
    InputClosed,
    Worker(Update),
}

/// The provider and tools before the first prompt starts the worker.
struct Model {
    provider: Provider,
    store: Store,
    files: Files,
    found: Instructions,
}

enum Backend {
    /// No model is configured.
    None,
    Ready(Box<Model>),
    Started {
        jobs: Sender<Job>,
        thread: JoinHandle<()>,
    },
    /// The worker could not start or has stopped.
    Broken(String),
}

/// An approval waiting for the user.
struct Pending {
    title: String,
    rows: Vec<(String, Shade)>,
    reply: Sender<Answer>,
    /// Whether `Yes, once` is highlighted rather than `No`.
    yes: bool,
    /// Whether the whole diff went to the transcript, as it did not fit.
    printed: bool,
}

pub(crate) fn main() -> u8 {
    let caps = Capabilities::from_env(|name| std::env::var_os(name), false);
    if caps.plain {
        return report(2, DUMB);
    }
    // Nothing is read or created until a model is set up. The provider is
    // chosen as `axio ask` chooses it, without a flag.
    let backend = match provider::choose(None) {
        Ok(provider) => {
            let store = match Store::locate() {
                Ok(store) => store,
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    return report(2, &format!("{error}."));
                }
                Err(error) => {
                    return report(
                        1,
                        &format!("Could not find a folder for sessions: {error}."),
                    );
                }
            };
            let files = match std::env::current_dir().and_then(Files::new) {
                Ok(files) => files,
                Err(_) => return report(1, "Could not open the working directory."),
            };
            let found = context::load(files.root());
            Backend::Ready(Box::new(Model {
                provider,
                store,
                files,
                found,
            }))
        }
        Err(message) if message == provider::NO_MODEL => Backend::None,
        Err(message) => return report(2, &message),
    };
    let terminal = match Terminal::enter() {
        Ok(terminal) => terminal,
        Err(error) => return report(1, &format!("Could not set up the terminal: {error}.")),
    };
    let size = window(&terminal);
    let (sender, messages) = mpsc::channel();
    let mut session = Session {
        terminal,
        inline: Inline::new(size, caps),
        transcript: Transcript::new(),
        control: Control::new(),
        decoder: Decoder::new(),
        waiting_since: None,
        messages,
        sender,
        backend,
        running: Arc::default(),
        turn: None,
        text: None,
        rows: HashMap::new(),
        compacting: None,
        approval: None,
        queued: Vec::new(),
        warned: None,
        closing: false,
        closed: None,
    };
    let result = session.run();
    let Session {
        terminal, closed, ..
    } = session;
    let restored = terminal.restore();
    let mut code = 0;
    if let Err(error) = result.and(restored) {
        code = report(1, &format!("The terminal failed: {error}."));
    }
    if let Some((lingering, failure)) = closed {
        if lingering {
            stdio::diagnostic("Some commands were still stopping when Axio exited.");
        }
        if let Some(failure) = failure {
            code = report(1, &failure);
        }
    }
    code
}

struct Session {
    terminal: Terminal,
    inline: Inline,
    transcript: Transcript,
    control: Control,
    decoder: Decoder,
    /// When the decoder started waiting for the rest of a sequence.
    waiting_since: Option<Instant>,
    messages: Receiver<Message>,
    sender: Sender<Message>,
    backend: Backend,
    running: Arc<Running>,
    /// Stops the running turn.
    turn: Option<axio_core::Cancel>,
    /// The assistant text being streamed.
    text: Option<BlockId>,
    /// The rows of running calls, by the worker's key.
    rows: HashMap<u64, BlockId>,
    /// The row of the compaction under way.
    compacting: Option<BlockId>,
    approval: Option<Pending>,
    /// Drafts sent while Axio worked, to send when the turn ends.
    queued: Vec<String>,
    /// When Ctrl+C last warned that a second press exits.
    warned: Option<Instant>,
    closing: bool,
    /// What the worker reported when it stopped.
    closed: Option<(bool, Option<String>)>,
}

impl Session {
    /// Runs the session until it exits, then closes it, even after a
    /// terminal error, so the session log is committed either way.
    fn run(&mut self) -> io::Result<()> {
        let result = self.serve();
        let closed = self.close();
        result.and(closed)
    }

    fn serve(&mut self) -> io::Result<()> {
        let input = self.sender.clone();
        thread::Builder::new()
            .name("axio-input".into())
            .spawn(move || read_input(&input))?;
        match &self.backend {
            Backend::None => {
                self.transcript.notice(Notice::Info, NO_MODEL);
            }
            Backend::Ready(model) => {
                if let Some(loaded) = context::loaded(&model.found) {
                    self.transcript.notice(Notice::Info, &loaded);
                }
                for warning in context::warnings(&model.found) {
                    self.transcript.notice(Notice::Failure, &warning);
                }
            }
            _ => {}
        }
        let mut events = Vec::new();
        let mut commands = Vec::new();
        loop {
            self.draw()?;
            let timeout = match (self.decoder.wait_for(), self.waiting_since) {
                (Some(wait), Some(since)) => (since + wait)
                    .saturating_duration_since(Instant::now())
                    .min(TICK),
                _ => TICK,
            };
            let mut next = match self.messages.recv_timeout(timeout) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let mut exit = false;
            while let Some(message) = next {
                match message {
                    Message::Input(bytes) => {
                        self.decoder.push(&bytes, &mut events);
                        self.waiting_since = self.decoder.wait_for().map(|_| Instant::now());
                    }
                    Message::InputClosed => exit = true,
                    Message::Worker(update) => self.update(update),
                }
                next = self.messages.try_recv().ok();
            }
            if let (Some(wait), Some(since)) = (self.decoder.wait_for(), self.waiting_since)
                && since.elapsed() >= wait
            {
                self.decoder.timeout(&mut events);
                self.waiting_since = self.decoder.wait_for().map(|_| Instant::now());
            }
            if self.terminal.resumed() {
                self.inline.leave();
            }
            let size = window(&self.terminal);
            self.inline.resize(size);

            let now = Instant::now();
            for event in events.drain(..) {
                match event {
                    Event::Reply(reply) => self.terminal.reply(reply)?,
                    Event::Resize(size) => self.inline.resize(size),
                    event => self.control.event(event, now, &mut commands),
                }
            }
            // Ctrl+C on an approval declines and stops the turn: the
            // stop, not the decline, is the answer.
            let stopping = commands.contains(&Command::StopTurn);
            for command in commands.drain(..) {
                exit |= self.command(command, stopping)?;
            }
            if exit {
                return Ok(());
            }
        }
        Ok(())
    }

    fn command(&mut self, command: Command, stopping: bool) -> io::Result<bool> {
        match command {
            Command::Submit(text) => self.submit(text),
            Command::Steer(text) | Command::Queue(text) if compaction(&text).is_some() => {
                self.control.editor_mut().set_text(&text);
                self.transcript.notice(Notice::Info, BUSY);
            }
            Command::Steer(text) | Command::Queue(text) => self.queued.push(text),
            Command::StopTool => self.running.stop(),
            Command::StopTurn => {
                if let Some(turn) = &self.turn {
                    turn.request();
                }
                self.running.stop();
            }
            Command::Decline => self.answer((!stopping).then_some(Answer::No)),
            Command::Answer(key) => {
                let plain = key.mods.without(Modifiers::SHIFT).is_empty();
                let yes = self.approval.as_ref().is_some_and(|pending| pending.yes);
                match key.code {
                    KeyCode::Char('y' | 'Y') if plain => self.answer(Some(Answer::Yes)),
                    KeyCode::Char('n' | 'N') if plain => self.answer(Some(Answer::No)),
                    KeyCode::Enter if plain => {
                        self.answer(Some(if yes { Answer::Yes } else { Answer::No }));
                    }
                    KeyCode::Left | KeyCode::Right | KeyCode::Up | KeyCode::Down | KeyCode::Tab => {
                        if let Some(pending) = &mut self.approval {
                            pending.yes = !pending.yes;
                        }
                    }
                    _ => {}
                }
            }
            Command::Warn => self.warned = Some(Instant::now()),
            Command::Exit => return Ok(true),
            Command::Recall => {
                if let Some(text) = self.queued.pop() {
                    self.control.editor_mut().set_text(&text);
                }
            }
            Command::Suspend => {
                self.inline.leave();
                let mut out = io::stdout().lock();
                while !self.inline.flush(&mut out)? {}
                out.flush()?;
                self.terminal.suspend()?;
            }
            Command::Redraw | Command::ClosePicker | Command::PickerKey(_) => {}
        }
        Ok(false)
    }

    /// Answers the open approval; `None` withdraws it as the turn stops.
    fn answer(&mut self, answer: Option<Answer>) {
        if let Some(pending) = self.approval.take()
            && let Some(answer) = answer
        {
            let _ = pending.reply.send(answer);
        }
        self.control.close();
    }

    /// Starts a turn for a prompt, or a compaction for `/compact`, or
    /// keeps the draft and says why not.
    fn submit(&mut self, text: String) {
        if text.trim().is_empty() {
            self.control.editor_mut().set_text(&text);
            return;
        }
        if text.len() > crate::MAX_PROMPT {
            self.control.editor_mut().set_text(&text);
            self.transcript.notice(
                Notice::Failure,
                "A prompt holds at most 65,536 bytes. Shorten it, then send it again.",
            );
            return;
        }
        let note = compaction(&text).map(str::to_owned);
        if note.is_some() && matches!(self.backend, Backend::Ready(_)) {
            self.transcript
                .notice(Notice::Info, "Nothing to compact yet.");
            return;
        }
        let backend = std::mem::replace(&mut self.backend, Backend::None);
        let started = match backend {
            Backend::Ready(model) => self.start(*model),
            Backend::Started { jobs, thread } => Ok((jobs, thread)),
            Backend::None => Err(NO_MODEL.to_owned()),
            Backend::Broken(problem) => Err(problem),
        };
        let (jobs, thread) = match started {
            Ok(started) => started,
            Err(problem) => {
                self.control.editor_mut().set_text(&text);
                self.transcript.notice(
                    if problem == NO_MODEL {
                        Notice::Info
                    } else {
                        Notice::Failure
                    },
                    &problem,
                );
                self.backend = if problem == NO_MODEL {
                    Backend::None
                } else {
                    Backend::Broken(problem)
                };
                return;
            }
        };
        let (turn, cancel) = axio_core::turn();
        let job = match &note {
            Some(note) => Job::Compact {
                note: note.clone(),
                turn,
            },
            None => Job::Prompt {
                prompt: text.clone(),
                turn,
            },
        };
        if jobs.send(job).is_err() {
            self.control.editor_mut().set_text(&text);
            let problem = "The session stopped. Exit and start Axio again.".to_owned();
            self.transcript.notice(Notice::Failure, &problem);
            self.backend = Backend::Broken(problem);
            return;
        }
        self.backend = Backend::Started { jobs, thread };
        if note.is_some() {
            self.compacting = Some(self.transcript.output("Compacting the conversation"));
        } else {
            self.transcript.prompt(&text);
        }
        self.turn = Some(cancel);
        self.control.set_work(Work::Responding);
    }

    /// Opens the session log and starts the worker, at the first prompt.
    fn start(&mut self, model: Model) -> Result<(Sender<Job>, JoinHandle<()>), String> {
        let Model {
            provider,
            store,
            files,
            found,
        } = model;
        let workspace = files.root().to_string_lossy().into_owned();
        let mut session = store
            .create(&workspace)
            .map_err(|error| format!("Could not start a session: {error}."))?;
        let listing = context::listing(&found);
        if !listing.is_empty() {
            session
                .instructions(&listing)
                .map_err(|error| format!("Could not record the session: {error}."))?;
        }
        let provider = provider.session(session.id());
        let runtime = Runtime::start(Config::default())
            .map_err(|_| "Could not start the I/O thread.".to_owned())?;
        let (jobs, receiver) = mpsc::channel();
        let worker = Worker {
            provider,
            session,
            runtime,
            tools: Tools {
                rules: Rules::new(Vec::new()),
                shell: Shell::new(files.root(), Environment::inherit(&[])),
                files,
                running: Arc::clone(&self.running),
                out: self.sender.clone(),
                next: 0,
            },
            instructions: context::instructions(&found),
            history: History::new(),
        };
        let thread = thread::Builder::new()
            .name("axio-turns".into())
            .spawn(move || worker.run(receiver))
            .map_err(|_| "Could not start the session's worker.".to_owned())?;
        Ok((jobs, thread))
    }

    fn update(&mut self, update: Update) {
        match update {
            Update::Text(delta) => {
                let id = *self.text.get_or_insert_with(|| self.transcript.text());
                self.transcript.append(id, &delta);
            }
            Update::TextEnd => {
                if let Some(id) = self.text.take() {
                    self.transcript.finish(id, Outcome::Done);
                }
            }
            Update::Started { key, title } => {
                let id = self.transcript.output(&title);
                self.rows.insert(key, id);
                self.control.set_work(Work::Tool);
            }
            Update::Finished {
                key,
                title,
                failed,
                body,
            } => {
                let id = match self.rows.remove(&key) {
                    Some(id) => {
                        self.transcript.set_title(id, &title);
                        id
                    }
                    None => self.transcript.output(&title),
                };
                if !body.is_empty() {
                    self.transcript.append(id, &body);
                }
                let outcome = if failed {
                    Outcome::Failed
                } else {
                    Outcome::Done
                };
                self.transcript.finish(id, outcome);
                if self.control.work() == Work::Tool {
                    self.control.set_work(Work::Responding);
                }
            }
            Update::Approval(approval) => self.open(approval),
            Update::Compacted(result) => {
                let id = self
                    .compacting
                    .take()
                    .unwrap_or_else(|| self.transcript.output(""));
                let (title, outcome) = match result {
                    Ok(title) => (title, Outcome::Done),
                    Err(Uncompacted::Nothing) => ("Nothing to compact yet.".into(), Outcome::Done),
                    Err(Uncompacted::Stopped) => {
                        ("Did not compact the conversation".into(), Outcome::Failed)
                    }
                };
                self.transcript.set_title(id, &title);
                self.transcript.finish(id, outcome);
            }
            Update::Ended { outcome, failure } => self.ended(outcome, failure),
            Update::Closed { lingering, failure } => {
                self.backend = Backend::Broken("The session has closed.".into());
                self.closed = Some((lingering, failure));
            }
        }
    }

    fn open(&mut self, approval: Approval) {
        let Approval { title, rows, reply } = approval;
        // A diff that does not fit beside the editor goes to the
        // transcript whole, so all of it can be read before answering.
        let room = self.half().saturating_sub(5);
        let printed = rows.len() > room;
        if printed {
            let id = self.transcript.output(&format!("Proposed: {title}"));
            let text: Vec<&str> = rows.iter().map(|(row, _)| row.as_str()).collect();
            self.transcript.append(id, &text.join("\n"));
            self.transcript.finish(id, Outcome::Done);
        }
        self.approval = Some(Pending {
            title,
            rows,
            reply,
            yes: true,
            printed,
        });
        self.control.open_prompt(Instant::now());
    }

    fn ended(&mut self, outcome: Result<(), Stop>, failure: Option<String>) {
        if let Some(id) = self.text.take() {
            self.transcript.finish(id, Outcome::Done);
        }
        for (_, id) in self.rows.drain() {
            self.transcript.finish(id, Outcome::Done);
        }
        if let Some(id) = self.compacting.take() {
            self.transcript.finish(id, Outcome::Failed);
        }
        if self.approval.take().is_some() {
            self.control.close();
        }
        self.turn = None;
        self.control.set_work(Work::Idle);
        if outcome == Err(Stop::Cancelled) {
            self.transcript.notice(Notice::Info, "Stopped.");
        }
        if let Some(failure) = &failure {
            self.transcript.notice(Notice::Failure, failure);
        }
        if self.queued.is_empty() || self.closing {
            return;
        }
        let queued = std::mem::take(&mut self.queued);
        if outcome.is_ok() {
            self.submit(queued.join("\n\n"));
        } else {
            // A stopped turn sends nothing more: the drafts come back.
            let mut text = queued.join("\n");
            let draft = self.control.editor().text();
            if !draft.is_empty() {
                text = format!("{text}\n{draft}");
            }
            self.control.editor_mut().set_text(&text);
        }
    }

    /// Half the window, which the live region keeps to.
    fn half(&self) -> usize {
        usize::from(self.inline.size().rows / 2).max(1)
    }

    /// Stops the turn, lets the worker stop its commands and close the
    /// session, and leaves the transcript in scrollback.
    fn close(&mut self) -> io::Result<()> {
        self.closing = true;
        if let Some(turn) = self.turn.take() {
            turn.request();
        }
        self.running.stop();
        self.answer(None);
        if let Backend::Started { jobs, thread } =
            std::mem::replace(&mut self.backend, Backend::None)
        {
            drop(jobs);
            let deadline = Instant::now() + CLOSE_LIMIT;
            while self.closed.is_none() {
                self.draw()?;
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                match self.messages.recv_timeout(left.min(TICK)) {
                    Ok(Message::Worker(update)) => self.update(update),
                    Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            if self.closed.is_some() {
                let _ = thread.join();
            }
        }
        self.inline.set_footer(&[]);
        self.inline.set_cursor(None);
        self.queued.clear();
        self.draw_frame()?;
        self.inline.leave();
        let mut out = io::stdout().lock();
        while !self.inline.flush(&mut out)? {}
        out.flush()
    }

    /// Lays out the footer, then draws.
    fn draw(&mut self) -> io::Result<()> {
        let size = self.inline.size();
        let cols = usize::from(size.cols);
        let half = self.half();
        let mut above: Vec<Vec<(String, Style)>> = Vec::new();
        for text in &self.queued {
            let first = text.lines().next().unwrap_or("");
            above.push(vec![("queued  ".into(), DIM), (first.into(), Style::PLAIN)]);
        }
        if let Some(pending) = &self.approval {
            let guarded = self.control.guarded();
            let fixed = 3 + usize::from(guarded) + 1;
            let room = half.saturating_sub(above.len() + fixed);
            above.push(vec![(pending.title.clone(), BOLD)]);
            let shown = if pending.rows.len() > room {
                room.saturating_sub(1)
            } else {
                pending.rows.len()
            };
            for (row, shade) in &pending.rows[..shown] {
                let (row, style) = match shade {
                    Shade::Added => (row.clone(), ADDED),
                    Shade::Removed => (row.clone(), REMOVED),
                    Shade::Context => (row.clone(), Style::PLAIN),
                    Shade::Note => (row.clone(), DIM),
                    Shade::Path => (wording::shorten(row, cols), DIM),
                };
                above.push(vec![(row, style)]);
            }
            let hidden = pending.rows.len() - shown;
            if hidden > 0 {
                let note = if pending.printed {
                    format!("… {hidden} more lines, shown in full above")
                } else {
                    format!("… {hidden} more lines")
                };
                above.push(vec![(note, DIM)]);
            }
            let (yes, no) = if pending.yes {
                (CHOSEN, Style::PLAIN)
            } else {
                (Style::PLAIN, CHOSEN)
            };
            above.push(vec![
                ("Yes, once".into(), yes),
                ("   ".into(), Style::PLAIN),
                ("No".into(), no),
            ]);
            if guarded {
                above.push(vec![(
                    "Keys typed as this opened went to the draft.".into(),
                    DIM,
                )]);
            }
            above.push(vec![(
                "y yes · n no · arrows and Enter choose · Esc declines".into(),
                DIM,
            )]);
        } else {
            match self.control.work() {
                Work::Idle => {}
                Work::Responding => above.push(vec![("Working · Esc stops".into(), DIM)]),
                Work::Tool => above.push(vec![(
                    "Esc stops the command · Ctrl+C stops the turn".into(),
                    DIM,
                )]),
            }
        }
        if self.warned.is_some_and(|warned| warned.elapsed() < WARNING) {
            above.push(vec![("Press Ctrl+C again to exit".into(), DIM)]);
        }

        let editor_rows = half.saturating_sub(above.len()).max(1);
        let view = self.control.editor_mut().view(cols, editor_rows);
        let mut footer: Vec<Vec<Span>> = above
            .iter()
            .map(|row| {
                row.iter()
                    .map(|(text, style)| Span::new(text, *style))
                    .collect()
            })
            .collect();
        let offset = footer.len();
        footer.extend(view.rows());
        let rows: Vec<&[Span]> = footer.iter().map(Vec::as_slice).collect();
        self.inline.set_footer(&rows);
        let cursor = view.cursor();
        self.inline.set_cursor(Some(Cursor {
            row: offset + cursor.row,
            column: cursor.column,
        }));
        self.draw_frame()
    }

    fn draw_frame(&mut self) -> io::Result<()> {
        let mut out = io::stdout().lock();
        while self.inline.draw(&mut self.transcript, &mut out)? == Drawn::Pending {}
        out.flush()
    }
}

/// The note of a `/compact` command, empty when there is none, or `None`
/// for any other text.
fn compaction(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix(COMPACT)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// Reads standard input until it ends, passing every byte on.
fn read_input(sender: &Sender<Message>) {
    let mut stdin = io::stdin();
    let mut buffer = [0; 8192];
    loop {
        match stdin.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if sender
                    .send(Message::Input(buffer[..count].to_vec()))
                    .is_err()
                {
                    return;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = sender.send(Message::InputClosed);
}

fn window(terminal: &Terminal) -> Size {
    match terminal.size() {
        Ok(size) if size.cols > 0 && size.rows > 0 => size,
        _ => Size { cols: 80, rows: 24 },
    }
}
