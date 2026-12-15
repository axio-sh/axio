use super::*;
use crate::usage::Usage;

/// Fixed test prices, so a price change in the bundled catalogue never
/// changes these results. Rates are US dollars per million tokens.
const TEST: &str = r#"{
  "format": 1,
  "models": [
    {
      "provider": "test",
      "id": "tiered",
      "aliases": ["tiered-2026-01-01"],
      "context_window": 400000,
      "max_input": 300000,
      "max_output": 32000,
      "input": ["text", "image"],
      "limits": {"source": "https://example.com/limits", "checked": "2026-01-01"},
      "prices": {
        "input": 2, "output": 8, "cache_read": 0.2, "cache_write": 2.5,
        "cache_write_minutes": 5,
        "tiers": [
          {"above": 1000, "input": 4, "output": 12, "cache_read": 0.4, "cache_write": 5}
        ],
        "source": "https://example.com/prices", "checked": "2026-01-02"
      }
    },
    {
      "provider": "test",
      "id": "same-write",
      "prices": {
        "input": 1, "output": 4, "cache_read": 0.1, "cache_write": 1,
        "source": "https://example.com/prices", "checked": "2026-01-02"
      }
    },
    {"provider": "test", "id": "bare"},
    {"provider": "other", "id": "tiered"}
  ]
}"#;

fn test() -> Catalogue {
    Catalogue::parse(TEST).unwrap()
}

fn usage(input: u64, output: u64, read: Option<u64>, write: Option<u64>) -> Usage {
    Usage {
        input,
        output,
        total: input + output,
        cache_read: read,
        cache_write: write,
        reasoning: None,
    }
}

fn picodollars(dollars_per_million: f64, tokens: u64) -> u64 {
    (dollars_per_million * 1e6).round() as u64 * tokens
}

#[test]
fn a_reply_costs_its_uncached_cached_written_and_output_tokens() {
    let catalogue = test();
    let model = catalogue.find("test", "tiered").unwrap();
    // 800 input tokens: 500 read from the cache, 100 written, 200 neither.
    let cost = model.cost(&usage(800, 50, Some(500), Some(100)));
    // By hand: 200 × $2 + 500 × $0.20 + 100 × $2.50 + 50 × $8 per million
    // tokens is $0.00115.
    assert_eq!(cost, Some(1_150_000_000));
    assert_eq!(
        cost,
        Some(
            picodollars(2.0, 200)
                + picodollars(0.2, 500)
                + picodollars(2.5, 100)
                + picodollars(8.0, 50)
        )
    );
    // Reasoning tokens are output tokens and cost nothing more.
    let mut reasoned = usage(800, 50, Some(500), Some(100));
    reasoned.reasoning = Some(40);
    assert_eq!(model.cost(&reasoned), cost);
    assert_eq!(model.cost(&usage(0, 0, Some(0), Some(0))), Some(0));
}

#[test]
fn a_reply_over_a_tier_pays_that_tier_for_every_token() {
    let catalogue = test();
    let model = catalogue.find("test", "tiered").unwrap();
    // 1,000 input tokens is not over the tier.
    assert_eq!(
        model.cost(&usage(1000, 0, Some(0), Some(0))),
        Some(picodollars(2.0, 1000))
    );
    // 2,000 input tokens: 1,000 read, 500 written, 500 neither, all at the
    // tier's rates. By hand: 500 × $4 + 1,000 × $0.40 + 500 × $5 + 100 × $12
    // per million tokens is $0.0061.
    assert_eq!(
        model.cost(&usage(2000, 100, Some(1000), Some(500))),
        Some(6_100_000_000)
    );
    // The tier is chosen by all the input, cache reads and writes included.
    assert_eq!(
        model.cost(&usage(1001, 0, Some(1001), Some(0))),
        Some(picodollars(0.4, 1001))
    );
}

