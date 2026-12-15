use super::{Headless, Provider, Reap, WATCHDOG, isolated_command, run_turn};
use crate::read_prompt;
use std::cell::Cell;
use std::fs::File;
use std::io::{self, BufRead, BufReader, PipeReader, PipeWriter, Read, Write};
use std::process::{self, Child, Command, ExitStatus};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

pub(super) mod system;

const INPUT: &[u8] = b"one two\n";
const IDLE: Duration = Duration::from_secs(30);

fn read_prefix(output: &mut impl Read) -> io::Result<Instant> {
    let mut prefix = [0; 7];
    output.read_exact(&mut prefix[..1])?;
    let first = Instant::now();
    output.read_exact(&mut prefix[1..])?;
    if &prefix != b"bytes=7" {
        return Err(io::Error::other("invalid reply prefix"));
    }
    Ok(first)
}

fn valid_reply(code: Option<i32>, suffix: &[u8], stderr: &[u8]) -> bool {
    code == Some(0) && suffix == b" words=2\n" && stderr.is_empty()
}

#[test]
fn prefix_can_span_pipe_reads_without_consuming_the_suffix() {
    let mut output = (&b"byt"[..]).chain(&b"es=7 words=2\n"[..]);
    read_prefix(&mut output).unwrap();
    assert_eq!(io::read_to_string(output).unwrap(), " words=2\n");
    for mut bytes in [b"bytes=".as_slice(), b"bytes=8"] {
        assert!(read_prefix(&mut bytes).is_err());
    }
}

#[test]
fn only_complete_successful_replies_count() {
    let suffix = b" words=2\n";
    assert!(valid_reply(Some(0), suffix, b""));
    for code in [None, Some(1), Some(2), Some(130)] {
        assert!(!valid_reply(code, suffix, b""));
    }
    assert!(!valid_reply(Some(0), b" words=2", b""));
    assert!(!valid_reply(Some(0), suffix, b"unexpected"));
}

/// The help of the setup revision, which still listed `demo`.
fn setup_help() -> String {
    let help = crate::HELP
        .replacen("| axio [--help", "| axio [demo | --help", 1)
        .replacen(
            "  -h, --help ",
            "  demo             Stream counts for one line of stdin offline (temporary)\n  -h, --help ",
            1,
        );
    format!("{help}\n")
}

#[test]
fn setup_help_differs_only_by_demo() {
    let help = setup_help();
    assert_eq!(help.lines().count(), crate::HELP.lines().count() + 1);
    assert_eq!(help.matches("demo").count(), 2);
}

struct Completion {
    status: ExitStatus,
    reaped: Instant,
    #[cfg(windows)]
    ticks: u64,
    #[cfg(unix)]
    peak: u64,
    #[cfg(windows)]
    child: Child,
}

fn trial<T>(
    mut command: Command,
    limit: Duration,
    observe: impl FnOnce(Instant, &Child, PipeWriter, PipeReader, PipeReader) -> T,
) -> io::Result<(T, Completion)> {
    let (stdin, input) = io::pipe()?;
    let (output, stdout) = io::pipe()?;
    let (errors, stderr) = io::pipe()?;
    command.stdin(stdin).stdout(stdout).stderr(stderr);
    let mut guard = Reap(None);
    let (sample, expired) = thread::scope(|scope| {
        let (arm, armed) = mpsc::channel::<&Child>();
        let (done, waited) = mpsc::channel::<()>();
        let watchdog = scope.spawn(move || {
            let Ok(child) = armed.recv() else {
                return false;
            };
            if waited.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout) {
                system::terminate(child);
                return true;
            }
            false
        });
        let start = Instant::now();
        let child = guard.0.insert(command.spawn().unwrap());
        drop(command);
        arm.send(child).unwrap();
        let sample = observe(start, child, input, output, errors);
        assert!(system::exited(child, true));
        drop(done);
        (sample, watchdog.join().unwrap())
    });
    #[cfg(unix)]
    let (status, peak) = system::reap(guard.0.as_mut().unwrap());
    #[cfg(windows)]
    let mut child = guard.0.take().unwrap();
    #[cfg(windows)]
    let status = child.wait().unwrap();
    #[cfg(windows)]
    let ticks = system::counter().unwrap();
    let reaped = Instant::now();
    #[cfg(unix)]
    {
        // wait4 has consumed the exit status. Never signal that PID again.
        guard.0 = None;
    }
    if expired {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "fixture deadline"));
    }
    let completion = Completion {
        status,
        reaped,
        #[cfg(windows)]
        ticks,
        #[cfg(unix)]
        peak,
        #[cfg(windows)]
        child,
    };
    Ok((sample, completion))
}

