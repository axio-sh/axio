//! The environment section in the interactive session: gathered when the
//! session starts, recorded in its header and sent unchanged with every
//! later request, also after `--continue`.

use super::super::environment::{assert_fields, section};
use super::super::server::{Reply, Server};
use super::super::{TEXT, Workspace, request_parts};
use super::{Session, session_log};

#[test]
fn the_environment_is_gathered_once_and_sent_unchanged_after_resume() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    let server = Server::start(vec![
        Reply::stream(TEXT),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"Say hello\r", "Hello, world.");
    session.idle();
    session.type_until(b"Once more\r", "› Once more");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());

    // The branch changes before the session continues.
    workspace.put("work/.git/HEAD", "ref: refs/heads/other\n");
    let mut resumed = Session::responses(&workspace, &server, &["--continue"]);
    resumed.shows("Resumed session");
    resumed.type_until(b"Third\r", "› Third");
    resumed.idle();
    resumed.send(b"\x04");
    assert!(resumed.exit().success());

    let mut bodies = Vec::new();
    for _ in 0..3 {
        bodies.push(request_parts(&server.request()).1);
        server.closed();
    }
    assert!(server.finish().is_empty());
    let instructions = bodies[0]["instructions"].as_str().unwrap();
    let section = section(instructions);
    assert_fields(section, &workspace);
    assert!(section.contains("needs the user's approval"), "{section}");
    assert!(section.contains("on branch main."), "{section}");
    for body in &bodies[1..] {
        assert_eq!(body["instructions"], bodies[0]["instructions"]);
    }
    let records = session_log(&workspace);
    assert_eq!(records[0]["body"]["environment"], section);
}
