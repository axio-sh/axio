use crate::{
    job::{Definition, Destination, Job, Session},
    store::{Store, Timer},
    tick::{UnattendedModelGate, cancel, manual, required_lock, tick},
    time::{Clock, HostClock, Schedule, parse_minute, parse_rfc3339},
    timer,
};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::{Path, PathBuf},
};

const HELP: &str = "Usage: axio-dispatch [schedule] <add|list|rm|run|pause|resume>
       axio-dispatch runs [--json]
       axio-dispatch runs cancel <run-id>
       axio-dispatch [dispatch] <status|tick|install|uninstall>

add --prompt <text> (--at <RFC3339> | --every <minutes> | --daily <hh:mm>
                     | --weekdays <mon,tue,...> --at-time <hh:mm>)
    [--project <path>] [--session fresh|new|continue [--thread <id>]]
list [--json]
rm|run|pause|resume <job-id>
resume authorizes and enables the current job definition.
install|uninstall --directory <staging-directory>
";

pub fn run(args: impl IntoIterator<Item = OsString>, out: &mut dyn Write) -> io::Result<()> {
    let args: Vec<_> = args.into_iter().collect();
    if args.as_slice() == ["--version"] {
        return writeln!(out, "axio-dispatch {}", env!("CARGO_PKG_VERSION"));
    }
    let args = match args.first().and_then(|arg| arg.to_str()) {
        Some("schedule" | "dispatch") => &args[1..],
        _ => &args[..],
    };
    let Some((command, args)) = args.split_first() else {
        return write!(out, "{HELP}");
    };
    if command == "--help" || command == "-h" || args == ["--help"] || args == ["-h"] {
        return write!(out, "{HELP}");
    }

    let home = axio_core::context::home();
    let clock = HostClock;
    let store = Store::new(&home);
    match command.to_str() {
        Some("add") => {
            let definition = parse_add(args, &home)?;
            let job = Job::new(definition, &clock)?;
            let lock = required_lock(&store, clock.now())?;
            lock.validate()?;
            let mut jobs = lock.jobs()?;
            if jobs.iter().any(|existing| existing.id == job.id) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "job id collision",
                ));
            }
            let id = job.id.clone();
            jobs.push(job);
            lock.write_jobs(&jobs)?;
            writeln!(out, "{id}")
        }
        Some("list") if args == ["--json"] => json(out, &store.jobs()?),
        Some("list") if args.is_empty() => {
            for job in store.jobs()? {
                let state = if job.paused {
                    "paused"
                } else if job.enabled {
                    "enabled"
                } else {
                    "disabled"
                };
                writeln!(out, "{}\t{state}\t{}", job.id, job.next_due_ms)?;
            }
            Ok(())
        }
        Some("rm" | "pause" | "resume") => {
            let id = single_id(args)?;
            let lock = required_lock(&store, clock.now())?;
            lock.validate()?;
            let mut jobs = lock.jobs()?;
            let index = jobs
                .iter()
                .position(|job| job.id == id)
                .ok_or_else(|| input("unknown job"))?;
            if command == "rm" {
                jobs.remove(index);
            } else if command == "pause" {
                jobs[index].paused = true;
            } else {
                jobs[index].enable()?;
            }
            lock.write_jobs(&jobs)
        }
        Some("run") => {
            let result = manual(&store, &clock, &UnattendedModelGate, single_id(args)?)?;
            json(out, &result)
        }
        Some("runs") if args == ["--json"] => json(out, &store.runs()?),
        Some("runs") if args.is_empty() => {
            let history = store.runs()?;
            for row in &history[history.len().saturating_sub(50)..] {
                writeln!(
                    out,
                    "{}\t{}\t{:?}\t{}",
                    row.run_id,
                    row.job_id,
                    row.state,
                    row.reason.as_deref().unwrap_or("")
                )?;
            }
            Ok(())
        }
        Some("runs") if args.first().is_some_and(|arg| arg == "cancel") => {
            cancel(&store, &clock, single_id(&args[1..])?)
        }
        Some("status") if args.is_empty() => status(&store, out),
        Some("tick") => {
            let store = match args {
                [] => store,
                [flag, home] if flag == "--home" && Path::new(home).is_absolute() => {
                    Store::new(Path::new(home))
                }
                _ => return Err(input("tick accepts only --home <absolute-path>")),
            };
            tick(&store, &clock, &UnattendedModelGate)?;
            Ok(())
        }
        Some("install" | "uninstall") => {
            let dir = match args {
                [flag, path] if flag == "--directory" => Path::new(path),
                _ => return Err(input("provide --directory <staging-directory>")),
            };
            let program = std::env::current_exe()?;
            let home = std::path::absolute(&home)?;
            let lock = required_lock(&store, clock.now())?;
            lock.validate()?;
            let mut config = lock.config()?;
            let files = timer::files(&program, &home)?;
            if command == "install" {
                writeln!(
                    out,
                    "Dispatch starts due jobs you have enabled, which can call a model and run tools under your current permissions."
                )?;
                timer::stage(dir, &files, true)?;
                config.enabled = true;
                config.timer = timer::platform();
                lock.write_config(&config)?;
                writeln!(out, "Timer files staged. Unattended model firing is off.")
            } else {
                config.enabled = false;
                config.timer = Timer::None;
                lock.write_config(&config)?;
                timer::stage(dir, &files, false)
            }
        }
        _ => Err(input(
            "unknown command or arguments; run axio-dispatch --help",
        )),
    }
}

