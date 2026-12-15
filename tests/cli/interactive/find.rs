//! A search in the interactive session: it runs without asking, and its
//! row says what it searched for and how many files it found.

use super::super::Workspace;
use super::Session;

#[test]
fn a_search_runs_without_asking_and_says_what_it_found() {
    let workspace = Workspace::new();
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    workspace.put("work/.gitignore", "build/\n");
    for name in ["work/notes/a.txt", "work/notes/b.txt", "work/build/c.txt"] {
        workspace.put(name, "x\n");
    }
    workspace.put(
        "find.json",
        r#"{"replies": [
            [{"tool_call": {"id": "f1", "name": "find_files", "arguments": {"pattern": "**/*.txt"}}}],
            [{"tool_call": {"id": "f2", "name": "find_files", "arguments": {"pattern": "*.md", "path": "notes"}}}],
            [{"text": "Two notes.\n"}]
        ]}"#,
    );
    let script = workspace.0.join("find.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Find the notes\r", "Two notes.");
    session.shows("Found 2 files matching **/*.txt");
    session.shows("Found no files matching *.md in notes");
    let contents = session.contents();
    assert!(!contents.contains("Search for"), "{contents}");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
}
