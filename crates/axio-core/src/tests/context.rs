use std::collections::HashSet;

use super::tools::read_tool;
use crate::script::{self, Step};
use crate::summary::{self, SECTIONS};
use crate::{Entry, History, Item, Measure, Prompt, Request, Status, Stop};

fn prompt(text: &str) -> Entry {
    Entry::Prompt(text.into())
}

fn message(text: &str) -> Entry {
    Entry::Item(Item::Message { text: text.into() })
}

fn call(id: &str, arguments: &str) -> Entry {
    Entry::Item(Item::ToolCall {
        call_id: id.into(),
        name: "read_file".into(),
        arguments: arguments.into(),
    })
}

fn result(id: &str, output: &str) -> Entry {
    Entry::Item(Item::ToolResult {
        call_id: id.into(),
        status: Status::Done,
        output: output.into(),
    })
}

/// A history whose marks are the entries' positions, counting from 1.
fn history(entries: Vec<Entry>) -> History {
    let mut history = History::new();
    for (index, entry) in entries.into_iter().enumerate() {
        history.push(index as u64 + 1, entry);
    }
    history
}

/// Three turns: each reads a file and answers. The middle one reads a
/// large file.
fn three_turns() -> History {
    history(vec![
        prompt("Read a.txt"),
        call("a", r#"{"path":"a.txt"}"#),
        result("a", "alpha"),
        message("It says alpha."),
        prompt("Read b.txt"),
        call("b", r#"{"path":"b.txt"}"#),
        result("b", &"b".repeat(4_000)),
        message("It is long."),
        prompt("Read c.txt"),
        call("c", r#"{"path":"c.txt"}"#),
        result("c", "gamma"),
        message("Working on it."),
        message("It says gamma."),
    ])
}

/// Fails as a provider does when a call has no result, or a result has
/// no earlier call.
fn assert_paired(entries: &[Entry]) {
    let mut calls = HashSet::new();
    let mut answered = HashSet::new();
    for entry in entries {
        match entry {
            Entry::Item(Item::ToolCall { call_id, .. }) => assert!(calls.insert(call_id)),
            Entry::Item(Item::ToolResult { call_id, .. }) => {
                assert!(calls.contains(call_id), "{entries:?}");
                answered.insert(call_id);
            }
            _ => {}
        }
    }
    assert_eq!(calls, answered, "{entries:?}");
}

#[test]
fn every_request_carries_the_instructions_and_history() {
    let earlier = vec![prompt("First"), message("Done first.")];
    let tools = [read_tool()];
    let replies = [
        vec![Step::ToolCall {
            call_id: "r".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"a"}"#.into(),
        }],
        vec![Step::Text("Done.".into())],
    ];
    let mut seen = Vec::new();
    let (turn, _cancel) = crate::turn();
    let ended = turn.run_steps(
        Prompt {
            instructions: "Be brief.",
            history: &earlier,
            text: "Second",
        },
        &tools,
        5,
        |request: &Request<'_>, stream| {
            seen.push((
                request.instructions.to_owned(),
                request.history.to_vec(),
                request.prompt.to_owned(),
            ));
            script::play(&replies[request.step as usize - 1], stream)
        },
        |batch| batch.report(0, Ok("text".into())),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()));
    assert_eq!(seen.len(), 2);
    for (instructions, history, prompt) in seen {
        assert_eq!(instructions, "Be brief.");
        assert_eq!(history, earlier);
        assert_eq!(prompt, "Second");
    }

    // A plain prompt carries neither.
    let (turn, _cancel) = crate::turn();
    let ended = turn.run_steps(
        "Alone",
        &[],
        1,
        |request: &Request<'_>, stream| {
            assert_eq!(request.instructions, "");
            assert!(request.history.is_empty());
            script::play(&[Step::Text("ok".into())], stream)
        },
        |_| Err(Stop::Tool),
        |_| Ok(()),
    );
    assert_eq!(ended.outcome, Ok(()));
}

#[test]
fn the_newest_turns_within_the_budget_stay_unchanged() {
    let history = three_turns();
    let last_turn: u64 = history.entries()[8..].iter().map(Entry::tokens).sum();
    // Room for the last turn but not the long one before it.
    let cut = history.plan(last_turn + 10).expect("something to compact");
    assert_eq!(cut, 8);
    let mut compacted = history.clone();
    compacted.compact(
        cut,
        100,
        summary::summary("## Progress\nRead two files.", None),
    );
    assert!(compacted.entries().ends_with(&history.entries()[8..]));
    assert_paired(compacted.entries());
}

