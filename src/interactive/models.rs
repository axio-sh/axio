//! The `/model` picker and what `/model ID` accepts: the models of the
//! bundled registry for the built-in providers, then those the user's
//! endpoints list, each with what is known of its window, prices and
//! reasoning levels and whether its key is missing. `axio models` lists
//! the same rows. The caller checks credential availability offline.

use axio_runtime::models::Model;
use axio_runtime::reasoning::Level;
use axio_runtime::settings::Endpoint;
use axio_term::{Key, KeyCode, Modifiers, Style};

use super::{BOLD, CHOSEN, DIM};

#[cfg(test)]
mod tests;

/// One model the session can choose.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Row {
    /// What the model setting takes: `openai:ID`, `anthropic:ID` or
    /// `NAME:ID` for an endpoint.
    pub(crate) spec: String,
    /// `openai`, `anthropic` or the endpoint's name.
    pub(crate) provider: String,
    pub(crate) id: String,
    pub(crate) aliases: Vec<String>,
    pub(crate) window: Option<u64>,
    /// Picodollars per input and output token, when both are known.
    pub(crate) prices: Option<(u64, u64)>,
    pub(crate) levels: Option<Vec<Level>>,
    /// The variable its key comes from, if it takes one.
    pub(crate) key: Option<String>,
    /// Whether that variable is set, or no key is needed.
    pub(crate) key_set: bool,
    /// Its window, prices and reasoning levels, where known.
    pub(crate) details: String,
    /// `local`, or the variable its key needs.
    pub(crate) note: Option<String>,
}

/// What a key does in the picker.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Action {
    Stay,
    /// Use this model for the rest of the session.
    Use(String),
    /// Use it, and save it as the default in the user's settings.
    Save(String),
}

/// The providers the registry may list that Axio can send requests to.
const BUILT_IN: [&str; 3] = ["openai", "anthropic", "opencode-go"];
const HINT: &str = "Enter use · Ctrl+S save as default · Esc close";
const SHORT_HINT: &str = "Enter use · Ctrl+S default · Esc close";
/// What a model outside the registry and the endpoints' lists shows.
const UNLISTED: &str = "unlisted";

/// The models the session can choose: the user's `endpoints`, then
/// `models` from the registry for the built-in providers. `key_variable`
/// names the variable a built-in provider's key comes from, and `set`
/// says whether a variable is set.
pub(crate) fn rows(
    models: &[Model],
    endpoints: &[Endpoint],
    key_variable: &dyn Fn(&str) -> Option<&'static str>,
    set: &dyn Fn(&str) -> bool,
    saved: &dyn Fn(&str) -> bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for endpoint in endpoints {
        let key_set = endpoint.key_variable.as_deref().is_none_or(set);
        let note = if endpoint.local {
            Some("local".to_owned())
        } else {
            endpoint
                .key_variable
                .as_deref()
                .filter(|_| !key_set)
                .map(|variable| needs(variable, &endpoint.name))
        };
        for id in &endpoint.models {
            let window = endpoint.window(id);
            let mut details = vec!["endpoint".to_owned()];
            details.extend(window.map(|window| format!("{} window", tokens(window))));
            details.extend(endpoint.reasoning.as_deref().map(reasoning));
            rows.push(Row {
                spec: format!("{}:{id}", endpoint.name),
                provider: endpoint.name.clone(),
                id: id.clone(),
                aliases: Vec::new(),
                window,
                prices: None,
                levels: endpoint.reasoning.clone(),
                key: endpoint.key_variable.clone(),
                key_set,
                details: details.join(" · "),
                note: note.clone(),
            });
        }
    }
    let mut available = std::collections::HashMap::new();
    for model in models
        .iter()
        .filter(|model| BUILT_IN.contains(&model.provider.as_str()))
    {
        let mut details = Vec::new();
        details.extend(
            model
                .context_window
                .map(|window| format!("{} window", tokens(window))),
        );
        let prices = model
            .prices
            .as_ref()
            .and_then(|prices| Some((prices.base.input?, prices.base.output?)));
        if let Some((input, output)) = prices {
            details.push(format!(
                "{} in, {} out per 1M tokens",
                dollars(input),
                dollars(output)
            ));
        }
        details.extend(
            model
                .reasoning
                .as_ref()
                .map(|known| reasoning(&known.levels)),
        );
        let key = key_variable(&model.provider);
        let key_set = key.is_none_or(set)
            || *available
                .entry(&model.provider)
                .or_insert_with(|| saved(&model.provider));
        rows.push(Row {
            spec: format!("{}:{}", model.provider, model.id),
            provider: model.provider.clone(),
            id: model.id.clone(),
            aliases: model.aliases.clone(),
            window: model.context_window,
            prices,
            levels: model.reasoning.as_ref().map(|known| known.levels.clone()),
            key: key.map(str::to_owned),
            key_set,
            details: details.join(" · "),
            note: key
                .filter(|_| !key_set)
                .map(|variable| needs(variable, &model.provider)),
        });
    }
    rows
}

