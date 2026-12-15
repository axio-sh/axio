//! A deny rule in the user's settings keeps the paths it covers out of a
//! search in the interactive session: the model is never sent their names.

use super::super::Workspace;
use super::{Session, session_log};

#[test]
fn a_search_never_names_what_a_deny_rule_covers() {
    let workspace = Workspace::new();
    workspace.put(
        "data/user-settings.json",
        r#"{"permissions": {"deny": ["read_file:secret/**"]}}"#,
    );
    workspace.put("work/.git/HEAD", "ref: refs/heads/main\n");
    for name in [
        "work/a.txt",
        "work/secret/key.txt",
        "work/secret/deep/b.txt",
    ] {
        workspace.put(name, "x\n");
    }
    workspace.put(
        "find.json",
        r#"{"replies": [
            [{"tool_call": {"id": "f1", "name": "find_files", "arguments": {"pattern": "**/*.txt"}}}],
            [{"text": "One file.\n"}]
        ]}"#,
    );
    let script = workspace.0.join("find.json");
    let mut session = Session::start(&workspace, Some(&script));
    session.type_until(b"Find the text files\r", "One file.");
    session.shows("Found 1 file matching **/*.txt");
    let contents = session.contents();
    assert!(!contents.contains("secret/"), "{contents}");
    session.idle();
    session.send(b"\x04");
    assert!(session.exit().success());
    let result = session_log(&workspace)
        .into_iter()
        .find(|record| record["body"]["type"] == "tool_result")
        .expect("a search result");
    assert_eq!(
        result["body"]["output"],
        "a.txt\n[1 file matches **/*.txt. 1 folder withheld by deny rules.]"
    );
}
