use super::*;
use crate::style::Style;

/// Renders whole lines, as a finished answer would.
fn render(source: &str) -> Vec<Item> {
    let mut markdown = Markdown::new();
    let mut items = Vec::new();
    for line in source.lines() {
        markdown.line(line, &mut items);
    }
    markdown.finish(&mut items);
    items
}

/// The rows of `source` as text, laid out with `fit`.
fn rows(source: &str, fit: Fit) -> Vec<String> {
    let mut rows = Vec::new();
    for item in render(source) {
        lay_out(&item, fit, &mut rows, &mut Pool::default());
    }
    rows.iter()
        .map(|row| row.text().trim_end().to_owned())
        .collect()
}

fn styled(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    inline(text, theme::TEXT, &mut pieces);
    pieces
}

fn piece(text: &str, style: Style) -> Piece {
    (text.to_owned(), style)
}

#[test]
fn emphasis_code_and_escapes_style_the_text_between_their_marks() {
    assert_eq!(
        styled("a **bold** and *it* or _it_ and ***both*** ~~gone~~"),
        [
            piece("a ", theme::TEXT),
            piece("bold", theme::TEXT.bold()),
            piece(" and ", theme::TEXT),
            piece("it", theme::TEXT.italic()),
            piece(" or ", theme::TEXT),
            piece("it", theme::TEXT.italic()),
            piece(" and ", theme::TEXT),
            piece("both", theme::TEXT.bold().italic()),
            piece(" ", theme::TEXT),
            piece("gone", theme::TEXT.strike()),
        ]
    );
    assert_eq!(
        styled("**outer *inner* end**"),
        [
            piece("outer ", theme::TEXT.bold()),
            piece("inner", theme::TEXT.bold().italic()),
            piece(" end", theme::TEXT.bold()),
        ]
    );
    // Code spans keep their marks and nothing inside them is styled.
    assert_eq!(
        styled("run `` a `*b*` ``"),
        [
            piece("run ", theme::TEXT),
            piece("``", theme::MARK),
            piece("a `*b*`", theme::CODE),
            piece("``", theme::MARK),
        ]
    );
    assert_eq!(
        styled(r"\*not\* \`code\`"),
        [piece("*not* `code`", theme::TEXT)]
    );
}

#[test]
fn marks_that_do_not_pair_stay_as_written() {
    for text in [
        "2 * 3 * 4",
        "snake_case_name and 2__3",
        "a ** b",
        "an `unclosed span",
        "[label] (not a link)",
        "**unclosed",
        "x < y > z",
        "<details>",
        "~single~",
    ] {
        assert_eq!(styled(text), [piece(text, theme::TEXT)], "{text}");
    }
}

#[test]
fn links_always_show_their_target() {
    assert_eq!(
        styled("see [the guide](https://example.org/a \"Title\") now"),
        [
            piece("see the guide (", theme::TEXT),
            piece("https://example.org/a", theme::LINK),
            piece(") now", theme::TEXT),
        ]
    );
    // A label that looks like another address cannot hide the target.
    assert_eq!(
        styled("[https://bank.example](https://evil.test)"),
        [
            piece("https://bank.example (", theme::TEXT),
            piece("https://evil.test", theme::LINK),
            piece(")", theme::TEXT),
        ]
    );
    assert_eq!(
        styled("[https://example.org](https://example.org)"),
        [piece("https://example.org", theme::LINK)]
    );
    assert_eq!(
        styled("![](diagram.png) and <https://example.org/x> or <me@example.org>"),
        [
            piece("diagram.png", theme::LINK),
            piece(" and ", theme::TEXT),
            piece("https://example.org/x", theme::LINK),
            piece(" or ", theme::TEXT),
            piece("me@example.org", theme::LINK),
        ]
    );
    assert_eq!(
        styled("[**bold** label](<a b.md>)"),
        [
            piece("bold", theme::TEXT.bold()),
            piece(" label (", theme::TEXT),
            piece("a b.md", theme::LINK),
            piece(")", theme::TEXT),
        ]
    );
}

#[test]
fn unmatched_marks_cost_no_more_than_one_search_each() {
    // Quadratic work here would take seconds rather than milliseconds.
    for text in [
        "*a ".repeat(5_000),
        "[".repeat(15_000),
        "`".repeat(15_000),
        "` ".repeat(8_000),
        "_a ".repeat(5_000),
    ] {
        let started = std::time::Instant::now();
        let pieces = styled(&text);
        assert!(started.elapsed().as_secs() < 2, "{:?}", &text[..10]);
        let shown: String = pieces.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(shown, text);
    }
    // Deep nesting stops at a bound and shows the rest as written.
    let deep = format!("{}x{}", "[".repeat(100), "](u)".repeat(100));
    assert!(!styled(&deep).is_empty());
}