/// What a row whose key `variable` is missing says: a built-in
/// provider's official key can also be saved with `axio auth`.
pub(crate) fn needs(variable: &str, provider: &str) -> String {
    if BUILT_IN.contains(&provider) && variable != crate::provider::DEV_KEY_VARIABLE {
        format!("needs {variable} or axio auth set {provider}")
    } else {
        format!("needs {variable}")
    }
}

/// Adds the model `spec` in use when no row lists it, such as an id
/// named with its provider. Nothing about it is known, so it takes only
/// the key state of another row of its provider, without reading keys.
pub(crate) fn with_active(rows: &mut Vec<Row>, spec: &str) {
    if rows.iter().any(|row| row.spec == spec) {
        return;
    }
    let Some((provider, id)) = spec.split_once(':') else {
        return;
    };
    let sibling = rows.iter().find(|row| row.provider == provider);
    let row = Row {
        spec: spec.to_owned(),
        provider: provider.to_owned(),
        id: id.to_owned(),
        aliases: Vec::new(),
        window: None,
        prices: None,
        levels: None,
        key: sibling.and_then(|row| row.key.clone()),
        key_set: sibling.is_none_or(|row| row.key_set),
        details: UNLISTED.to_owned(),
        note: sibling.and_then(|row| row.note.clone()),
    };
    rows.push(row);
}

/// Puts the model in use, `active`, first, then the rows ready to use,
/// then those that need a key, each in its listed order. An `active`
/// model no row lists is added.
pub(crate) fn order(rows: &mut Vec<Row>, active: Option<&str>) {
    if let Some(active) = active {
        with_active(rows, active);
    }
    rows.sort_by_key(|row| (Some(row.spec.as_str()) != active, !row.key_set));
}

/// `segments` cut to `width` characters, ending with `…` where cut.
fn fit(segments: Vec<(String, Style)>, width: usize) -> Vec<(String, Style)> {
    let total: usize = segments.iter().map(|(text, _)| text.chars().count()).sum();
    if total <= width {
        return segments;
    }
    let mut room = width.saturating_sub(1);
    let mut out = Vec::new();
    for (text, style) in segments {
        let count = text.chars().count();
        if count <= room {
            room -= count;
            out.push((text, style));
            continue;
        }
        let mut cut: String = text.chars().take(room).collect();
        cut.push('…');
        out.push((cut, style));
        break;
    }
    out
}

/// A model's reasoning levels, in a few words.
fn reasoning(levels: &[Level]) -> String {
    match levels {
        [] => "no reasoning levels".into(),
        [only] => format!("reasoning {only}"),
        [first, .., last] => format!("reasoning {first} to {last}"),
    }
}

/// The rows whose spec holds every word of `query`, ignoring case.
pub(crate) fn filter(rows: &[Row], query: &str) -> Vec<usize> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    rows.iter()
        .enumerate()
        .filter(|(_, row)| {
            let spec = row.spec.to_lowercase();
            words.iter().all(|word| spec.contains(word.as_str()))
        })
        .map(|(index, _)| index)
        .collect()
}

