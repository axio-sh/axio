//! `axio agent`: the command-line half of a sub-agent's process — reading
//! the spec and the main agent's lines from stdin, and writing to stdout.
//! The sub-agent itself, its JSON lines and the protocol types are in
//! axio-core.

pub use axio_core::child::{Confine, RESULT_LIMIT, Sees, Spec};
use axio_core::child::{
    agent, attach, drive, nested_host, perm_spec, permissions_of, without_sandbox,
};

/// `axio agent [--attached]`: reads the spec from stdin and runs it. An
/// attached child reads one line and then stops its turn when its input
/// closes, so the main agent can stop it, and it stops if the main agent dies.
pub fn main(args: &[String]) -> Result<bool, String> {
    let attached = args.iter().any(|a| a == "--attached");
    let mut text = String::new();
    let mut stdin = std::io::stdin().lock();
    let link = if attached {
        std::io::BufRead::read_line(&mut stdin, &mut text).map_err(|e| e.to_string())?;
        drop(stdin);
        let (link, inbox) = attach();
        std::thread::spawn(move || inbox.read(std::io::stdin().lock()));
        Some(link)
    } else {
        std::io::Read::read_to_string(&mut stdin, &mut text).map_err(|e| e.to_string())?;
        None
    };
    let mut spec: Spec = serde_json::from_str(&text).map_err(|e| format!("task spec: {e}"))?;
    let cwd = match &spec.cwd {
        Some(c) => c.clone(),
        None => std::env::current_dir().map_err(|e| e.to_string())?,
    };
    let home = crate::context::home();
    // Keys and base URLs saved with `axio auth` or /login.
    crate::auth::set_home(&home);
    crate::private::set_logs(home.join("logs"));
    crate::authlog::set_launch("subagent");
    if let Some(c) = spec.sandbox.filter(|_| !crate::sandbox::available()) {
        let p = spec.permissions.as_ref().map(permissions_of).unwrap_or(
            crate::permissions::Permissions {
                mode: crate::permissions::Mode::Bypass,
                ..Default::default()
            },
        );
        spec.permissions = Some(perm_spec(&without_sandbox(p, c)));
        spec.sandbox = None;
        eprintln!(
            "axio: no working sandbox here (Linux needs bubblewrap); permission rules stand in for it"
        );
    }
    if let Some(c) = spec.sandbox {
        let root = crate::settings::project_root(&cwd);
        crate::sandbox::activate(match c {
            Confine::ReadOnly => crate::sandbox::Sandbox::read_only(&root),
            Confine::Project => crate::sandbox::Sandbox::for_project(&root, false),
        })?;
    }
    let host = if spec.tools.iter().any(|t| t == "Agent") {
        Some(nested_host(crate::axio_exe()?, &home, &cwd)?)
    } else {
        None
    };
    let agent = agent(&spec, &home, cwd, host)?;
    Ok(drive(
        agent,
        &spec,
        &mut std::io::stdout().lock(),
        link.as_ref(),
    ))
}
