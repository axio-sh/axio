use axio_runtime::models::Catalogue;
use axio_runtime::reasoning::Level;
use axio_runtime::settings::Endpoint;
use axio_term::{Key, KeyCode};

use super::{Action, Picker, Row, dollars, filter, resolve, rows, tokens, with_active};

const CATALOGUE: &str = r#"{"format": 1, "models": [
    {"provider": "openai", "id": "gpt-wide", "context_window": 400000, "max_output": 128000,
     "limits": {"source": "https://example.com/l", "checked": "2026-01-01"},
     "reasoning": {"levels": ["low", "medium", "high"], "source": "https://example.com/r", "checked": "2026-01-01"},
     "prices": {"input": 1.25, "output": 10, "source": "https://example.com/p", "checked": "2026-01-01"}},
    {"provider": "openai", "id": "gpt-wide-mini", "context_window": 1000000,
     "limits": {"source": "https://example.com/l", "checked": "2026-01-01"},
     "reasoning": {"levels": [], "source": "https://example.com/r", "checked": "2026-01-01"}},
    {"provider": "anthropic", "id": "claude-test-1", "aliases": ["claude-test"],
     "prices": {"input": 3, "output": 15, "source": "https://example.com/p", "checked": "2026-01-01"}},
    {"provider": "elsewhere", "id": "other-model"}
]}"#;

fn endpoint(name: &str, models: &[&str], key: Option<&str>, local: bool) -> Endpoint {
    Endpoint {
        name: name.into(),
        base_url: "http://127.0.0.1:1/v1".into(),
        models: models.iter().map(|model| (*model).to_owned()).collect(),
        key_variable: key.map(str::to_owned),
        local,
        reasoning: local.then(|| vec![Level::Low, Level::High]),
        context_windows: Vec::new(),
        file: None,
    }
}

fn sample() -> Vec<Row> {
    let catalogue = Catalogue::parse(CATALOGUE).unwrap();
    let endpoints = [
        endpoint("lab", &["qwen-local"], None, true),
        endpoint("far", &["far-1", "far-2"], Some("FAR_KEY"), false),
    ];
    let variable = |provider: &str| match provider {
        "openai" => Some("OPENAI_API_KEY"),
        "anthropic" => Some("ANTHROPIC_API_KEY"),
        _ => None,
    };
    rows(
        &catalogue.models,
        &endpoints,
        &variable,
        &|variable| variable == "OPENAI_API_KEY",
        &|_| false,
    )
}

#[test]
fn rows_list_endpoints_then_the_registry_with_what_is_known() {
    let rows = sample();
    let shown: Vec<(&str, &str, Option<&str>)> = rows
        .iter()
        .map(|row| (row.spec.as_str(), row.details.as_str(), row.note.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            (
                "lab:qwen-local",
                "endpoint · reasoning low to high",
                Some("local")
            ),
            ("far:far-1", "endpoint", Some("needs FAR_KEY")),
            ("far:far-2", "endpoint", Some("needs FAR_KEY")),
            (
                "openai:gpt-wide",
                "400K window · $1.25 in, $10 out per 1M tokens · reasoning low to high",
                None
            ),
            (
                "openai:gpt-wide-mini",
                "1M window · no reasoning levels",
                None
            ),
            (
                "anthropic:claude-test-1",
                "$3 in, $15 out per 1M tokens",
                Some("needs ANTHROPIC_API_KEY or axio auth set anthropic")
            ),
        ]
    );
}

#[test]
fn tokens_and_prices_read_as_people_write_them() {
    assert_eq!(tokens(1_000_000), "1M");
    assert_eq!(tokens(1_048_576), "1M");
    assert_eq!(tokens(400_000), "400K");
    assert_eq!(tokens(131_072), "131K");
    assert_eq!(tokens(2_000), "2K");
    assert_eq!(tokens(512), "512");
    assert_eq!(dollars(8_000_000), "$8");
    assert_eq!(dollars(1_250_000), "$1.25");
    assert_eq!(dollars(200_000), "$0.2");
    assert_eq!(dollars(37_500), "$0.0375");
}