/// The spec `/model TEXT` chooses: a row's spec, alias or id, a part of
/// one that only one row has, or any id given with a built-in provider or
/// one of the user's `endpoints`, which choosing it then checks. An error
/// is one line naming the candidates.
pub(super) fn resolve(rows: &[Row], text: &str, endpoints: &[&str]) -> Result<String, String> {
    if let Some(row) = rows.iter().find(|row| row.spec == text) {
        return Ok(row.spec.clone());
    }
    let named: Vec<&Row> = rows
        .iter()
        .filter(|row| row.id == text || row.aliases.iter().any(|alias| alias == text))
        .collect();
    if let [row] = named[..] {
        return Ok(row.spec.clone());
    }
    if let Some((provider, id)) = text.split_once(':')
        && !id.is_empty()
        && (BUILT_IN.contains(&provider) || endpoints.contains(&provider))
    {
        return Ok(text.to_owned());
    }
    let found: Vec<&Row> = if named.is_empty() {
        filter(rows, text)
            .into_iter()
            .map(|index| &rows[index])
            .collect()
    } else {
        named
    };
    match &found[..] {
        [row] => Ok(row.spec.clone()),
        [] => Err(format!(
            "No model Axio knows matches {text}. To use another, name its provider, such as \
             openai:{text}."
        )),
        found => {
            let specs: Vec<&str> = found.iter().take(5).map(|row| row.spec.as_str()).collect();
            let listed = match &specs[..] {
                [rest @ .., last] if found.len() <= 5 => {
                    format!("{} and {last}", rest.join(", "))
                }
                specs => format!("{}…", specs.join(", ")),
            };
            Err(format!(
                "{text} matches {} models: {listed}. Give more of the id, or choose with /model.",
                found.len()
            ))
        }
    }
}

/// A token count as the picker shows it, such as `400K` or `1M`.
pub(crate) fn tokens(count: u64) -> String {
    match count {
        1_000_000.. => format!("{}M", trimmed(count as f64 / 1e6, 1)),
        1_000.. => format!("{}K", count / 1_000),
        _ => count.to_string(),
    }
}

/// A price in picodollars per token as dollars per million tokens.
pub(crate) fn dollars(picodollars: u64) -> String {
    format!("${}", trimmed(picodollars as f64 / 1e6, 6))
}