#[test]
fn unknown_fields_and_prices_stay_unknown() {
    let catalogue = test();
    let bare = catalogue.find("test", "bare").unwrap();
    assert_eq!(bare.context_window, None);
    assert_eq!(bare.max_input, None);
    assert_eq!(bare.max_output, None);
    assert_eq!(bare.input, None);
    assert!(bare.prices.is_none());
    assert_eq!(bare.cost(&usage(10, 10, Some(0), Some(0))), None);

    let tiered = catalogue.find("test", "tiered").unwrap();
    assert_eq!(tiered.context_window, Some(400_000));
    assert_eq!(tiered.max_input, Some(300_000));
    assert_eq!(tiered.max_output, Some(32_000));
    assert_eq!(
        tiered.input.as_deref(),
        Some(&["text".into(), "image".into()][..])
    );
    // A cache count the reply did not report could have been charged at a
    // rate other than the input's, so the cost is unknown, not a guess.
    assert_eq!(tiered.cost(&usage(800, 50, None, Some(100))), None);
    assert_eq!(tiered.cost(&usage(800, 50, Some(500), None)), None);
    // Where writes cost the same as input, an unreported count changes
    // nothing.
    let same = catalogue.find("test", "same-write").unwrap();
    assert_eq!(
        same.cost(&usage(100, 10, Some(50), None)),
        Some(picodollars(1.0, 50) + picodollars(0.1, 50) + picodollars(4.0, 10))
    );
    // Counts that do not fit the input are not priced.
    assert_eq!(tiered.cost(&usage(100, 0, Some(90), Some(20))), None);
    // A price the catalogue lacks is unknown, even for one token.
    let missing = Catalogue::parse(
        r#"{"format":1,"models":[{"provider":"test","id":"m","prices":{"input":1,"output":2,
            "source":"https://example.com/p","checked":"2026-01-01"}}]}"#,
    )
    .unwrap();
    let model = missing.find("test", "m").unwrap();
    assert_eq!(
        model.cost(&usage(10, 1, Some(0), Some(0))),
        Some(picodollars(1.0, 10) + picodollars(2.0, 1))
    );
    assert_eq!(model.cost(&usage(10, 1, Some(1), Some(0))), None);
    assert_eq!(model.cost(&usage(10, 1, Some(0), Some(1))), None);
    // A cost too large to hold is unknown.
    assert_eq!(tiered.cost(&usage(0, u64::MAX, Some(0), Some(0))), None);
}

#[test]
fn lookups_match_the_provider_and_an_id_or_alias() {
    let catalogue = test();
    assert_eq!(
        catalogue.find("test", "tiered-2026-01-01").unwrap().id,
        "tiered"
    );
    assert!(catalogue.find("other", "tiered").unwrap().prices.is_none());
    assert!(catalogue.find("test", "unknown").is_none());
    assert!(catalogue.find("unknown", "tiered").is_none());
}

#[test]
fn reasoning_levels_are_listed_with_their_source() {
    let catalogue = Catalogue::parse(
        r#"{"format":1,"models":[
          {"provider":"test","id":"adaptive","reasoning":{
            "levels":["off","low","medium","high","xhigh","max"],"default":"off",
            "thinking":"adaptive","source":"https://example.com/thinking","checked":"2026-01-03"}},
          {"provider":"test","id":"budget","reasoning":{
            "levels":["off","low","medium","high"],"thinking":"budget",
            "source":"https://example.com/thinking","checked":"2026-01-03"}},
          {"provider":"test","id":"effort","reasoning":{
            "levels":["minimal","low","medium"],"default":"low",
            "source":"https://example.com/effort","checked":"2026-01-04"}},
          {"provider":"test","id":"plain","reasoning":{
            "levels":[],"source":"https://example.com/plain","checked":"2026-01-05"}},
          {"provider":"test","id":"unknown"}
        ]}"#,
    )
    .unwrap();
    let reasoning = |id| catalogue.find("test", id).unwrap().reasoning.as_ref();
    let adaptive = reasoning("adaptive").unwrap();
    assert_eq!(
        adaptive.levels,
        [
            Level::Off,
            Level::Low,
            Level::Medium,
            Level::High,
            Level::Xhigh,
            Level::Max
        ]
    );
    assert_eq!(adaptive.default, Some(Level::Off));
    assert_eq!(adaptive.thinking, Some(Thinking::Adaptive));
    assert_eq!(
        adaptive.source,
        Source {
            url: "https://example.com/thinking".into(),
            checked: "2026-01-03".into(),
        }
    );
    assert_eq!(
        reasoning("budget").unwrap().thinking,
        Some(Thinking::Budget)
    );
    assert_eq!(reasoning("budget").unwrap().default, None);
    let effort = reasoning("effort").unwrap();
    assert_eq!(effort.levels, [Level::Minimal, Level::Low, Level::Medium]);
    assert_eq!(effort.default, Some(Level::Low));
    assert_eq!(effort.thinking, None);
    // A model without reasoning levels says so; one the catalogue says
    // nothing about is unknown.
    assert!(reasoning("plain").unwrap().levels.is_empty());
    assert!(reasoning("unknown").is_none());
}