#[test]
fn filtering_keeps_rows_holding_every_word() {
    let rows = sample();
    let specs = |query| -> Vec<&str> {
        filter(&rows, query)
            .into_iter()
            .map(|index| rows[index].spec.as_str())
            .collect()
    };
    assert_eq!(specs("").len(), rows.len());
    assert_eq!(specs("GPT"), ["openai:gpt-wide", "openai:gpt-wide-mini"]);
    assert_eq!(specs("wide mini"), ["openai:gpt-wide-mini"]);
    assert_eq!(specs("far 2"), ["far:far-2"]);
    assert!(specs("nothing-like-it").is_empty());
}

#[test]
fn resolve_takes_exact_names_unique_parts_and_named_providers() {
    let rows = sample();
    let names = ["lab", "far"];
    let resolved = |text| resolve(&rows, text, &names);
    assert_eq!(resolved("openai:gpt-wide").unwrap(), "openai:gpt-wide");
    // An exact id wins over the longer one it is part of.
    assert_eq!(resolved("gpt-wide").unwrap(), "openai:gpt-wide");
    assert_eq!(resolved("claude-test").unwrap(), "anthropic:claude-test-1");
    assert_eq!(resolved("mini").unwrap(), "openai:gpt-wide-mini");
    assert_eq!(resolved("qwen").unwrap(), "lab:qwen-local");
    // A provider named outright takes any id; choosing it checks it.
    assert_eq!(resolved("openai:unlisted-1").unwrap(), "openai:unlisted-1");
    assert_eq!(
        resolved("anthropic:unlisted-2").unwrap(),
        "anthropic:unlisted-2"
    );
    assert_eq!(resolved("far:far-9").unwrap(), "far:far-9");
    let ambiguous = resolved("far").unwrap_err();
    assert_eq!(
        ambiguous,
        "far matches 2 models: far:far-1 and far:far-2. Give more of the id, or choose with /model."
    );
    // A provider prefix is explicit, even if it matches part of a known name.
    assert_eq!(
        resolved("elsewhere:other-model").unwrap_err(),
        "/model names an unknown provider, elsewhere. Use openai:, anthropic:, opencode-go: \
         or an endpoint from your user settings. To keep a model ID that contains a colon, \
         write openai:elsewhere:other-model."
    );
    assert!(
        resolved("ai:gpt-wide-m")
            .unwrap_err()
            .contains("unknown provider, ai")
    );
    assert_eq!(resolved("gpt-wide-m").unwrap(), "openai:gpt-wide-mini");
    assert!(resolved("openai:").is_err());
    assert!(resolved(":mini").unwrap_err().contains("missing provider"));
    assert_eq!(
        resolved("openai:ns:unlisted").unwrap(),
        "openai:ns:unlisted"
    );
    let none = resolved("unheard-of").unwrap_err();
    assert_eq!(
        none,
        "No model Axio knows matches unheard-of. To use another, name its provider, such as \
         openai:unheard-of."
    );
}

#[test]
fn the_picker_filters_as_you_type_and_enter_or_ctrl_s_choose() {
    let mut picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    // The model in use starts picked.
    assert_eq!(picker.picked(), Some("openai:gpt-wide"));
    for c in "mini".chars() {
        assert_eq!(picker.key(Key::char(c)), Action::Stay);
    }
    assert_eq!(picker.picked(), Some("openai:gpt-wide-mini"));
    assert_eq!(
        picker.key(Key::plain(KeyCode::Enter)),
        Action::Use("openai:gpt-wide-mini".into())
    );
    for _ in 0..4 {
        picker.key(Key::plain(KeyCode::Backspace));
    }
    picker.key(Key::plain(KeyCode::Left));
    picker.key(Key::plain(KeyCode::Down));
    assert_eq!(picker.picked(), Some("lab:qwen-local"));
    picker.key(Key::plain(KeyCode::Up));
    picker.key(Key::plain(KeyCode::Right));
    picker.key(Key::plain(KeyCode::Up));
    assert_eq!(picker.picked(), Some("openai:gpt-wide"));
    picker.key(Key::plain(KeyCode::Down));
    picker.key(Key::plain(KeyCode::Up));
    assert_eq!(
        picker.key(Key::ctrl('s')),
        Action::Save("openai:gpt-wide".into())
    );
    for c in "zzz".chars() {
        picker.key(Key::char(c));
    }
    assert_eq!(picker.picked(), None);
    assert_eq!(picker.key(Key::plain(KeyCode::Enter)), Action::Stay);
    let text: String = picker
        .lines(12)
        .iter()
        .flat_map(|row| row.iter().map(|(text, _)| text.clone()))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("No model matches zzz"), "{text}");
}