fn launch(exe: &std::ffi::OsStr, flag: &str, expected: &[u8]) -> u128 {
    let mut command = Command::new(exe);
    command.arg(flag);
    let (elapsed, end) = trial(command, WATCHDOG, |start, _, input, mut out, err| {
        drop(input);
        let mut first = [0];
        out.read_exact(&mut first).unwrap();
        let elapsed = start.elapsed().as_nanos();
        assert_eq!(first[0], expected[0]);
        assert_eq!(io::read_to_string(out).unwrap().as_bytes(), &expected[1..]);
        assert!(io::read_to_string(err).unwrap().is_empty());
        elapsed
    })
    .unwrap();
    assert!(end.status.success());
    elapsed
}

/// One `axio ask` run on the scripted provider, prompted on stdin, in a
/// fresh folder so no run sees another's sessions.
fn ask(name: &str, exe: &std::ffi::OsStr, samples: &mut File) {
    let headless = Headless::new();
    let mut command = Command::new(exe);
    command.arg("ask");
    headless.apply(&mut command);
    let (times, end) = trial(
        command,
        WATCHDOG,
        |start, child, mut input, mut out, err| {
            input.write_all(INPUT).unwrap();
            let sent = Instant::now();
            drop(input);
            let byte = read_prefix(&mut out).unwrap();
            let prefix = Instant::now();
            assert!(!system::exited(child, false), "prefix arrived too late");
            let suffix = io::read_to_string(out).unwrap();
            let stderr = io::read_to_string(err).unwrap();
            (start, sent, byte, prefix, suffix, stderr)
        },
    )
    .unwrap();
    let (start, sent, byte, prefix, suffix, stderr) = times;
    assert!(valid_reply(
        end.status.code(),
        suffix.as_bytes(),
        stderr.as_bytes()
    ));
    for (metric, time) in [
        ("input", sent),
        ("byte", byte),
        ("prefix", prefix),
        ("exit", end.reaped),
    ] {
        let ns = (time - start).as_nanos();
        writeln!(samples, "{name}.ask.{metric} {ns}").unwrap();
    }
    #[cfg(unix)]
    let peak = end.peak;
    #[cfg(windows)]
    let peak = system::peak(&end.child).unwrap();
    assert!(peak > 0);
    writeln!(samples, "{name}.peak {peak}").unwrap();
}

fn gated_child() -> ! {
    println!("\nbegin");
    let flushed = Cell::new(None::<Instant>);
    let start = Instant::now();
    let turn = crate::start_turn().unwrap();
    let token = turn.stop_token();
    let prompt = read_prompt(crate::stdio::input(&token)).unwrap();
    let validated = Instant::now();
    #[cfg(windows)]
    let trigger = thread::spawn(super::console_interrupt);
    let code = run_turn(
        turn,
        &prompt,
        |prompt, stream| {
            let invoked = Instant::now();
            let _provider = Provider;
            let text = format!("bytes={}", prompt.len());
            let event = Instant::now();
            stream.text(&text)?;
            let a = (validated - start).as_nanos();
            let b = (invoked - validated).as_nanos();
            let c = (event - invoked).as_nanos();
            let d = (flushed.get().unwrap() - event).as_nanos();
            eprintln!("waiting {a} {b} {c} {d}");
            stream.wait_until(None)?;
            stream.text(" words=2\n")
        },
        |text| {
            crate::stdio::output(&token, text)?;
            flushed.set(Some(Instant::now()));
            Ok(())
        },
    );
    #[cfg(windows)]
    eprintln!("{}", trigger.join().unwrap());
    process::exit(i32::from(code));
}

