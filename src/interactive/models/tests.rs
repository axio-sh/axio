use axio_runtime::models::Catalogue;
use axio_runtime::reasoning::Level;
use axio_runtime::settings::Endpoint;
use axio_term::{Key, KeyCode};

use super::{Action, Picker, Row, dollars, filter, resolve, rows, tokens};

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
                Some("needs ANTHROPIC_API_KEY")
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
    picker.key(Key::plain(KeyCode::Up));
    picker.key(Key::plain(KeyCode::Up));
    assert_eq!(picker.picked(), Some("far:far-2"));
    picker.key(Key::plain(KeyCode::Down));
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
    let picker = Picker::new(sample(), Some("openai:gpt-wide".into()));
    let lines: Vec<String> = picker
        .lines(30)
        .iter()
        .map(|row| row.iter().map(|(text, _)| text.as_str()).collect())
        .collect();
    assert_eq!(lines[0], "Choose a model · type to filter");
    assert!(
        lines
            .iter()
            .any(|line| line.contains("openai:gpt-wide") && line.contains("current")),
        "{lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.contains("needs ANTHROPIC_API_KEY")),
        "{lines:#?}"
    );
    assert_eq!(
        lines.last().unwrap(),
        "Enter uses it for this session · Ctrl+S also saves it as your default · Esc closes"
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