#[test]
fn the_picker_shows_the_query_the_rows_and_the_keys() {
    let mut picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    let lines = texts(&picker.lines(30));
    assert_eq!(lines[0], "Choose a model · 6 models");
    assert_eq!(lines[1], "Filter › type to filter");
    assert!(
        lines
            .iter()
            .any(|s| s.contains("gpt-wide") && s.contains("current"))
    );
    assert!(
        lines
            .last()
            .unwrap()
            .contains("Enter use · Ctrl+S save as default · Esc close")
    );
    picker.paste("anthropic");
    let screen = texts(&picker.lines(30)).join("\n");
    assert!(
        screen.contains("needs ANTHROPIC_API_KEY") && screen.contains("Enter add key"),
        "{screen}"
    );
    assert_eq!(
        picker.key(Key::plain(KeyCode::Enter)),
        Action::Connect("anthropic".into())
    );
    // A short space keeps the heading, the picked row and the keys.
    let short = picker.lines(4);
    assert!(short.len() <= 4, "{short:?}");
}

#[test]
fn saved_key_lookup_is_once_per_missing_provider() {
    let catalogue = Catalogue::parse(CATALOGUE).unwrap();
    let calls = std::cell::Cell::new(0);
    let offered = rows(
        &catalogue.models,
        &[],
        &|_| Some("TEST_KEY"),
        &|_| false,
        &|name| {
            calls.set(calls.get() + 1);
            name == "openai"
        },
    );
    assert_eq!(calls.get(), 2);
    assert!(
        offered
            .iter()
            .all(|row| row.key_set == (row.provider == "openai"))
    );
}

fn texts(lines: &[Vec<(String, axio_term::Style)>]) -> Vec<String> {
    lines
        .iter()
        .map(|row| row.iter().map(|(text, _)| text.as_str()).collect())
        .collect()
}

#[test]
fn the_picker_lists_the_active_model_then_usable_ones_first() {
    let mut rows = sample();
    super::order(&mut rows, Some("far:far-2"));
    assert_eq!(
        rows.iter().map(|r| r.spec.as_str()).collect::<Vec<_>>(),
        [
            "far:far-2",
            "lab:qwen-local",
            "openai:gpt-wide",
            "openai:gpt-wide-mini",
            "far:far-1",
            "anthropic:claude-test-1"
        ]
    );
    let mut picker = Picker::new(rows, Some("far:far-2".into()));
    assert_eq!(picker.picked(), Some("far:far-2"));
    picker.paste("far");
    assert_eq!(picker.picked(), Some("far:far-2"));
    picker.key(Key::plain(KeyCode::Down));
    assert_eq!(picker.picked(), Some("far:far-1"));
    assert_eq!(picker.key(Key::plain(KeyCode::Enter)), Action::Stay);
    assert!(picker.message.unwrap().contains("variable"));
}

#[test]
fn an_active_model_outside_the_catalogue_is_listed_and_picked() {
    let mut picker = Picker::new(sample(), Some("openai:unlisted-9".into()));
    assert_eq!(picker.picked(), Some("openai:unlisted-9"));
    let lines = texts(&picker.lines(30));
    assert!(
        lines.iter().any(|s| s.contains("unlisted-9  current")),
        "{lines:#?}"
    );
    assert!(lines.iter().any(|s| s == "unlisted"), "{lines:#?}");
    assert_eq!(
        picker.key(Key::plain(KeyCode::Enter)),
        Action::Use("openai:unlisted-9".into())
    );
    // Without a current model nothing is added.
    let none = Picker::new(sample(), None);
    assert_eq!(none.rows.len(), sample().len());
}

#[test]
fn an_unlisted_active_model_takes_its_providers_key_state() {
    let mut rows = sample();
    with_active(&mut rows, "anthropic:unlisted-2");
    let row = rows.iter().find(|row| row.id == "unlisted-2").unwrap();
    assert_eq!(row.provider, "anthropic");
    assert_eq!(row.key.as_deref(), Some("ANTHROPIC_API_KEY"));
    assert!(!row.key_set);
    assert_eq!(row.window, None);
    assert_eq!(row.prices, None);
    let before = rows.len();
    with_active(&mut rows, "openai:gpt-wide");
    assert_eq!(rows.len(), before);
}