const ROLE: &str = "AXIO_BASELINE_FIXTURE";

fn fixture(role: &str) -> Command {
    let mut command = isolated_command();
    command
        .args(["--ignored", "--exact", "interrupt::performance::baseline"])
        .arg("--nocapture")
        .env(ROLE, role);
    command
}

fn after_banner(output: PipeReader) -> BufReader<PipeReader> {
    let mut out = BufReader::new(output);
    assert!(out.by_ref().lines().any(|line| line.unwrap() == "begin"));
    out
}

fn idle_sample(child: &Child) -> (u128, u128) {
    let before = system::cpu(child).unwrap();
    let start = Instant::now();
    thread::sleep(IDLE);
    let cpu = system::cpu(child).unwrap() - before;
    (cpu.as_nanos(), start.elapsed().as_nanos())
}

fn gated(samples: &mut File, phase: &str) {
    let idle = phase == "idle";
    let limit = if idle { IDLE + WATCHDOG } else { WATCHDOG };
    let (sample, end) = trial(fixture("gate"), limit, |_, child, mut input, out, err| {
        input.write_all(INPUT).unwrap();
        let mut out = after_banner(out);
        read_prefix(&mut out).unwrap();
        let mut err = BufReader::new(err);
        let mut ready = String::new();
        err.read_line(&mut ready).unwrap();
        let times = ready.strip_prefix("waiting ").expect("gate readiness");
        let intervals: Vec<u128> = times
            .split_ascii_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        assert_eq!(intervals.len(), 4);
        let usage = idle.then(|| idle_sample(child));

        #[cfg(unix)]
        let request = {
            let start = Instant::now();
            system::signal(child, libc::SIGINT);
            start
        };
        #[cfg(windows)]
        let request = {
            let start = system::counter().unwrap();
            input.write_all(b"!").unwrap();
            start
        };
        let suffix = io::read_to_string(out).unwrap();
        let tail = io::read_to_string(err).unwrap();
        (intervals, usage, request, suffix, tail)
    })
    .unwrap();
    let (intervals, usage, request, suffix, tail) = sample;
    assert_eq!(end.status.code(), Some(130));
    assert!(suffix.is_empty());
    let tail = tail.strip_prefix("dropped\nInterrupted.\n").unwrap();
    #[cfg(unix)]
    let latency = {
        assert!(tail.is_empty());
        (end.reaped - request).as_nanos()
    };
    #[cfg(windows)]
    let latency = {
        let event: u64 = tail.strip_suffix('\n').unwrap().parse().unwrap();
        let hz = u128::from(system::frequency().unwrap());
        let ns = |ticks: u64| u128::from(ticks) * 1_000_000_000 / hz;
        if !idle {
            let transport = ns(event.checked_sub(request).unwrap());
            writeln!(samples, "transport.{phase} {transport}").unwrap();
        }
        ns(end.ticks.checked_sub(event).unwrap())
    };
    if let Some((cpu, wall)) = usage {
        writeln!(samples, "idle {cpu} {wall}").unwrap();
        return;
    }
    for (name, ns) in ["validate", "prepare", "provide", "flush"]
        .into_iter()
        .zip(intervals)
    {
        writeln!(samples, "{name}.{phase} {ns}").unwrap();
    }
    writeln!(samples, "interrupt.{phase} {latency}").unwrap();
}

fn growth_child() -> ! {
    println!("\nbegin");
    let turn = || {
        let prompt = read_prompt(INPUT).unwrap();
        let (turn, _) = axio_core::turn();
        let token = turn.stop_token();
        turn.run(
            &prompt,
            |prompt, stream| {
                stream.text(&format!("bytes={}", prompt.len()))?;
                stream.text(&format!(" words={}\n", prompt.split_whitespace().count()))
            },
            |text| crate::stdio::output(&token, text),
        )
        .unwrap();
    };
    for _ in 0..10 {
        turn();
    }
    system::resident().unwrap();
    let before = system::resident().unwrap();
    for _ in 0..100 {
        turn();
    }
    let after = system::resident().unwrap();
    assert!(before > 0 && after > 0);
    eprintln!("{}", i128::from(after) - i128::from(before));
    process::exit(0);
}