#[test]
fn compaction_keeps_every_prompt_and_final_answer_verbatim() {
    let history = three_turns();
    // No room at all: every turn is compacted.
    let cut = history.plan(0).expect("something to compact");
    assert_eq!(cut, history.entries().len());
    let mut compacted = history.clone();
    let text = summary::summary("## Goal\nRead files.", None);
    compacted.compact(cut, 100, text.clone());
    let entries = compacted.entries();
    for kept in [
        prompt("Read a.txt"),
        message("It says alpha."),
        prompt("Read b.txt"),
        message("It is long."),
        prompt("Read c.txt"),
        message("It says gamma."),
    ] {
        assert_eq!(
            entries.iter().filter(|entry| **entry == kept).count(),
            1,
            "{kept:?} in {entries:?}"
        );
    }
    assert!(entries.contains(&Entry::Summary(text)));
    // An intermediate message of a compacted turn is not a final answer,
    // and calls and results are replaced.
    assert!(!entries.contains(&message("Working on it.")));
    assert!(
        !entries
            .iter()
            .any(|entry| matches!(entry, Entry::Item(Item::ToolCall { .. })))
    );
    assert_paired(entries);
    assert!(compacted.tokens() < history.tokens());
}

#[test]
fn no_cut_separates_a_call_from_its_result() {
    // One turn with many calls, larger than any budget below.
    let mut entries = vec![prompt("Read everything")];
    for n in 0..20 {
        let id = format!("c{n}");
        entries.push(call(&id, r#"{"path":"x"}"#));
        entries.push(result(&id, &"x".repeat(50 * n)));
    }
    entries.push(message("All read."));
    let history = history(entries);
    for keep in [0, 1, 5, 50, 200, 500, 1_000, 3_000] {
        let Some(cut) = history.plan(keep) else {
            continue;
        };
        let mut compacted = history.clone();
        compacted.compact(cut, 1_000, summary::summary("x", None));
        assert_paired(compacted.entries());
        assert_paired(&history.entries()[cut..]);
    }
}

#[test]
fn a_turn_larger_than_the_budget_is_compacted_in_parts() {
    let mut entries = vec![prompt("Read everything")];
    for n in 0..10 {
        let id = format!("c{n}");
        entries.push(call(&id, r#"{"path":"x"}"#));
        entries.push(result(&id, &"x".repeat(400)));
    }
    entries.push(message("All read."));
    let history = history(entries);
    let keep: u64 = history.entries()[17..].iter().map(Entry::tokens).sum();
    let cut = history.plan(keep).expect("something to compact");
    // The cut falls inside the one turn, after a result, and keeps what
    // fits.
    assert_eq!(cut, 17);
    assert!(matches!(
        history.entries()[cut],
        Entry::Item(Item::ToolCall { .. })
    ));
}

#[test]
fn nothing_to_drop_means_nothing_to_compact() {
    assert_eq!(History::new().plan(0), None);
    let answers = history(vec![
        prompt("One"),
        message("First."),
        prompt("Two"),
        message("Second."),
    ]);
    assert_eq!(answers.plan(0), None);
    // A second compaction right after the first has nothing new to drop.
    let mut compacted = three_turns();
    let cut = compacted.plan(0).unwrap();
    compacted.compact(cut, 100, summary::summary("x", None));
    assert_eq!(compacted.plan(0), None);
}

#[test]
fn nothing_older_than_the_kept_window_means_nothing_to_compact() {
    // Long earlier work that compaction keeps anyway, then a short read.
    let history = history(vec![
        prompt(&"p".repeat(400)),
        message(&"m".repeat(400)),
        prompt("Read a.txt"),
        call("a", r#"{"path":"a.txt"}"#),
        result("a", "alpha"),
        message("It says alpha."),
    ]);
    let latest: u64 = history.entries()[2..].iter().map(Entry::tokens).sum();
    // The window holds the whole latest turn, the only one with anything
    // to drop, so there is nothing older to replace.
    assert_eq!(history.plan(latest), None);
    assert_eq!(history.plan(history.tokens() / 4), None);
    // It still holds the call and its result without the prompt.
    assert_eq!(history.plan(latest - 3), None);
    // With room only for the answer, the read is older than the window.
    assert_eq!(history.plan(4), Some(5));
}

#[test]
fn a_record_boundary_finds_the_same_cut_again() {
    let history = three_turns();
    // Room for the last two messages only: the cut falls inside the turn.
    let cut = history.plan(10).unwrap();
    assert_eq!(cut, 11);
    let boundary = history.marks().get(cut).copied().unwrap_or(100);
    assert_eq!(history.cut_at(boundary), cut);
    let mut compacted = history.clone();
    compacted.compact(cut, 100, summary::summary("x", None));
    // Marks of kept entries stay, so a later boundary still resolves.
    assert_eq!(compacted.cut_at(13), compacted.entries().len() - 1);
    assert_eq!(compacted.cut_at(1_000), compacted.entries().len());
}

#[test]
fn a_summary_has_the_documented_sections() {
    let text = summary::summary(
        "Some preamble.\n## Goal\nFix the build.\n### Constraints:\n- No new crates.\n\
         ## Progress\nFound the bug.\n## Next steps\nRun the tests.\n## Ledger\n\
         - The tests live in tests/.\n* Use --locked.\n",
        None,
    );
    let headings: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .collect();
    assert_eq!(headings, SECTIONS);
    assert!(text.contains("## Goal\nFix the build.\n"), "{text}");
    assert!(text.contains("- No new crates."), "{text}");
    // Text outside a known section counts as progress.
    assert!(text.contains("Some preamble."), "{text}");
    assert_eq!(
        summary::ledger(&text),
        ["The tests live in tests/.", "Use --locked."]
    );
    // A reply without sections keeps its text and still has every one.
    let bare = summary::summary("Did things.", None);
    let headings: Vec<&str> = bare
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .collect();
    assert_eq!(headings, SECTIONS);
    assert!(bare.contains("Did things."));
}

#[test]
fn ledger_entries_carry_forward_across_compactions() {
    let first = summary::summary(
        "## Ledger\n- Keep the API stable.\n- Tests use temp dirs.",
        None,
    );
    let second = summary::summary(
        "## Progress\nMore work.\n## Ledger\n- Tests use temp dirs.\n- Prefer small PRs.",
        Some(&first),
    );
    assert_eq!(
        summary::ledger(&second),
        [
            "Keep the API stable.",
            "Tests use temp dirs.",
            "Prefer small PRs."
        ]
    );
    // A reply that drops the ledger still keeps every entry.
    let third = summary::summary("## Progress\nDone.", Some(&second));
    assert_eq!(summary::ledger(&third), summary::ledger(&second));
    for entry in summary::ledger(&first) {
        assert!(third.contains(&format!("- {entry}\n")), "{third}");
    }
}

#[test]
fn the_summary_request_holds_the_transcript_and_the_users_note() {
    let history = three_turns();
    let request = summary::request(&history.entries()[..8], &[], "keep the file names");
    assert!(request.contains("Read a.txt"), "{request}");
    assert!(request.contains("It says alpha."), "{request}");
    assert!(request.contains("keep the file names"), "{request}");
    // Long tool output is shortened in the request.
    assert!(!request.contains(&"b".repeat(4_000)));
    assert!(request.contains("bytes cut"), "{request}");
    // Without a note there is no line for one.
    let plain = summary::request(&history.entries()[..4], &[], "");
    assert!(!plain.contains("The user asked"), "{plain}");
}

#[test]
fn the_summary_request_is_bounded() {
    let mut entries = Vec::new();
    for n in 0..2_000 {
        entries.push(prompt(&format!("Prompt {n} {}", "p".repeat(400))));
        entries.push(message(&"m".repeat(400)));
    }
    let request = summary::request(&entries, &[], "");
    assert!(request.len() < 300 * 1024, "{}", request.len());
    // The newest entries are the ones kept.
    assert!(request.contains("Prompt 1999 "));
    assert!(request.contains("earlier entries omitted"));
}

fn reasoning(text: &str) -> Entry {
    Entry::Item(Item::Reasoning { text: text.into() })
}

#[test]
fn the_summary_request_keeps_the_newest_reasoning_whole() {
    // A plan in the middle of long reasoning, then a long read.
    let plan = format!(
        "{}PLAN: edit fn restore in src/ledger.rs.{}",
        "a".repeat(5_000),
        "b".repeat(5_000)
    );
    let entries = vec![
        prompt("Fix it"),
        reasoning(&plan),
        call("a", r#"{"path":"a.txt"}"#),
        result("a", &"r".repeat(5_000)),
    ];
    let request = summary::request(&entries, &[], "");
    assert!(request.contains(&plan), "{request}");
    // Tool output is still shortened.
    assert!(!request.contains(&"r".repeat(5_000)));

    // Reasoning past the allowance, oldest first, is shortened.
    let thoughts: Vec<String> = (0..20)
        .map(|n| format!("Thought {n:02} {}", "t".repeat(10_000)))
        .collect();
    let entries: Vec<Entry> = thoughts.iter().map(|text| reasoning(text)).collect();
    let request = summary::request(&entries, &[], "");
    assert!(request.contains(&thoughts[19]));
    assert!(request.contains(&thoughts[14]));
    assert!(!request.contains(&thoughts[13]));
    assert!(request.contains("Thought 00 "), "{request}");
    assert!(request.len() < 100 * 1024, "{}", request.len());

    // Reasoning kept after the cut is carried too, newest first within
    // the same allowance, but no other kept item is.
    let kept = vec![
        reasoning(&plan),
        call("b", r#"{"path":"b.txt"}"#),
        result("b", "kept output"),
    ];
    let request = summary::request(&entries, &kept, "");
    let latest = request.split("<latest reasoning>").nth(1).unwrap();
    assert!(latest.contains(&plan), "{request}");
    assert!(!request.contains("kept output"), "{request}");
    assert!(request.contains(&thoughts[15]));
    assert!(!request.contains(&thoughts[14]));
    // Without kept reasoning there is no such part.
    assert!(!summary::request(&entries, &kept[1..], "").contains("<latest reasoning>"));
}

fn items(entries: &[Entry]) -> Vec<Item> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Item(item) => item.clone(),
            other => panic!("not an item: {other:?}"),
        })
        .collect()
}

#[test]
fn the_estimate_is_a_token_for_every_three_bytes_within_stated_bounds() {
    assert_eq!(Measure::estimate(0), 0);
    assert_eq!(Measure::estimate(1), 1);
    assert_eq!(Measure::estimate(3), 1);
    assert_eq!(Measure::estimate(4), 2);
    for bytes in [1, 2, 3, 4, 299, 300, 301, 4_096, 65_536, 1 << 20] {
        let estimate = Measure::estimate(bytes);
        let bytes = bytes as u64;
        // Every token covers at least one byte, so text never has more
        // tokens than bytes: the estimate is at most three times too low.
        assert!(estimate * 3 >= bytes, "{bytes}");
        assert!(estimate <= bytes, "{bytes}");
        // Text at four bytes a token, as prose often is, has a quarter as
        // many tokens as bytes: the estimate is at most a third too high,
        // plus one for rounding.
        assert!(estimate * 3 <= bytes + 2, "{bytes}");
        assert!(estimate <= bytes.div_ceil(4) * 4 / 3 + 1, "{bytes}");
    }
}

#[test]
fn a_whole_request_is_estimated_from_its_instructions_tools_and_conversation() {
    let tools = [read_tool()];
    // Reasoning counts, as a provider may be sent it back.
    let reasoning = Entry::Item(Item::Reasoning {
        text: "Weighing it.".into(),
    });
    let earlier = [prompt("First"), reasoning, message("Done first.")];
    let empty = Measure::estimated("", &[], &[], "", 0);
    assert_eq!(empty.tokens(&[]), 0);
    let measure = Measure::estimated("Be brief.", &tools, &earlier, "Second", 0);
    let declared = serde_json::to_string(tools[0].parameters()).unwrap().len()
        + "read_file".len()
        + "Read a file.".len();
    let bytes = "Be brief.".len()
        + declared
        + "First".len()
        + "Weighing it.".len()
        + "Done first.".len()
        + "Second".len();
    assert_eq!(measure.tokens(&[]), Measure::estimate(bytes));
}

#[test]
fn context_use_is_the_last_reported_count_plus_an_estimate_for_what_followed() {
    let turn = items(&[
        call("a", r#"{"path":"a.txt"}"#),
        result("a", &"a".repeat(300)),
        message("Reading b."),
        call("b", r#"{"path":"b.txt"}"#),
        result("b", &"b".repeat(600)),
    ]);
    let estimate = |item: &Item| Measure::estimate(Entry::Item(item.clone()).bytes());
    let mut measure = Measure::new(1_000, 0);
    assert_eq!(measure.tokens(&[]), 1_000);
    // The first reply counted the request and the call it wrote, so only
    // the result after it is estimated.
    measure.replied(&[], Some(1_200));
    assert_eq!(measure.tokens(&turn[..2]), 1_200 + estimate(&turn[1]));
    // A reply that reports nothing leaves its own items to the estimate.
    measure.replied(&turn[..2], None);
    let expected = 1_200 + estimate(&turn[1]) + turn[2..].iter().map(estimate).sum::<u64>();
    assert_eq!(measure.tokens(&turn), expected);
    // The next reported count replaces every estimate before it.
    measure.replied(&turn, Some(2_000));
    assert_eq!(measure.tokens(&turn), 2_000);
}

#[test]
fn context_use_is_reported_only_while_nothing_after_the_count_is_estimated() {
    let turn = items(&[
        call("a", r#"{"path":"a.txt"}"#),
        result("a", "alpha"),
        message("Done."),
    ]);
    // Before any reply, the whole request is estimated.
    let mut measure = Measure::new(1_000, 0);
    assert!(!measure.reported(&[]));
    // The reply's count covers the request and the call it wrote.
    measure.replied(&[], Some(1_200));
    assert!(measure.reported(&[]));
    assert!(measure.reported(&turn[..1]));
    // The result after it is estimated.
    assert!(!measure.reported(&turn[..2]));
    // A reply that reports nothing is estimated too.
    measure.replied(&turn[..2], None);
    assert!(!measure.reported(&turn));
    measure.replied(&turn[..2], Some(1_300));
    assert!(measure.reported(&turn));
}

#[test]
fn a_turn_compacted_in_progress_sends_its_summary_after_its_prompt() {
    let earlier = [prompt("Earlier"), message("Done.")];
    let turn = items(&[
        call("a", r#"{"path":"a.txt"}"#),
        result("a", "alpha"),
        call("b", r#"{"path":"b.txt"}"#),
        result("b", "beta"),
    ]);
    let tools = [read_tool()];
    let request = Request {
        instructions: "Be brief.",
        history: &earlier,
        prompt: "Now",
        tools: &tools,
        items: &turn,
        step: 3,
    };
    // Unchanged, the conversation gives the same request.
    let mut whole = earlier.to_vec();
    whole.push(prompt("Now"));
    whole.extend(turn.iter().cloned().map(Entry::Item));
    let same = request.compacted(&whole);
    assert_eq!(same.history, &earlier[..]);
    assert_eq!(same.prompt, "Now");
    assert_eq!(same.items, &turn[..]);
    // Cut inside the turn: the prompt joins the history, the summary
    // stands where the prompt was and the newest items follow it.
    let text = summary::summary("## Progress\nRead a.txt.", None);
    let mut inside = whole[..3].to_vec();
    inside.push(Entry::Summary(text.clone()));
    inside.extend(whole[5..].iter().cloned());
    let shaped = request.compacted(&inside);
    assert_eq!(shaped.history, &inside[..3]);
    assert_eq!(shaped.prompt, text);
    assert_eq!(shaped.items, &turn[2..]);
    assert_eq!(shaped.instructions, "Be brief.");
    assert_eq!(shaped.tools, &tools[..]);
    assert_eq!(shaped.step, 3);
    // Cut before the turn: the prompt stays the prompt.
    let before = [
        prompt("Earlier"),
        Entry::Summary(text.clone()),
        prompt("Now"),
    ];
    let mut before = before.to_vec();
    before.extend(turn.iter().cloned().map(Entry::Item));
    let shaped = request.compacted(&before);
    assert_eq!(shaped.history, &before[..2]);
    assert_eq!(shaped.prompt, "Now");
    assert_eq!(shaped.items, &turn[..]);
}

#[test]
fn a_turn_compacted_in_progress_keeps_each_call_with_its_result() {
    // A turn in progress: three steps of three calls each, every call
    // answered, as before each request.
    let mut entries = vec![
        prompt("Earlier"),
        message("Done."),
        prompt("Read everything"),
    ];
    for step in 0..3 {
        for n in 0..3 {
            entries.push(call(&format!("c{step}{n}"), r#"{"path":"x"}"#));
        }
        for n in 0..3 {
            let id = format!("c{step}{n}");
            entries.push(result(&id, &"x".repeat(100 * (step + n + 1))));
        }
    }
    let conversation = history(entries.clone());
    let turn = items(&entries[3..]);
    let request = Request {
        instructions: "",
        history: &entries[..2],
        prompt: "Read everything",
        tools: &[],
        items: &turn,
        step: 4,
    };
    let mut cuts = HashSet::new();
    for keep in [0, 10, 50, 100, 200, 300, 500, 800, 1_000] {
        let Some(cut) = conversation.plan(keep) else {
            continue;
        };
        cuts.insert(cut);
        let mut compacted = conversation.clone();
        compacted.compact(cut, 1_000, summary::summary("x", None));
        let shaped = request.compacted(compacted.entries());
        let mut sent = shaped.history.to_vec();
        sent.push(Entry::Prompt(shaped.prompt.to_owned()));
        sent.extend(shaped.items.iter().cloned().map(Entry::Item));
        assert_paired(&sent);
        assert!(shaped.items.len() <= turn.len());
    }
    // Some cuts fall inside the turn and keep part of it.
    assert!(
        cuts.iter().any(|&cut| cut > 3 && cut < entries.len()),
        "{cuts:?}"
    );
}