#[test]
fn missing_keys_say_how_to_add_one() {
    let rows = sample();
    let note = |spec: &str| {
        rows.iter()
            .find(|row| row.spec == spec)
            .and_then(|row| row.note.clone())
    };
    assert_eq!(
        note("anthropic:claude-test-1").as_deref(),
        Some("needs ANTHROPIC_API_KEY or axio auth set anthropic")
    );
    // An endpoint's key comes only from its variable.
    assert_eq!(note("far:far-1").as_deref(), Some("needs FAR_KEY"));
}

#[test]
fn a_narrow_picker_keeps_rows_within_the_width() {
    let mut picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    for width in [24, 40, 60] {
        let lines = texts(&picker.lines_within(30, width));
        assert!(lines.iter().all(|l| axio_term::width(l) <= width));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("gpt-wide") && !l.contains("mini"))
        );
    }
    let narrow = texts(&picker.lines_within(30, 40));
    assert!(
        narrow.iter().any(|l| l == "› gpt-wide  current"),
        "{narrow:#?}"
    );
    // Without room for the provider label, a narrow row names its provider.
    let short = texts(&picker.lines_within(6, 40));
    assert!(
        short.iter().any(|l| l == "› openai:gpt-wide  current"),
        "{short:#?}"
    );
    assert_eq!(
        narrow.last().unwrap(),
        "Enter use · Ctrl+S default · Esc close"
    );
    picker.paste("anthropic");
    let medium = texts(&picker.lines_within(30, 64));
    assert!(
        medium
            .iter()
            .any(|l| l.contains("needs ANTHROPIC_API_KEY") && !l.ends_with("…")),
        "{medium:#?}"
    );
}

#[test]
fn compact_rows_keep_the_current_and_missing_key_labels_whole() {
    let mut rows = sample();
    rows[3].spec = "opencode-go:deepseek-v4.1-flash".into();
    let current = rows[3].spec.clone();
    let mut picker = Picker::new(rows, Some(current));
    let shown = texts(&picker.lines_within(7, 40));
    assert!(shown.iter().any(|l| l.ends_with("in use")), "{shown:#?}");
    picker.key(Key::plain(KeyCode::Left));
    let shown = texts(&picker.lines_within(30, 40));
    assert!(
        shown.iter().any(|line| line.contains("Needs a key")),
        "{shown:#?}"
    );
}

#[test]
fn provider_navigation_previews_only_its_models_and_remembers_the_highlight() {
    let mut picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    let screen = texts(&picker.lines_within(14, 92)).join("\n");
    assert!(
        screen.contains("Authenticated") && screen.contains("Needs a key"),
        "{screen}"
    );
    assert!(screen.find("Authenticated") < screen.find("Local"));
    assert!(
        screen.contains("│") && screen.contains("gpt-wide-mini") && !screen.contains("qwen-local")
    );
    picker.key(Key::plain(KeyCode::Down));
    picker.key(Key::plain(KeyCode::Left));
    picker.key(Key::plain(KeyCode::Down));
    assert_eq!(picker.picked(), Some("lab:qwen-local"));
    let screen = texts(&picker.lines_within(14, 92)).join("\n");
    assert!(screen.contains("qwen-local") && !screen.contains("gpt-wide-mini"));
    picker.key(Key::plain(KeyCode::Up));
    picker.key(Key::plain(KeyCode::Tab));
    assert_eq!(picker.picked(), Some("openai:gpt-wide-mini"));
    assert_eq!(
        picker.key(Key::plain(KeyCode::Enter)),
        Action::Use("openai:gpt-wide-mini".into())
    );
}

#[test]
fn resizing_keeps_the_highlight_and_never_overfills_the_footer() {
    let mut picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    picker.key(Key::plain(KeyCode::End));
    for width in [100, 64, 50, 40, 24, 12, 1, 0] {
        for height in 0..16 {
            let rows = texts(&picker.lines_within(height, width));
            assert!(rows.len() <= height);
            assert!(
                rows.iter().all(|s| axio_term::width(s) <= width),
                "{rows:?}"
            );
        }
        assert_eq!(picker.picked(), Some("openai:gpt-wide-mini"));
    }
}