fn growth(samples: &mut File) {
    let (delta, end) = trial(fixture("growth"), WATCHDOG, |_, _, _, out, err| {
        let text = io::read_to_string(after_banner(out)).unwrap();
        assert_eq!(text, "bytes=7 words=2\n".repeat(110));
        let value = io::read_to_string(err).unwrap();
        value.strip_suffix('\n').unwrap().parse::<i128>().unwrap()
    })
    .unwrap();
    assert!(end.status.success());
    writeln!(samples, "growth {delta}").unwrap();
}

#[test]
fn deadline_reaps_a_stalled_fixture() {
    let limit = Duration::from_millis(100);
    let result = trial(fixture("stall"), limit, |_, _, _, out, _| {
        io::read_to_string(out).unwrap()
    });
    assert_eq!(result.err().unwrap().kind(), io::ErrorKind::TimedOut);
}

#[test]
fn observer_panic_releases_a_live_fixture() {
    let error = std::panic::catch_unwind(|| {
        let _ = trial(fixture("stall"), WATCHDOG, |_, _, _, out, _| {
            let _out = after_banner(out);
            panic!("observer failed");
        });
    })
    .unwrap_err();
    assert_eq!(error.downcast_ref::<&str>(), Some(&"observer failed"));
}

#[test]
#[ignore = "explicit hosted release measurements only"]
fn baseline() {
    match std::env::var(ROLE).as_deref() {
        Ok("gate") => gated_child(),
        Ok("growth") => growth_child(),
        Ok("stall") => {
            println!("\nbegin");
            loop {
                thread::park();
            }
        }
        Ok(_) => panic!("unexpected fixture role"),
        Err(_) => {}
    }
    let setup = std::env::var_os("AXIO_SETUP").unwrap();
    let runtime = std::env::var_os("AXIO_RUNTIME").unwrap();
    let mut samples = File::create_new(std::env::var_os("AXIO_SAMPLES").unwrap()).unwrap();
    let step = (0..1000)
        .map(|_| Instant::now().elapsed().as_nanos())
        .filter(|n| *n > 0)
        .min()
        .unwrap();
    let counters = system::precision().unwrap();
    writeln!(samples, "precision {counters} clock_step_ns={step}").unwrap();

    let help = [setup_help(), format!("{}\n", crate::HELP)];
    let runtime_version = concat!("axio ", env!("CARGO_PKG_VERSION"), "\n");
    for flag in ["help", "version"] {
        let arg = format!("--{flag}");
        for (phase, count) in [("first", 1), ("pilot", 30), ("warm", 200)] {
            for i in 0..count {
                let mut pair = [("setup", &setup, &help[0]), ("runtime", &runtime, &help[1])];
                if i % 2 == 1 {
                    pair.reverse();
                }
                for (name, exe, help) in pair {
                    let expected = if flag == "help" {
                        help.as_bytes()
                    } else if name == "setup" {
                        b"axio 0.0.1\n".as_slice()
                    } else {
                        runtime_version.as_bytes()
                    };
                    let ns = launch(exe, &arg, expected);
                    writeln!(samples, "{name}.{flag}.{phase} {ns}").unwrap();
                }
            }
        }
    }
    for i in 0..30 {
        let mut pair = [("setup", &setup), ("runtime", &runtime)];
        if i % 2 == 1 {
            pair.reverse();
        }
        for (name, exe) in pair {
            ask(name, exe, &mut samples);
        }
    }
    for (phase, count) in [("pilot", 30), ("warm", 200), ("idle", 3)] {
        for _ in 0..count {
            gated(&mut samples, phase);
        }
    }
    for _ in 0..3 {
        growth(&mut samples);
    }
}