#[test]
fn headings_lists_quotes_and_rules_keep_their_marks_to_the_left() {
    assert_eq!(
        rows(
            "# Title #\n### Smaller\n- one two three four\n  * nested item\n\
             3. third\n- [ ] open task\n> quoted words that wrap\n\
             > > deeper\n***\n    indented text",
            Fit::Live(16),
        ),
        [
            "Title",
            "Smaller",
            "• one two three",
            "  four",
            "  • nested item",
            "3. third",
            "• [ ] open task",
            "│ quoted words",
            "│ that wrap",
            "│ │ deeper",
            "────────────────",
            "    indented",
            "    text",
        ]
    );
    let items = render("# Title\n## Section");
    assert!(matches!(&items[0], Item::Prose { text, .. } if text[0].1 == theme::TITLE));
    assert!(matches!(&items[1], Item::Prose { text, .. } if text[0].1 == theme::HEADING));
}

#[test]
fn code_blocks_are_shown_as_written_and_never_rewrapped_in_scrollback() {
    let source = "```rust\nfn main() { let **x** = [a](b); }\n  # not a heading\n```\n\
                  ~~~~\n```\n~~~~\nafter";
    let long = "fn main() { let **x** = [a](b); }";
    assert_eq!(
        rows(source, Fit::Scrollback(12)),
        [
            "```rust",
            long,
            "  # not a heading",
            "```",
            "~~~~",
            "```",
            "~~~~",
            "after"
        ]
    );
    // The live region has no autowrap, so there code wraps too.
    let live = rows(source, Fit::Live(12));
    assert!(live.iter().all(|row| width(row) <= 12), "{live:#?}");
    let items = render(source);
    let Item::Code(parts) = &items[1] else {
        panic!()
    };
    assert_eq!(parts.iter().map(|p| p.0.as_str()).collect::<String>(), long);
    assert_eq!(
        parts[0],
        piece("fn", Style::PLAIN.fg(crate::Colour::Magenta).bold())
    );
    assert_eq!(parts[1], piece(" main() { ", theme::CODE));
    assert_eq!(parts[2].0, "let");
    // Code under a list item loses the item's indent, and only that.
    assert_eq!(
        rows(
            "- run:\n    ```sh\n    cargo test\n      --locked\n    ```",
            Fit::Plain
        ),
        ["• run:", "```sh", "cargo test", "  --locked", "```"]
    );
    // An unclosed block runs to the end of the text.
    assert_eq!(rows("```\n# code", Fit::Plain), ["```", "# code"]);
}

#[test]
fn tables_align_their_columns_and_fit_the_width() {
    let source =
        "| Left | Middle | Right |\n|:--|:-:|--:|\n| a | b | c |\n| long cell | x | 1,024 |";
    assert_eq!(
        rows(source, Fit::Scrollback(80)),
        [
            "Left      │ Middle │ Right",
            "──────────┼────────┼──────",
            "a         │   b    │     c",
            "long cell │   x    │ 1,024",
        ]
    );
    // Narrower: the widest column gives way and wraps between words.
    assert_eq!(
        rows(source, Fit::Scrollback(24)),
        [
            "Left    │ Middle │ Right",
            "────────┼────────┼──────",
            "a       │   b    │     c",
            "long    │   x    │ 1,024",
            "cell    │        │",
        ]
    );
    // Too narrow for a grid: each row becomes a line of its cells.
    for row in rows(source, Fit::Live(8)) {
        assert!(width(&row) <= 8, "{row}");
    }
    // A pipe without a delimiter row below is ordinary text.
    assert_eq!(rows("a | b\nnext", Fit::Plain), ["a | b", "next"]);
    assert_eq!(rows("a | b", Fit::Plain), ["a | b"]);
    // Escaped pipes stay in their cell, and missing cells are empty.
    assert_eq!(
        rows("a | b\n--|--\n\\| x |\nend", Fit::Plain),
        ["a   │ b", "────┼──", "| x │", "end"]
    );
}

#[test]
fn crowded_tables_compact_then_stack_without_losing_unicode() {
    let source = "Stage | Owner | State\n---|---|---\nBuild | Alice | Ready\nTests | 李明 | Wait";
    let compact = rows(source, Fit::Live(17));
    assert_eq!(compact[0], "Stage│Owner│State");
    assert_eq!(compact[2], "Build│Alice│Ready");
    let stacked = rows(source, Fit::Live(13));
    assert_eq!(
        stacked,
        [
            "Stage · Build",
            "Owner · Alice",
            "State · Ready",
            "",
            "Stage · Tests",
            "Owner · 李明",
            "State · Wait"
        ]
    );
    for cols in 2..40 {
        let live = rows(source, Fit::Live(cols));
        assert_eq!(live, rows(source, Fit::Scrollback(cols)));
        assert!(
            live.iter().all(|row| width(row) <= cols),
            "{cols}: {live:?}"
        );
        assert!(live.concat().contains("李明"), "{cols}: {live:?}");
    }
    assert_eq!(rows(source, Fit::Plain)[0], "Stage │ Owner │ State");
}