fn json(out: &mut dyn Write, data: &impl serde::Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, data)?;
    writeln!(out)
}

fn status(store: &Store, out: &mut dyn Write) -> io::Result<()> {
    let config = store.config()?;
    let jobs = store.jobs()?;
    writeln!(
        out,
        "Dispatch {}",
        if config.enabled { "on" } else { "off" }
    )?;
    let timer = match config.timer {
        Timer::None => "none",
        Timer::Launchd => "launchd (staged)",
        Timer::SystemdUser => "systemd-user (staged)",
        Timer::TaskScheduler => "task-scheduler (staged)",
    };
    writeln!(out, "Timer {timer}")?;
    writeln!(
        out,
        "Lock {}",
        if store.lock_held() { "held" } else { "free" }
    )?;
    if let Some(next) = jobs
        .iter()
        .filter(|j| j.enabled && !j.paused)
        .min_by_key(|j| j.next_due_ms)
    {
        writeln!(out, "Next job {} at {}", next.id, next.next_due_ms)?;
    }
    writeln!(out, "Unattended model firing is off.")
}

fn single_id(args: &[OsString]) -> io::Result<&str> {
    match args {
        [id] => id
            .to_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| input("expected an id")),
        _ => Err(input("expected exactly one id")),
    }
}

fn parse_add(args: &[OsString], home: &Path) -> io::Result<Definition> {
    let mut values = BTreeMap::new();
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(input("missing option value"));
        };
        let key = flag.to_str().ok_or_else(|| input("option is not UTF-8"))?;
        if !matches!(
            key,
            "--prompt"
                | "--at"
                | "--daily"
                | "--every"
                | "--weekdays"
                | "--at-time"
                | "--project"
                | "--session"
                | "--thread"
        ) || values.insert(key, value.as_os_str()).is_some()
        {
            return Err(input("unknown or repeated add option"));
        }
    }
    let get = |name| -> io::Result<Option<&str>> {
        values
            .get(name)
            .map(|v| v.to_str().ok_or_else(|| input("option value is not UTF-8")))
            .transpose()
    };
    let prompt = get("--prompt")?
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| input("provide --prompt"))?;
    let schedule = match (
        get("--at")?,
        get("--every")?,
        get("--daily")?,
        get("--weekdays")?,
        get("--at-time")?,
    ) {
        (Some(at), None, None, None, None) => Schedule::Once {
            at_ms: parse_rfc3339(at)?,
        },
        (None, Some(every), None, None, None) => Schedule::Every {
            minutes: every
                .parse()
                .map_err(|_| input("expected an interval in minutes"))?,
        },
        (None, None, Some(daily), None, None) => Schedule::Daily {
            minute: parse_minute(daily)?,
        },
        (None, None, None, Some(days), Some(time)) => {
            let days = days
                .split(',')
                .map(|day| {
                    ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
                        .iter()
                        .position(|&name| name == day)
                        .map(|i| i as u8)
                        .ok_or_else(|| input("invalid weekday"))
                })
                .collect::<io::Result<Vec<_>>>()?;
            Schedule::Weekdays {
                minute: parse_minute(time)?,
                days,
            }
        }
        _ => return Err(input("choose exactly one schedule")),
    };
    let mut definition = Definition::prompt(prompt.into(), schedule);
    (definition.session, definition.destination) = match (get("--session")?, values.get("--thread"))
    {
        (None | Some("fresh"), None) => (Session::Fresh, Destination::Fresh),
        (Some("new"), None) => (Session::New, Destination::New),
        (Some("continue"), Some(thread)) => (
            Session::Continue(named_session(home, thread)?),
            Destination::Continue,
        ),
        _ => return Err(input("choose fresh, new, or continue with --thread <id>")),
    };
    if let Some(project) = values.get("--project") {
        let path = PathBuf::from(project).canonicalize()?;
        if !path.is_dir() {
            return Err(input("project is not a directory"));
        }
        definition.project = Some(axio_core::settings::project_root(&path).canonicalize()?);
    }
    let trusted_project = definition.project.as_deref().filter(|root| {
        axio_core::settings::Trust::load(home).decision(root)
            == axio_core::settings::Decision::Trusted
    });
    definition.model = axio_core::settings::Settings::load(home, trusted_project)
        .map_err(|_| input("could not load dispatch settings"))?
        .model
        .or_else(|| Some(axio_core::provider::DEFAULT_MODEL.into()));
    Ok(definition)
}

fn named_session(home: &Path, thread: &OsStr) -> io::Result<PathBuf> {
    let id = thread
        .to_str()
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .ok_or_else(|| input("expected a session id"))?;
    let root = home.join("sessions").canonicalize()?;
    let path = axio_core::session::find(home, id)
        .ok_or_else(|| input("session not found"))?
        .canonicalize()?;
    if !path.starts_with(root) {
        return Err(input("session is outside Axio's session store"));
    }
    Ok(path)
}

fn input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