#[test]
fn a_newer_catalogue_format_is_refused() {
    let newer = r#"{"format": 2, "models": "a shape this version cannot read"}"#;
    let error = Catalogue::parse(newer).unwrap_err();
    assert_eq!(error, Error::Newer { format: 2 });
    assert_eq!(
        error.to_string(),
        "it uses catalogue format 2, newer than this version's format 1"
    );
}

#[test]
fn malformed_catalogues_are_refused() {
    let model = |fields: &str| format!(r#"{{"format":1,"models":[{{{fields}}}]}}"#);
    let prices = |rates: &str| {
        model(&format!(
            r#""provider":"test","id":"m","prices":{{{rates},
               "source":"https://example.com/p","checked":"2026-01-01"}}"#
        ))
    };
    let reasoning = |fields: &str| {
        model(&format!(
            r#""provider":"test","id":"m","reasoning":{{{fields},
               "source":"https://example.com/r","checked":"2026-01-01"}}"#
        ))
    };
    let cases = [
        "not json".to_owned(),
        r#"{"models":[]}"#.to_owned(),
        r#"{"format":0,"models":[]}"#.to_owned(),
        model(r#""provider":"test""#),
        model(r#""provider":"","id":"m""#),
        model(r#""provider":"test","id":"m","context_window":0"#),
        model(r#""provider":"test","id":"m","unknown_field":1"#),
        model(r#""provider":"test","id":"m","input":["text","smell"]"#),
        model(r#""provider":"test","id":"m","context_window":5"#),
        model(
            r#""provider":"test","id":"m","context_window":5,
               "limits":{"source":"http://example.com","checked":"2026-01-01"}"#,
        ),
        model(
            r#""provider":"test","id":"m","context_window":5,
               "limits":{"source":"https://example.com","checked":"01/01/2026"}"#,
        ),
        prices(r#""input":-1,"output":2"#),
        prices(r#""input":0.0000001,"output":2"#),
        prices(r#""input":1,"output":2,"cache_write_minutes":5"#),
        prices(r#""input":1,"output":2,"tiers":[{"above":10,"input":1},{"above":5,"input":1}]"#),
        prices(r#""input":1,"output":2,"tiers":[{"above":0,"input":1}]"#),
        r#"{"format":1,"models":[{"provider":"t","id":"a"},{"provider":"t","id":"b","aliases":["a"]}]}"#
            .to_owned(),
        reasoning(r#""levels":["extreme"]"#),
        reasoning(r#""levels":["high","low"]"#),
        reasoning(r#""levels":["low","low"]"#),
        reasoning(r#""levels":["low","high"],"default":"medium""#),
        reasoning(r#""levels":[],"default":"off""#),
        reasoning(r#""levels":[],"thinking":"adaptive""#),
        reasoning(r#""levels":["low"],"thinking":"sometimes""#),
        model(r#""provider":"test","id":"m","reasoning":{"levels":["low"]}"#),
        model(
            r#""provider":"test","id":"m",
               "reasoning":{"levels":["low"],"source":"http://example.com","checked":"2026-01-01"}"#,
        ),
    ];
    for case in cases {
        assert!(
            matches!(Catalogue::parse(&case), Err(Error::Invalid(_))),
            "{case}"
        );
    }
}

/// Models whose documentation, when checked, named no reasoning levels.
const UNDOCUMENTED: [&str; 4] = [
    "openai:gpt-6.2-astra",
    "openai:gpt-6.2-sol",
    "openai:gpt-4o",
    "openai:gpt-4o-mini",
];

/// Every bundled entry is complete and well formed, and its numbers come
/// from the provider's own documentation, with the date they were
/// checked.
#[test]
fn every_bundled_entry_is_complete_with_its_sources() {
    let catalogue = bundled().expect("the bundled catalogue parses");
    assert!(!catalogue.models.is_empty());
    for model in &catalogue.models {
        let name = format!("{}:{}", model.provider, model.id);
        let official = match model.provider.as_str() {
            "anthropic" => "https://platform.claude.com/docs/",
            "openai" => "https://developers.openai.com/api/docs/",
            other => panic!("{name}: no built-in provider is named {other}"),
        };
        assert!(model.context_window.is_some(), "{name}");
        assert!(model.max_output.is_some(), "{name}");
        assert!(
            model
                .input
                .as_ref()
                .is_some_and(|kinds| kinds.contains(&"text".into())),
            "{name}"
        );
        let limits = model.limits.as_ref().expect(&name);
        assert!(limits.url.starts_with(official), "{name}: {}", limits.url);
        let prices = model.prices.as_ref().expect(&name);
        assert!(
            prices.source.url.starts_with(official),
            "{name}: {}",
            prices.source.url
        );
        for rates in std::iter::once(&prices.base).chain(prices.tiers.iter().map(|t| &t.rates)) {
            assert!(rates.input.is_some() && rates.output.is_some(), "{name}");
        }
        // A cache write is priced for the lifetime Axio asks for: 5 minutes
        // on Anthropic, which charges every write, and 30 minutes on OpenAI.
        let minutes = match model.provider.as_str() {
            "anthropic" => 5,
            _ => 30,
        };
        if let Some(written) = prices.cache_write_minutes {
            assert_eq!(written, minutes, "{name}");
        }
        // The reasoning levels come from the provider's documentation too,
        // except for the models whose pages name none.
        match &model.reasoning {
            None => assert!(UNDOCUMENTED.contains(&name.as_str()), "{name}"),
            Some(reasoning) => {
                assert!(!UNDOCUMENTED.contains(&name.as_str()), "{name}");
                assert!(
                    reasoning.source.url.starts_with(official),
                    "{name}: {}",
                    reasoning.source.url
                );
                // A level reaches an Anthropic model only as its way of
                // thinking takes it, so the catalogue must say which.
                let thinks = model.provider == "anthropic" && !reasoning.levels.is_empty();
                assert_eq!(reasoning.thinking.is_some(), thinks, "{name}");
            }
        }
        if model.provider == "anthropic" {
            assert!(prices.base.cache_write.is_some(), "{name}");
            assert!(prices.base.cache_read.is_some(), "{name}");
            assert_eq!(prices.cache_write_minutes, Some(5), "{name}");
        }
    }
}

#[test]
fn the_compaction_threshold_leaves_room_for_a_reply_and_a_tenth_for_error() {
    let catalogue = test();
    // The window less a reply of up to 32,000 tokens, the model's output
    // limit, is 368,000, over the input limit of 300,000, which applies;
    // nine tenths of it is the threshold.
    let tiered = catalogue.find("test", "tiered").unwrap();
    assert_eq!(tiered.threshold(32_768), Some(270_000));
    // A smaller reply leaves the input limit in charge.
    assert_eq!(tiered.threshold(1_000), Some(270_000));
    // Without an input limit, the room is the window less the reply: the
    // model's output limit or the reply Axio asks for, whichever is less.
    let mut open = tiered.clone();
    open.max_input = None;
    assert_eq!(open.threshold(32_768), Some((400_000 - 32_000) * 9 / 10));
    assert_eq!(open.threshold(16_000), Some((400_000 - 16_000) * 9 / 10));
    open.max_output = None;
    assert_eq!(open.threshold(32_768), Some((400_000 - 32_768) * 9 / 10));
    // No window, no threshold; nor one with no room left.
    assert_eq!(
        catalogue.find("test", "bare").unwrap().threshold(32_768),
        None
    );
    let mut cramped = open.clone();
    cramped.context_window = Some(32_000);
    assert_eq!(cramped.threshold(32_768), None);
    // Every bundled model has one, below its window less the reply.
    for model in &bundled().unwrap().models {
        let threshold = model.threshold(32_768).expect(&model.id);
        let window = model.context_window.unwrap();
        assert!(threshold + 32_768.min(model.max_output.unwrap()) < window);
        assert!(threshold <= model.max_input.unwrap_or(window));
    }
}
