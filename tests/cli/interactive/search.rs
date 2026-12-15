//! A content search in the interactive session: it runs without asking,
//! and its row says what it searched for and how many lines it found.

use super::super::Workspace;
use super::Session;

#[test]
fn a_content_search_runs_without_asking_and_says_what_it_found() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/.gitignore", "build/\n");
    for (name, contents) in [
        ("work/notes/a.txt", "todo: one\n"),
        ("work/notes/b.txt", "done\ntodo: two\n"),
        ("work/build/c.txt", "todo: hidden\n"),
    ] {
        workspace.put(name, contents);
    }
    workspace.put(
        "search.json",
        r#"{"replies": [
            [{"tool_call": {"id": "s1", "name": "search_files", "arguments": {"pattern": "todo:"}}}],
            [{"tool_call": {"id": "s2", "name": "search_files", "arguments": {"pattern": "nothing", "path": "notes"}}}],
            [{"text": "Two todos.\n"}]
        ]}"#,
    );
    let script = workspace.0.join("search.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Find the todos\r", "Two todos.");
    session.shows("Found 2 lines in 2 files matching todo:");
    session.shows("Found no lines matching nothing in notes");
    let contents = session.contents();
    assert!(!contents.contains("Search files for"), "{contents}");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
}