#[test]
fn narrow_hints_keep_key_setup_and_navigation_actionable() {
    let mut picker = Picker::new(sample(), None);
    assert!(picker.providers("anthropic"));
    let lines = texts(&picker.lines_within(10, 40));
    assert!(
        lines.iter().any(|s| s == "needs ANTHROPIC_API_KEY"),
        "{lines:#?}"
    );
    let lines = texts(&picker.lines_within(10, 32));
    assert!(lines.last().unwrap().contains("Esc"), "{lines:#?}");
    picker.paste("bad-filter");
    let lines = texts(&picker.lines_within(6, 32));
    assert!(
        lines.iter().any(|s| s.contains("Ctrl+U clear")),
        "{lines:#?}"
    );
}

#[test]
fn the_filter_has_its_own_line_with_the_cursor_after_the_query() {
    let mut picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    let lines = texts(&picker.lines_within(14, 92));
    assert!(
        lines[0].starts_with("Choose a model · 6 models"),
        "{lines:#?}"
    );
    let (row, col) = picker.cursor_within(14, 92).unwrap();
    assert_eq!(lines[row], "Filter › type to filter");
    assert_eq!(col, axio_term::width("Filter › "));
    picker.paste("wide");
    let lines = texts(&picker.lines_within(14, 92));
    assert!(lines[0].contains("2 of 6 models"), "{lines:#?}");
    let (row, col) = picker.cursor_within(14, 92).unwrap();
    assert!(lines[row].starts_with("Filter › wide"), "{lines:#?}");
    assert_eq!(col, axio_term::width("Filter › wide"));
    // A long query keeps its end and the cursor in view.
    picker.paste(&"x".repeat(60));
    let (row, col) = picker.cursor_within(14, 30).unwrap();
    let lines = texts(&picker.lines_within(14, 30));
    assert!(col < 30 && lines[row].ends_with('x'), "{lines:#?}");
    // Every height that shows the filter places the cursor on it.
    for height in 0..16 {
        let lines = texts(&picker.lines_within(height, 40));
        if let Some((row, col)) = picker.cursor_within(height, 40) {
            assert!(row < lines.len() && col < 40, "{height} {lines:#?}");
            assert!(lines[row].contains("x"), "{height} {lines:#?}");
        }
    }
    assert!(picker.cursor_within(3, 40).is_some());
}

#[test]
fn hidden_key_entry_has_no_filter_cursor() {
    let mut picker = Picker::new(sample(), None);
    assert!(picker.providers("anthropic"));
    picker.blocked = Some("Key entry timed out. Nothing was saved.");
    assert_eq!(picker.cursor_within(14, 92), None);
}

#[test]
fn only_the_focused_pane_marks_its_choice_and_names_read_as_people_write_them() {
    let mut picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    let lines = texts(&picker.lines_within(14, 92));
    let screen = lines.join("\n");
    assert_eq!(screen.matches('›').count(), 2, "{screen}");
    assert!(screen.contains("OpenAI models · 1 of 2"), "{screen}");
    assert!(
        lines.iter().any(|l| l.contains("› gpt-wide  current")),
        "{screen}"
    );
    assert!(!lines.iter().any(|l| l.contains("› OpenAI")), "{screen}");
    picker.key(Key::plain(KeyCode::Left));
    let lines = texts(&picker.lines_within(14, 92));
    assert!(lines.iter().any(|l| l.contains("› OpenAI")), "{lines:#?}");
    assert!(
        !lines.iter().any(|l| l.contains("› gpt-wide")),
        "{lines:#?}"
    );
    assert!(lines.last().unwrap().contains("Enter models"), "{lines:#?}");
    // A narrow pane names models by id under a label naming the provider.
    picker.key(Key::plain(KeyCode::Right));
    let narrow = texts(&picker.lines_within(14, 40));
    assert!(
        narrow.iter().any(|l| l.starts_with("OpenAI models")),
        "{narrow:#?}"
    );
    assert!(
        narrow.iter().any(|l| l == "› gpt-wide  current"),
        "{narrow:#?}"
    );
}

#[test]
fn filtering_offers_a_way_to_clear_it() {
    let mut picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    picker.paste("mini");
    let lines = texts(&picker.lines_within(14, 92));
    let (row, _) = picker.cursor_within(14, 92).unwrap();
    assert!(lines[row].ends_with("Ctrl+U clear"), "{lines:#?}");
}