/// `value` with at most `places` decimals and no trailing zeros.
fn trimmed(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

/// The picker's state.
pub(super) struct Picker {
    rows: Vec<Row>,
    query: String,
    /// The rows the query keeps, by index.
    shown: Vec<usize>,
    /// The highlighted one of `shown`.
    picked: usize,
    current: Option<String>,
}

impl Picker {
    /// A picker over `rows` with the model in use, `current`, first and
    /// picked, then the models ready to use.
    pub(super) fn new(mut rows: Vec<Row>, current: Option<String>) -> Picker {
        order(&mut rows, current.as_deref());
        let shown: Vec<usize> = (0..rows.len()).collect();
        let picked = current
            .as_ref()
            .and_then(|current| rows.iter().position(|row| &row.spec == current))
            .unwrap_or(0);
        Picker {
            rows,
            query: String::new(),
            shown,
            picked,
            current,
        }
    }

    pub(super) fn key(&mut self, key: Key) -> Action {
        let plain = key.mods.without(Modifiers::SHIFT).is_empty();
        match key.code {
            KeyCode::Up => self.picked = self.picked.saturating_sub(1),
            KeyCode::Down => {
                self.picked = (self.picked + 1).min(self.shown.len().saturating_sub(1));
            }
            KeyCode::Enter if plain => {
                if let Some(spec) = self.picked() {
                    return Action::Use(spec.to_owned());
                }
            }
            KeyCode::Char('s') if key.mods == Modifiers::CTRL => {
                if let Some(spec) = self.picked() {
                    return Action::Save(spec.to_owned());
                }
            }
            KeyCode::Backspace => {
                if self.query.pop().is_some() {
                    self.refilter();
                }
            }
            KeyCode::Char(c) if plain && !c.is_control() => {
                self.query.push(c);
                self.refilter();
            }
            _ => {}
        }
        Action::Stay
    }

    /// Filters again, keeping the highlighted row when the query keeps it.
    fn refilter(&mut self) {
        let before = self.shown.get(self.picked).copied();
        self.shown = filter(&self.rows, &self.query);
        self.picked = before
            .and_then(|row| self.shown.iter().position(|shown| *shown == row))
            .unwrap_or(0);
    }

    /// The highlighted row's spec.
    pub(super) fn picked(&self) -> Option<&str> {
        let index = *self.shown.get(self.picked)?;
        Some(&self.rows[index].spec)
    }

    /// The picker's rows, keeping to `space` rows: a heading, the query,
    /// the rows that fit around the highlighted one and the keys.
    #[cfg(test)]
    pub(super) fn lines(&self, space: usize) -> Vec<Vec<(String, Style)>> {
        self.lines_within(space, usize::MAX)
    }

    /// The visible rows within `width` columns. A narrow window drops the
    /// column alignment, then cuts each row's end.
    pub(super) fn lines_within(&self, space: usize, width: usize) -> Vec<Vec<(String, Style)>> {
        self.unfitted(space, width)
            .into_iter()
            .map(|line| fit(line, width))
            .collect()
    }

    fn unfitted(&self, space: usize, width: usize) -> Vec<Vec<(String, Style)>> {
        let heading = if self.query.is_empty() {
            "Choose a model · type to filter".to_owned()
        } else {
            format!("Choose a model · {}", self.query)
        };
        let mut out = vec![vec![(heading, BOLD)]];
        if self.shown.is_empty() {
            out.push(vec![(
                format!(
                    "No model matches {}. Backspace widens the search.",
                    self.query
                ),
                Style::PLAIN,
            )]);
            out.push(vec![("Esc close".into(), DIM)]);
            return out;
        }
        let room = space.saturating_sub(2).max(1);
        let first = self.picked.saturating_sub(room - 1);
        let longest = self
            .shown
            .iter()
            .map(|&index| self.rows[index].spec.chars().count())
            .max()
            .unwrap_or(0);
        // Aligning the facts is worth it only while they keep some room.
        let column = if longest.saturating_add(24) <= width {
            longest
        } else {
            0
        };
        for (place, &index) in self.shown.iter().enumerate().skip(first).take(room) {
            let row = &self.rows[index];
            let style = if place == self.picked {
                CHOSEN
            } else {
                Style::PLAIN
            };
            // Whether it is in use or needs a key matters more than the
            // details, which a narrow window cuts first.
            let mut facts: Vec<&str> = Vec::new();
            let mut room = width.saturating_sub(column.max(axio_term::width(&row.spec)) + 4);
            let mut gap = "  ";
            if self.current.as_deref() == Some(&row.spec) {
                if room < 7 {
                    gap = " ";
                    facts.push("in use");
                } else {
                    facts.push("current");
                }
                room = room.saturating_sub(10);
            }
            if let Some(note) = row.note.as_deref() {
                let short = note
                    .split_once(" or axio auth set ")
                    .map_or(note, |(key, _)| key);
                facts.push(if axio_term::width(note) <= room {
                    note
                } else if axio_term::width(short) <= room || row.key_set {
                    short
                } else {
                    "needs key"
                });
            }
            if !row.details.is_empty() && facts.last().is_none_or(|fact| room >= fact.len() + 7) {
                facts.push(&row.details);
            }
            out.push(vec![
                (format!("  {:column$}", row.spec), style),
                (format!("{gap}{}", facts.join(" · ")), DIM),
            ]);
        }
        let hint = if HINT.chars().count() <= width {
            HINT
        } else {
            SHORT_HINT
        };
        out.push(vec![(hint.into(), DIM)]);
        out
    }
}
