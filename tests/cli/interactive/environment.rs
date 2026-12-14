//! The environment section in the interactive session: gathered when the
//! session starts, recorded in its header and sent unchanged with every
//! later request, also after `/compact` and `--continue`.

use super::super::environment::{assert_fields, section, sections_in};
use super::super::server::{Reply, Server};
use super::super::{ANSWER, READ, TEXT, Workspace, request_parts};
use super::{Session, session_log};

#[test]
fn the_environment_is_gathered_once_and_kept_through_compaction_and_resume() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    // Long enough that the summary is smaller than the read it replaces.
    workspace.put(
        "work/notes.txt",
        &format!("one\n{}", "filler line\n".repeat(100)),
    );
    let server = Server::start(vec![
        Reply::stream(READ),
        Reply::stream(ANSWER),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
        Reply::stream(TEXT),
    ]);
    let mut session = Session::responses(&workspace, &server, &[]);
    session.type_until(b"Change one to two\r", "notes.txt now says two.");
    session.idle();
    session.type_until(b"/compact\r", "Compacted ");
    session.idle();
    session.type_until(b"Say hello\r", "Hello, world.");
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
    for _ in 0..5 {
        bodies.push(request_parts(&server.request()).1);
        server.closed();
    }
    assert!(server.finish().is_empty());
    let instructions = bodies[0]["instructions"].as_str().unwrap();
    let section = section(instructions);
    assert_fields(section, &workspace);
    assert!(section.contains("needs the user's approval"), "{section}");
    assert!(section.contains("on branch main."), "{section}");
    // Both steps of the first turn, the turn after `/compact` and the
    // continued session's first send the same instructions, holding the
    // section once.
    for n in [0, 1, 3, 4] {
        assert_eq!(bodies[n]["instructions"], bodies[0]["instructions"]);
        assert_eq!(sections_in(&bodies[n]), 1, "{}", bodies[n]);
    }
    // The summary request has its own instructions, and the section never
    // joins the conversation that compaction rewrites.
    assert!(
        bodies[2]["instructions"]
            .as_str()
            .unwrap()
            .contains("## Ledger")
    );
    assert_eq!(sections_in(&bodies[2]), 0, "{}", bodies[2]);
    let records = session_log(&workspace);
    assert_eq!(records[0]["body"]["environment"], section);
    assert!(records.iter().any(|record| record["kind"] == "compaction"));
    let held: usize = records.iter().map(sections_in).sum();
    assert_eq!(held, 1);
}