#[test]
fn provider_focus_explains_key_source_without_replacing_model_details() {
    let mut picker = Picker::new(sample(), None);
    assert!(picker.providers("openai"));
    let view = |p: &Picker, width| texts(&p.lines_within(12, width)).join("\n");
    assert!(view(&picker, 80).contains("OPENAI_API_KEY · access unchecked"));
    assert!(view(&picker, 24).contains("Key set · unchecked"));
    picker.key(Key::plain(KeyCode::Right));
    assert!(view(&picker, 80).contains("window"));
    assert!(picker.providers("anthropic"));
    assert!(view(&picker, 80).contains("needs ANTHROPIC_API_KEY"));
    picker.connected("anthropic");
    assert!(view(&picker, 80).contains("Key saved · access unchecked"));
    picker.key(Key::plain(KeyCode::Left));
    assert!(view(&picker, 80).contains("Saved key · access unchecked"));
    assert!(picker.providers("lab"));
    assert!(!view(&picker, 80).contains("unchecked"));
}

#[test]
fn save_requires_model_focus_even_when_the_preview_is_hidden() {
    let mut picker = Picker::new(sample(), None);
    assert!(picker.providers("openai"));
    assert_eq!(picker.key(Key::ctrl('s')), Action::Stay);
    assert!(
        texts(&picker.lines_within(10, 40))
            .join("\n")
            .contains("Choose a model before saving")
    );
    assert_eq!(picker.key(Key::plain(KeyCode::Enter)), Action::Stay);
    assert_eq!(
        picker.key(Key::ctrl('s')),
        Action::Save("openai:gpt-wide".into())
    );
    assert!(picker.providers("anthropic"));
    assert_eq!(picker.key(Key::ctrl('s')), Action::Stay);
    assert_eq!(
        picker.key(Key::plain(KeyCode::Enter)),
        Action::Connect("anthropic".into())
    );
}

#[test]
fn chatgpt_shows_plan_access_in_the_authenticated_section() {
    let list = vec![super::plan_row(("example".into(), "Example".into()))];
    let mut picker = Picker::new(list, None);
    assert!(picker.providers("chatgpt"));
    let screen = texts(&picker.lines_within(12, 80)).join("\n");
    assert!(screen.contains("Authenticated"), "{screen}");
    assert!(screen.contains("Using ChatGPT plan"), "{screen}");
    assert!(!screen.contains("Key set"), "{screen}");
    picker.key(Key::plain(KeyCode::Right));
    assert!(
        texts(&picker.lines(12))
            .join("\n")
            .contains("Example · Using ChatGPT plan")
    );
}

#[test]
fn unavailable_chatgpt_models_keep_the_sign_in_hint_when_chosen() {
    let mut list = Vec::new();
    with_active(&mut list, "chatgpt:expired");
    let mut picker = Picker::new(list, None);
    assert!(picker.providers("chatgpt"));
    assert_eq!(picker.key(Key::plain(KeyCode::Enter)), Action::Stay);
    let screen = texts(&picker.lines(12)).join("\n");
    assert!(screen.contains("auth login chatgpt"), "{screen}");
    assert!(!screen.contains("Needs a key"), "{screen}");
}

#[test]
fn chatgpt_requires_an_explicit_choice_even_for_a_unique_model_name() {
    let mut list = sample();
    list.push(super::plan_row(("only-on-plan".into(), "Example".into())));
    list.push(super::plan_row(("gpt-wide".into(), "Example".into())));
    assert!(resolve(&list, "only-on-plan", &[]).is_err());
    assert!(resolve(&list, "only-on", &[]).is_err());
    assert_eq!(resolve(&list, "gpt-wide", &[]).unwrap(), "openai:gpt-wide");
    assert_eq!(
        resolve(&list, "chatgpt:only-on-plan", &[]).unwrap(),
        "chatgpt:only-on-plan"
    );
}

#[test]
fn chatgpt_selections_come_from_the_account_instead_of_the_api_registry() {
    assert!(super::registry_notice("chatgpt:example").is_none());
    assert!(
        super::registry_notice("openai:example")
            .unwrap()
            .contains("prices are unknown")
    );
}
