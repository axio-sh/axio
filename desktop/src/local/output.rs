use super::*;
use std::{
    ffi::CStr,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) fn offline(exe: &str) -> Option<Command> {
    let path = config(exe)?;
    #[cfg(windows)]
    if !path.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    let mut command = Command::new(&path);
    command
        .current_dir(path.parent()?)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for name in [
        "SystemRoot",
        "WINDIR",
        "XDG_RUNTIME_DIR",
        "LANG",
        "LC_CTYPE",
    ] {
        if let Some(v) = std::env::var_os(name) {
            command.env(name, v);
        }
    }
    #[cfg(windows)]
    crate::work::default_interrupt(&mut command);
    Some(command)
}
struct Run(Child);
impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Run {
    fn feed(mut cmd: Command, input: Vec<u8>) -> Option<Self> {
        let mut run = Self(cmd.spawn().ok()?);
        let mut stdin = run.0.stdin.take()?;
        thread::Builder::new()
            .name("voice-input".into())
            .spawn(move || {
                let _ = stdin.write_all(&input);
            })
            .ok()?;
        Some(run)
    }
    fn read(&mut self, limit: usize) -> Option<Receiver<Vec<u8>>> {
        let out = self.0.stdout.take()?;
        let (tx, rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("voice-output".into())
            .spawn(move || {
                let mut bytes = vec![];
                if out.take(limit as u64 + 1).read_to_end(&mut bytes).is_ok()
                    && bytes.len() <= limit
                {
                    let _ = tx.send(bytes);
                }
            })
            .ok()?;
        Some(rx)
    }
}
pub(super) fn render(phrase: &str) -> Option<Vec<u8>> {
    synthesize(phrase, false)
}

pub(super) fn sample(phrase: &str) -> Option<Vec<u8>> {
    synthesize(phrase, true)
}

fn synthesize(phrase: &str, sample: bool) -> Option<Vec<u8>> {
    let mut cmd = offline("AXIO_ESPEAK_NG")?;
    if sample {
        // Clear articulation for short synthetic commands. Keep the user's
        // reply playback rate independent of the test voice.
        cmd.args(["-s", "145"]);
    }
    cmd.args(["--stdout", "--stdin"]).stdout(Stdio::piped());
    capture(
        cmd,
        phrase.as_bytes().to_vec(),
        2_000_000,
        Duration::from_secs(5),
        &AtomicBool::new(false),
    )
}

pub(super) fn capture(
    cmd: Command,
    input: Vec<u8>,
    limit: usize,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Option<Vec<u8>> {
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let mut run = Run::feed(cmd, input)?;
    let start = Instant::now();
    let rx = run.read(limit)?;
    let mut bytes = None;
    while start.elapsed() < timeout && !cancelled.load(Ordering::Relaxed) {
        if bytes.is_none() {
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(out) => bytes = Some(out),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
        if let Some(status) = run.0.try_wait().ok()? {
            return bytes.filter(|_| status.success());
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}
struct Player {
    child: Run,
    started: Instant,
}
// One bounded buffer per process. The reader can finish after its request
// was cancelled without publishing into a replacement conversation.
#[derive(Default)]
struct Progress {
    bytes: Vec<u8>,
    shown: usize,
    eof: bool,
    failed: bool,
}
const END: &str = "[end of text]";

// The CLI prints its own prompt and end marker. A reasoning model may also
// emit a leading private block. Suppress it before publishing *any* preview,
// including when the pipe splits a delimiter across reads.
fn visible_answer(text: &str, complete: bool) -> Result<&str, ()> {
    const BLOCKS: [(&str, &str); 4] = [
        ("<think>", "</think>"),
        ("<thinking>", "</thinking>"),
        ("<analysis>", "</analysis>"),
        ("<reasoning>", "</reasoning>"),
    ];
    let text = text.trim_start();
    let mut visible = text.strip_prefix("> ").unwrap_or(text).trim_start();
    while let Some((open, close)) = BLOCKS.iter().find(|(open, _)| visible.starts_with(open)) {
        let Some((notes, rest)) = visible[open.len()..].split_once(close) else {
            return if complete { Err(()) } else { Ok("") };
        };
        if BLOCKS
            .iter()
            .any(|(a, b)| notes.contains(a) || notes.contains(b))
        {
            return Err(());
        }
        visible = rest.trim_start();
    }
    if BLOCKS
        .iter()
        .any(|(a, b)| visible.contains(a) || visible.contains(b))
    {
        return Err(());
    }
    if let Some((answer, tail)) = visible.split_once(END) {
        if !tail.trim().is_empty() {
            return Err(());
        }
        visible = answer;
    } else if !complete && let Some(i) = visible.rfind(['<', '[']) {
        let suffix = &visible[i..];
        if END.starts_with(suffix)
            || BLOCKS
                .iter()
                .any(|(a, b)| a.starts_with(suffix) || b.starts_with(suffix))
        {
            visible = &visible[..i];
        }
    }
    Ok(visible.trim_end())
}

impl Progress {
    fn push(&mut self, data: &[u8]) -> bool {
        if self.bytes.len() + data.len() >= 16_384 || data.contains(&0) {
            self.failed = true;
            return false;
        }
        self.bytes.extend_from_slice(data);
        true
    }

    fn poll(&mut self, exit: Option<bool>, dst: &mut [u8]) -> i32 {
        if self.failed || exit == Some(false) {
            return -1;
        }
        let complete = self.eof && exit == Some(true);
        let text = match std::str::from_utf8(&self.bytes) {
            Ok(text) => text,
            Err(e) if !self.eof && e.error_len().is_none() => {
                // A pipe read can split a multi-byte character.
                std::str::from_utf8(&self.bytes[..e.valid_up_to()]).unwrap()
            }
            Err(_) => return -1,
        };
        let Ok(answer) = visible_answer(text, complete) else {
            return -1;
        };
        if answer.is_empty() || answer == ">" {
            return if complete { -1 } else { 0 };
        }
        if answer.len() >= dst.len() {
            return -1;
        }
        if self.shown == answer.len() && !complete {
            return 0;
        }
        self.shown = answer.len();
        dst[..answer.len()].copy_from_slice(answer.as_bytes());
        dst[answer.len()] = 0;
        if complete { 2 } else { 1 }
    }
}
struct Generation {
    child: Run,
    progress: Arc<Mutex<Progress>>,
}
impl Generation {
    fn start(mut child: Run) -> Option<Self> {
        let mut stdout = child.0.stdout.take()?;
        let progress = Arc::new(Mutex::new(Progress::default()));
        let shared = progress.clone();
        thread::Builder::new()
            .name("local-answer".into())
            .spawn(move || {
                let mut buf = [0; 1024];
                loop {
                    let chunk = stdout.read(&mut buf);
                    let Ok(mut out) = shared.lock() else { break };
                    match chunk {
                        Ok(0) => {
                            out.eof = true;
                            break;
                        }
                        Ok(n) => {
                            if !out.push(&buf[..n]) {
                                break;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => {
                            out.failed = true;
                            break;
                        }
                    }
                }
            })
            .ok()?;
        Some(Self { child, progress })
    }
    fn poll(&mut self, bytes: &mut [u8]) -> i32 {
        let Ok(status) = self.child.0.try_wait() else {
            return -1;
        };
        self.progress.lock().map_or(-1, |mut progress| {
            progress.poll(status.map(|s| s.success()), bytes)
        })
    }
}

struct Request {
    id: u64,
    output: Option<Generation>,
}
thread_local! {
    static PLAYER:RefCell<Option<Player>>=const{RefCell::new(None)};
    static REPLY:RefCell<Option<Request>>=const{RefCell::new(None)};
}
pub fn silence() {
    PLAYER.set(None);
}
pub fn speak(words: &CStr) -> bool {
    silence();
    let Some(mut cmd) = offline("AXIO_ESPEAK_NG") else {
        return false;
    };
    cmd.arg("--stdin");
    let Some(child) = Run::feed(cmd, words.to_bytes().to_vec()) else {
        return false;
    };
    PLAYER.set(Some(Player {
        child,
        started: Instant::now(),
    }));
    true
}
pub fn speaking() -> bool {
    PLAYER.with_borrow_mut(|p| {
        if let Some(player) = p
            && player.started.elapsed() < Duration::from_secs(90)
            && matches!(player.child.0.try_wait(), Ok(None))
        {
            return true;
        }
        *p = None;
        false
    })
}

pub(super) fn prompt_line(history: &[u8], question: &str) -> Option<String> {
    let pairs: Vec<(String, String)> = serde_json::from_slice(history).ok()?;
    let turn = serde_json::json!({"previous_user_assistant_pairs":pairs,"question":question});
    Some(format!(
        "You are in a voice conversation. Answer the latest question directly in one or two short sentences. Use the previous turns only as context. You have no tools. {turn}\n"
    ))
}
fn launch(history: &[u8], question: &CStr) -> Option<Generation> {
    let mut cmd = offline("AXIO_LLAMA_COMPLETION")?;
    let model = config("AXIO_LOCAL_GGUF")?;
    cmd.args(["--offline", "--model"])
        .arg(model)
        .args([
            "--conversation",
            "--single-turn",
            "--simple-io",
            "--no-escape",
            "--no-display-prompt",
            "--color",
            "off",
            "--no-warmup",
            "--threads",
            "4",
            "--predict",
            "768",
            "--temp",
            "0.7",
            "--repeat-penalty",
            "1.1",
        ])
        .stdout(Stdio::piped());
    let run = Run::feed(
        cmd,
        prompt_line(history, question.to_str().ok()?)?.into_bytes(),
    )?;
    Generation::start(run)
}
pub fn reply(id: u64, history: &[u8], question: &CStr) {
    REPLY.set(None);
    REPLY.set(Some(Request {
        id,
        output: launch(history, question),
    }));
}
pub fn cancel(id: u64) {
    REPLY.with_borrow_mut(|r| {
        if r.as_ref().is_some_and(|r| r.id == id) {
            *r = None;
        }
    });
}
pub fn reply_poll(id: u64, bytes: &mut [u8]) -> i32 {
    REPLY.with_borrow_mut(|r| {
        let Some(request) = r.as_mut().filter(|v| v.id == id) else {
            return -1;
        };
        let code = request.output.as_mut().map_or(-2, |run| {
            let status = run.poll(bytes);
            // A token limit also closes stdout with a zero exit code. Only
            // the CLI's explicit turn terminator authorises speech and recall.
            if status == 2
                && !run
                    .progress
                    .lock()
                    .is_ok_and(|p| p.bytes.trim_ascii_end().ends_with(END.as_bytes()))
            {
                return -3;
            }
            status
        });
        if !matches!(code, 0 | 1) {
            *r = None;
        }
        code
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_publishes_complete_characters_and_only_finishes_on_successful_exit() {
        let mut out = Progress::default();
        let mut buf = [0; 256];
        assert!(out.push(b"> "));
        assert_eq!(out.poll(None, &mut buf), 0);
        assert!(out.push(b"A lighthouse \xf0\x9f"));
        assert_eq!(out.poll(None, &mut buf), 1);
        assert_eq!(CStr::from_bytes_until_nul(&buf).unwrap(), c"A lighthouse");
        assert_eq!(out.poll(None, &mut buf), 0);
        assert!(out.push(b"\x8c\x8a"));
        assert_eq!(out.poll(None, &mut buf), 1);
        assert_eq!(
            CStr::from_bytes_until_nul(&buf).unwrap().to_str().unwrap(),
            "A lighthouse 🌊"
        );
        assert_eq!(out.poll(Some(true), &mut buf), 0);
        out.eof = true;
        assert_eq!(out.poll(Some(true), &mut buf), 2);
    }

    #[test]
    fn local_cli_framing_and_thoughts_never_reach_any_partial_or_final() {
        let mut out = Progress::default();
        let mut buf = [0; 256];
        let input = b"\n> <think>unspoken notes</think>\n\nTopaz Island. [end of text]\n\n";
        for byte in input {
            assert!(out.push(&[*byte]));
            match out.poll(None, &mut buf) {
                0 => {}
                1 => assert!(
                    b"Topaz Island."
                        .starts_with(CStr::from_bytes_until_nul(&buf).unwrap().to_bytes())
                ),
                other => panic!("unexpected status {other}"),
            }
        }
        out.eof = true;
        assert_eq!(out.poll(Some(true), &mut buf), 2);
        assert_eq!(CStr::from_bytes_until_nul(&buf).unwrap(), c"Topaz Island.");
    }

    #[test]
    fn unfinished_or_malformed_thoughts_fail_closed() {
        for bad in [
            "<think>no answer",
            "<think>outer<think>nested</think>secret",
            "</think>no opening",
            "<analysis>unspoken</analysis>",
            "> [end of text]",
        ] {
            let mut out = Progress::default();
            out.push(bad.as_bytes());
            out.eof = true;
            assert_eq!(out.poll(Some(true), &mut [0; 256]), -1);
        }
    }

    #[test]
    fn a_broken_or_oversized_reply_never_completes() {
        for bad in [
            b"ok\xff".as_slice(),
            b"ok\0hidden",
            b"ok\xf0",
            &vec![b'x'; 16384],
        ] {
            let mut progress = Progress::default();
            progress.push(bad);
            progress.eof = true;
            assert_eq!(progress.poll(Some(true), &mut [0; 17000]), -1);
        }
        let mut progress = Progress::default();
        progress.push(b"early words");
        progress.eof = true;
        assert_eq!(progress.poll(None, &mut [0; 64]), 1);
        assert_eq!(progress.poll(Some(false), &mut [0; 64]), -1);
    }

    #[cfg(unix)]
    #[test]
    fn token_limit_exit_cannot_be_spoken_or_remembered_as_a_completed_turn() {
        let child = Run(Command::new("/bin/sh")
            .env_clear()
            .args(["-c", "printf '> partial sentence'"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap());
        REPLY.set(Some(Request {
            id: 781,
            output: Generation::start(child),
        }));
        let mut bytes = [0; 100];
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let result = reply_poll(781, &mut bytes);
            if !matches!(result, 0 | 1) {
                assert_eq!(result, -3);
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(reply_poll(781, &mut bytes), -1);
    }
    #[cfg(unix)]
    #[test]
    fn a_real_pipe_delivers_progress_before_child_exit() {
        let mut child = Run(Command::new("/bin/sh")
            .env_clear()
            .args(["-c", r#"while read -r line; do printf '%s' "$line"; done"#])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap());
        let mut input = child.0.stdin.take().unwrap();
        let mut generation = Generation::start(child).unwrap();
        let mut bytes = [0; 128];
        let mut next = || {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let state = generation.poll(&mut bytes);
                if state != 0 {
                    return (
                        state,
                        CStr::from_bytes_until_nul(&bytes)
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .to_owned(),
                    );
                }
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
        };
        writeln!(input, "Topaz").unwrap();
        assert_eq!(next(), (1, "Topaz".to_string()));
        writeln!(input, "🌊").unwrap();
        assert_eq!(next(), (1, "Topaz🌊".to_string()));
        drop(input);
        assert_eq!(next(), (2, "Topaz🌊".to_string()));
    }
}