#[test]
fn stacked_tables_keep_labels_after_the_streaming_cutoff() {
    let source = format!(
        "Stage | Owner | State\n---|---|---\n{}End | Alice | Ready",
        "Build | Bob | Done\n".repeat(TABLE_ROWS)
    );
    let output = rows(&source, Fit::Scrollback(13));
    assert_eq!(
        output
            .iter()
            .filter(|row| row.as_str() == "Stage · Build")
            .count(),
        TABLE_ROWS
    );
    assert!(output.ends_with(&[
        "".into(),
        "Stage · End".into(),
        "Owner · Alice".into(),
        "State · Ready".into()
    ]));
}

#[test]
fn streamed_wide_values_survive_a_fixed_one_cell_column() {
    let source = format!("a | b\n---|---\n{}界 | y", "x | y\n".repeat(TABLE_ROWS));
    for fit in [Fit::Live(20), Fit::Scrollback(20), Fit::Plain] {
        let lines = rows(&source, fit);
        assert!(lines.last().unwrap().contains('界'), "{:?}", lines.last());
    }
}

#[test]
fn a_long_table_fixes_its_widths_and_lets_rows_through() {
    let mut markdown = Markdown::new();
    let mut items = Vec::new();
    markdown.line("| n | square |", &mut items);
    markdown.line("| --- | --- |", &mut items);
    for n in 0..TABLE_ROWS - 1 {
        markdown.line(&format!("| {n} | {} |", n * n), &mut items);
    }
    assert!(items.is_empty(), "held until the widths are known");
    markdown.line("| 63 | 3969 |", &mut items);
    assert_eq!(items.len(), 1, "the first rows go out together");
    markdown.line("| 100000 | 10000000000 |", &mut items);
    assert_eq!(items.len(), 2, "later rows go out one at a time");
    let Item::Table(later) = &items[1] else {
        panic!("{:?}", items[1]);
    };
    assert!(later.header.is_none());
    let mut rows = Vec::new();
    lay_out(
        &items[1],
        Fit::Scrollback(80),
        &mut rows,
        &mut Pool::default(),
    );
    // The fixed widths wrap the wider cells.
    assert_eq!(
        rows.iter()
            .map(|row| row.text().trim_end())
            .collect::<Vec<_>>(),
        ["10 │ 100000", "00 │ 00000", "00 │"]
    );
    markdown.line("after", &mut items);
    markdown.finish(&mut items);
    assert_eq!(items.len(), 3);
}

#[test]
fn a_preview_shows_what_is_held_back_without_changing_the_state() {
    let mut markdown = Markdown::new();
    let mut items = Vec::new();
    markdown.line("| a | b |", &mut items);
    assert!(items.is_empty());
    let mut preview = Vec::new();
    markdown.preview("", &mut preview);
    assert_eq!(preview, render("| a | b |"));
    preview.clear();
    markdown.preview("|---|---|\n| 1 | 2", &mut preview);
    assert_eq!(preview, render("| a | b |\n|---|---|\n| 1 | 2"));
    // The state itself still waits for the delimiter row.
    markdown.line("|---|---|", &mut items);
    markdown.line("| 1 | 2 |", &mut items);
    markdown.finish(&mut items);
    assert_eq!(items, render("| a | b |\n|---|---|\n| 1 | 2 |"));

    let mut code = Markdown::new();
    code.line("```", &mut items);
    preview.clear();
    code.preview("# inside", &mut preview);
    assert_eq!(preview, [Item::Code(vec![piece("# inside", theme::CODE)])]);
}

#[test]
fn every_layout_fits_its_width() {
    let source = "# A heading that is long\n- a list item with several words\n\
                  > a quote with several words\n| a | b | c |\n|---|---|---|\n\
                  | one two | three four | five six |\n漢字漢字漢字 text\n---";
    for cols in 1..30 {
        for fit in [Fit::Live(cols), Fit::Scrollback(cols)] {
            for row in rows(source, fit) {
                assert!(width(&row) <= cols, "{row:?} at {cols} {fit:?}");
            }
        }
    }
}

#[test]
fn highlighted_code_is_lossless_for_copy_including_unicode() {
    let line = "let café = \"fn\"; // example";
    let source = format!("\x60\x60\x60rs\n{line}\n\x60\x60\x60");
    let items = render(&source);
    let Item::Code(parts) = &items[1] else {
        panic!()
    };
    assert!(parts.len() >= 4);
    assert_eq!(parts.iter().map(|p| p.0.as_str()).collect::<String>(), line);
    assert_eq!(rows(&source, Fit::Scrollback(8))[1], line);
}
