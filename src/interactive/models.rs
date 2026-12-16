//! The `/model` picker and what `/model ID` accepts: the models of the
//! bundled registry for the built-in providers, then those the user's
//! endpoints list, each with what is known of its window, prices and
//! reasoning levels and whether its key is missing. `axio models` lists
//! the same rows. The caller checks credential availability offline.

use axio_runtime::models::Model;
use axio_runtime::reasoning::Level;
use axio_runtime::settings::Endpoint;
use axio_term::{Colour, Key, KeyCode, Modifiers, Style, width as cells};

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
    /// Whether a key is present locally or no key is needed.
    pub(crate) key_set: bool,
    pub(crate) saved_key: bool,
    /// Its window, prices and reasoning levels, where known.
    pub(crate) details: String,
    /// `local`, or the variable its key needs.
    pub(crate) note: Option<String>,
}

/// What a key does in the picker.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Action {
    Stay,
    Connect(String),
    /// Use this model for the rest of the session.
    Use(String),
    /// Use it, and save it as the default in the user's settings.
    Save(String),
}

/// The providers the registry may list that Axio can send requests to.
use axio_runtime::credentials::PROVIDERS as BUILT_IN;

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
        let conflict = endpoint.name == "chatgpt";
        let key_set = !conflict && endpoint.key_variable.as_deref().is_none_or(set);
        let note = if conflict {
            Some("rename the custom endpoint named chatgpt".to_owned())
        } else if endpoint.local && key_set {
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
                saved_key: false,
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
        let configured = key.is_none_or(set);
        let saved_key = !configured
            && *available
                .entry(&model.provider)
                .or_insert_with(|| saved(&model.provider));
        let key_set = configured || saved_key;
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
            saved_key,
            details: details.join(" · "),
            note: key
                .filter(|_| !key_set)
                .map(|variable| needs(variable, &model.provider)),
        });
    }
    rows
}

/// Only a verified, active account supplies plan models. A failed lookup
/// must leave API key models available and must never open a browser.
pub(crate) fn add_plan(rows: &mut Vec<Row>) {
    if rows.iter().any(|row| row.provider == "chatgpt") {
        return;
    }
    let Ok(choices) =
        crate::saved::chatgpt().and_then(|store| store.models().map_err(str::to_owned))
    else {
        return;
    };
    rows.extend(choices.into_iter().map(plan_row));
}

fn plan_row((id, label): (String, String)) -> Row {
    Row {
        spec: format!("chatgpt:{id}"),
        provider: "chatgpt".into(),
        id,
        aliases: Vec::new(),
        window: None,
        prices: None,
        levels: None,
        key: None,
        key_set: true,
        saved_key: false,
        details: format!("{label} · Using ChatGPT plan"),
        note: None,
    }
}

/// What a row whose key `variable` is missing says: a built-in
/// provider's official key can also be saved with `axio auth`.
pub(crate) fn needs(variable: &str, provider: &str) -> String {
    if BUILT_IN.contains(&provider) && variable != crate::provider::DEV_KEY_VARIABLE {
        format!(
            "needs {variable} or {} auth set {provider}",
            crate::launcher::name()
        )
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
        key_set: provider != "chatgpt" && sibling.is_none_or(|row| row.key_set),
        saved_key: sibling.is_some_and(|row| row.saved_key),
        details: UNLISTED.to_owned(),
        note: if provider == "chatgpt" {
            Some(crate::launcher::hint("check axio auth login chatgpt").into_owned())
        } else {
            sibling.and_then(|row| row.note.clone())
        },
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
    let total: usize = segments.iter().map(|(text, _)| cells(text)).sum();
    if total <= width {
        return segments;
    }
    let mut room = width.saturating_sub(1);
    let mut out = Vec::new();
    for (text, style) in segments {
        let count = cells(&text);
        if count <= room {
            room -= count;
            out.push((text, style));
            continue;
        }
        let mut cut = String::new();
        for c in text.chars() {
            let mut buf = [0; 4];
            let n = cells(c.encode_utf8(&mut buf));
            if n > room {
                break;
            }
            room -= n;
            cut.push(c);
        }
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
/// is one line naming the candidates, or refusing an unknown provider as
/// a launch does.
pub(super) fn resolve(rows: &[Row], text: &str, endpoints: &[&str]) -> Result<String, String> {
    if text.contains(':') {
        return crate::provider::route_with(text, "/model", |name| endpoints.contains(&name))
            .map(|route| route.spec());
    }
    // Signing in must not change the billing route of a short model name.
    let named: Vec<&Row> = rows
        .iter()
        .filter(|row| row.provider != "chatgpt")
        .filter(|row| row.id == text || row.aliases.iter().any(|alias| alias == text))
        .collect();
    if let [row] = named[..] {
        return Ok(row.spec.clone());
    }
    let found: Vec<&Row> = if named.is_empty() {
        let (plan, other): (Vec<_>, Vec<_>) = filter(rows, text)
            .into_iter()
            .map(|index| &rows[index])
            .partition(|row| row.provider == "chatgpt");
        if !plan.is_empty() && (other.is_empty() || plan.iter().any(|row| row.id == text)) {
            return Err("To use your ChatGPT plan, choose a listed chatgpt:ID with /model.".into());
        }
        other
    } else {
        named
    };
    match &found[..] {
        [row] => Ok(row.spec.clone()),
        [] => Err(format!(
            "No model Axio knows matches {text}. To use another, name its provider, such \
             as openai:{text}."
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

pub(super) fn registry_notice(named: &str) -> Option<String> {
    // Plan models come from the account and have no API price.
    if named.starts_with("chatgpt:") {
        return None;
    }
    Some(format!(
        "The model registry does not know {named}, so its context window and \
         prices are unknown."
    ))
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Section {
    Authenticated,
    Local,
    NoKey,
    Missing,
    Unavailable,
}

impl Section {
    fn of(row: &Row) -> Self {
        if row.provider == "chatgpt" {
            if row.key_set {
                Self::Authenticated
            } else {
                Self::Unavailable
            }
        } else if !row.key_set {
            Self::Missing
        } else if row.note.as_deref() == Some("local") {
            Self::Local
        } else if row.key.is_none() {
            Self::NoKey
        } else {
            Self::Authenticated
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::Authenticated => "Authenticated",
            Self::Local => "Local",
            Self::NoKey => "No key required",
            Self::Missing => "Needs a key",
            Self::Unavailable => "Unavailable",
        }
    }
}

struct Group {
    name: String,
    section: Section,
    indices: Vec<usize>,
    picked: usize,
}

type Line = Vec<(String, Style)>;
const ACCENT: Style = Style::PLAIN.fg(Colour::Cyan).bold();
const TWO_PANES: usize = 60;

/// Group indices and search strings are built once, outside the paint loop.
pub(super) struct Picker {
    rows: Vec<Row>,
    search: Vec<String>,
    groups: Vec<Group>,
    at: usize,
    models: bool,
    query: String,
    current: Option<String>,
    remembered: std::collections::HashMap<String, usize>,
    entry: Option<crate::auth::Entry>,
    // Keep swallowing late input after a timeout or invalid paste.
    blocked: Option<&'static str>,
    pub(super) message: Option<&'static str>,
}

impl Picker {
    pub(super) fn new(mut rows: Vec<Row>, current: Option<String>) -> Self {
        order(&mut rows, current.as_deref());
        let search = rows
            .iter()
            .map(|r| format!("{} {}", r.spec, r.aliases.join(" ")).to_lowercase())
            .collect();
        let mut this = Self {
            rows,
            search,
            groups: vec![],
            at: 0,
            models: current.is_some(),
            query: String::new(),
            current,
            remembered: Default::default(),
            entry: None,
            blocked: None,
            message: None,
        };
        this.refilter();
        if let Some(active) = &this.current
            && let Some(index) = this
                .groups
                .iter()
                .position(|g| g.indices.iter().any(|&i| this.rows[i].spec == *active))
        {
            this.at = index;
        }
        this
    }

    /// Select the configured model without marking it as already in use.
    pub(super) fn suggest(&mut self, spec: &str) {
        if let Some(index) = self.rows.iter().position(|row| row.spec == spec) {
            let name = self.rows[index].provider.clone();
            self.remembered.insert(name.clone(), index);
            self.refilter();
            self.providers(&name);
        }
    }

    pub(super) fn providers(&mut self, name: &str) -> bool {
        self.models = false;
        if name.is_empty() {
            return true;
        }
        let Some(at) = self
            .groups
            .iter()
            .position(|g| g.name.eq_ignore_ascii_case(name))
        else {
            return false;
        };
        self.at = at;
        true
    }

    fn refilter(&mut self) {
        let previous = self.groups.get(self.at).map(|g| g.name.clone());
        let words: Vec<_> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.groups.clear();
        let mut positions = std::collections::HashMap::new();
        for (i, row) in self.rows.iter().enumerate() {
            if !words.iter().all(|w| self.search[i].contains(w)) {
                continue;
            }
            let index = *positions.entry(&row.provider).or_insert_with(|| {
                self.groups.push(Group {
                    name: row.provider.clone(),
                    section: Section::of(row),
                    indices: vec![],
                    picked: 0,
                });
                self.groups.len() - 1
            });
            let g = &mut self.groups[index];
            if self.remembered.get(&g.name) == Some(&i) {
                g.picked = g.indices.len();
            }
            g.indices.push(i);
        }
        self.groups.sort_by_key(|g| g.section);
        self.at = self
            .groups
            .iter()
            .position(|g| Some(&g.name) == previous.as_ref())
            .unwrap_or(0);
    }

    fn selected(&self) -> Option<&Row> {
        let group = self.groups.get(self.at)?;
        self.rows.get(group.indices[group.picked])
    }

    #[cfg(test)]
    pub(super) fn picked(&self) -> Option<&str> {
        self.selected().map(|r| r.spec.as_str())
    }

    // A key pasted before the hidden prompt must not appear as a failed search.
    pub(super) fn paste_search(&mut self, text: &str) {
        let previous = self.query.clone();
        self.paste(text);
        if self.groups.is_empty() {
            self.query = previous;
            self.refilter();
            self.models = false;
            self.message = Some("Paste ignored · press Enter before adding a key");
        }
    }

    pub(super) fn paste(&mut self, text: &str) {
        let left = 128usize.saturating_sub(self.query.chars().count());
        self.query
            .extend(text.chars().filter(|c| !c.is_control()).take(left));
        self.models = true;
        self.message = None;
        self.refilter();
    }

    pub(super) fn connect(&mut self, name: &str) {
        match crate::auth::Entry::new(name) {
            Ok(entry) => self.entry = Some(entry),
            Err(message) => self.blocked = Some(message),
        }
    }

    pub(super) fn hidden(&self) -> bool {
        self.entry.is_some() || self.blocked.is_some()
    }

    pub(super) fn expire(&mut self) {
        if self.entry.as_ref().is_some_and(crate::auth::Entry::expired) {
            self.entry = None;
            self.blocked = Some("Key entry timed out. Nothing was saved.");
        }
    }

    /// Stop processing the current input batch when leaving hidden entry.
    pub(super) fn hidden_input(&mut self, event: axio_term::Event) -> bool {
        use crate::auth::Progress;
        if let Some(entry) = &mut self.entry {
            let progress = entry.input(event);
            if progress == Progress::Pending {
                return false;
            }
            self.entry = None;
            match progress {
                Progress::Saved => {
                    let name = self.groups[self.at].name.clone();
                    self.connected(&name);
                }
                Progress::Cancelled => self.message = Some("Cancelled · no key saved"),
                Progress::Failed(msg) => self.blocked = Some(msg),
                Progress::Pending => unreachable!(),
            }
            return true;
        }
        if let axio_term::Event::Key(key) = event
            && (key.code == KeyCode::Escape || key == Key::ctrl('c'))
        {
            self.blocked = None;
            return true;
        }
        false
    }

    pub(super) fn connected(&mut self, name: &str) {
        for row in self.rows.iter_mut().filter(|r| r.provider == name) {
            row.key_set = true;
            row.saved_key = true;
            row.note = None;
        }
        self.refilter();
        self.models = true;
        self.message = Some("Key saved · access unchecked · choose a model");
    }

    pub(super) fn key(&mut self, key: Key) -> Action {
        self.message = None;
        let plain = key.mods.without(Modifiers::SHIFT).is_empty();
        let save = key == Key::ctrl('s');
        match key.code {
            KeyCode::Left => self.models = false,
            KeyCode::Right => self.models = true,
            KeyCode::Tab => self.models = !self.models,
            KeyCode::Backspace => {
                if self.query.pop().is_some() {
                    self.refilter();
                }
            }
            KeyCode::Char('u') if key == Key::ctrl('u') => {
                self.query.clear();
                self.refilter();
            }
            KeyCode::Char(c) if plain && !c.is_control() => self.paste(c.encode_utf8(&mut [0; 4])),
            _ if save && !self.models => {
                self.message = Some("Choose a model before saving · → models");
            }
            _ if save || (key.code == KeyCode::Enter && plain) => {
                let Some(row) = self.selected() else {
                    return Action::Stay;
                };
                if !row.key_set {
                    if row.provider == "chatgpt" {
                        return Action::Stay;
                    }
                    if BUILT_IN.contains(&row.provider.as_str())
                        && row.key.as_deref() != Some(crate::provider::DEV_KEY_VARIABLE)
                    {
                        return Action::Connect(row.provider.clone());
                    }
                    self.message = Some("Set the key variable in your shell, then restart Axio.");
                } else if !self.models {
                    self.models = true;
                } else if save {
                    return Action::Save(row.spec.clone());
                } else {
                    return Action::Use(row.spec.clone());
                }
            }
            code => {
                let count = self.groups.len();
                let Some(g) = self.groups.get_mut(self.at) else {
                    return Action::Stay;
                };
                let (index, len) = if self.models {
                    (&mut g.picked, g.indices.len())
                } else {
                    (&mut self.at, count)
                };
                *index = match code {
                    KeyCode::Up => index.saturating_sub(1),
                    KeyCode::Down => (*index + 1).min(len - 1),
                    KeyCode::Home => 0,
                    KeyCode::End => len - 1,
                    KeyCode::PageUp => index.saturating_sub(5),
                    KeyCode::PageDown => (*index + 5).min(len - 1),
                    _ => return Action::Stay,
                };
                if self.models {
                    self.remembered.insert(g.name.clone(), g.indices[g.picked]);
                }
            }
        }
        Action::Stay
    }

    #[cfg(test)]
    pub(super) fn lines(&self, space: usize) -> Vec<Line> {
        self.lines_within(space, 110)
    }

    fn provider_lines(&self, height: usize, width: usize) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut section = None;
        let mut selected = 0;
        for (i, g) in self.groups.iter().enumerate() {
            if section != Some(g.section) {
                lines.push(vec![(
                    g.section.title().into(),
                    if g.section == Section::Authenticated {
                        ACCENT
                    } else {
                        BOLD
                    },
                )]);
                section = Some(g.section);
            }
            if i == self.at {
                selected = lines.len();
            }
            let name = friendly(&g.name);
            let count = g.indices.len().to_string();
            let padding = width.saturating_sub(cells(name) + 2 + count.len()).max(1);
            lines.push(vec![
                (
                    format!("{}{name}", self.marker(i == self.at, false)),
                    self.highlight(i == self.at, false),
                ),
                (format!("{count:>pad$}", pad = padding + count.len()), DIM),
            ]);
        }
        let first = selected.saturating_sub(height.saturating_sub(1));
        lines
            .into_iter()
            .skip(first)
            .take(height)
            .map(|l| fit(l, width))
            .collect()
    }

    // Only the focused pane's choice is marked and reversed, so focus
    // reads without colour; the other pane's choice stays bold.
    fn highlight(&self, selected: bool, models: bool) -> Style {
        if !selected {
            Style::PLAIN
        } else if self.models == models {
            CHOSEN
        } else {
            BOLD
        }
    }

    fn marker(&self, selected: bool, models: bool) -> &'static str {
        if selected && self.models == models {
            "› "
        } else {
            "  "
        }
    }

    /// The filter line: its text and the cell the cursor sits in.
    fn filter_line(&self, width: usize) -> (Line, usize) {
        let prefix = if width >= 16 { "Filter › " } else { "› " };
        let (shown, column) = super::query_tail(prefix, &self.query, width);
        let mut line = vec![(prefix.to_owned(), DIM), (shown, Style::PLAIN)];
        if self.query.is_empty() {
            line.push(("type to filter".into(), DIM));
        } else {
            let clear = "Ctrl+U clear";
            let free = width.saturating_sub(column + 1);
            if free >= cells(clear) + 2 {
                line.push((format!("{clear:>free$}"), DIM));
            }
        }
        (fit(line, width), column)
    }

    /// The zero-based row and cell of the filter's cursor within
    /// [`Self::lines_within`] for the same `space` and `width`, or `None`
    /// when no filter line shows, as during hidden key entry.
    #[cfg(test)]
    pub(super) fn cursor_within(&self, space: usize, width: usize) -> Option<(usize, usize)> {
        self.render(space, width).1
    }

    #[cfg(test)]
    pub(super) fn lines_within(&self, space: usize, width: usize) -> Vec<Line> {
        self.render(space, width).0
    }

    pub(super) fn render(&self, space: usize, width: usize) -> (Vec<Line>, Option<(usize, usize)>) {
        if space == 0 || width == 0 {
            return (vec![], None);
        }
        let mut out = Vec::new();
        let mut cursor = None;
        let Some(g) = self.groups.get(self.at) else {
            if space >= 3 {
                let (line, column) = self.filter_line(width);
                cursor = Some((0, column));
                out.push(line);
            }
            if space > 1 {
                out.push(fit(
                    vec![(format!("No model matches {}", self.query), DIM)],
                    width,
                ));
            }
            out.push(fit(vec![("Ctrl+U clear · Esc close".into(), DIM)], width));
            return (out, cursor);
        };
        if self.hidden() {
            let lines = if let Some(message) = self.blocked {
                vec![
                    (crate::launcher::hint(message).into_owned(), BOLD),
                    ("Esc back to providers".into(), DIM),
                ]
            } else {
                vec![
                    (format!("{} · API key", friendly(&g.name)), ACCENT),
                    ("Type or paste a key · input hidden".into(), BOLD),
                    ("Enter save key · Ctrl+U clear · Esc cancel".into(), DIM),
                ]
            };
            let lines = lines
                .into_iter()
                .take(space)
                .map(|s| fit(vec![s], width))
                .collect();
            return (lines, None);
        }
        let wide = width >= TWO_PANES;
        let left = if wide {
            (width / 4).clamp(18, 28)
        } else {
            width
        };
        let hint = space >= 2;
        let filter = space >= 3;
        let details = space >= 5;
        let heading = space >= 6;
        let labels = space >= 8;
        if heading {
            let shown: usize = self.groups.iter().map(|g| g.indices.len()).sum();
            let count = if self.query.is_empty() {
                format!("{shown} models")
            } else {
                format!("{shown} of {} models", self.rows.len())
            };
            out.push(vec![
                ("Choose a model".into(), BOLD),
                (format!(" · {count}"), DIM),
            ]);
        }
        if filter {
            let (line, column) = self.filter_line(width);
            cursor = Some((out.len(), column));
            out.push(line);
        }
        let height =
            space - out.len() - usize::from(labels) - usize::from(details) - usize::from(hint);
        let row = &self.rows[g.indices[g.picked]];
        let mut providers = self.provider_lines(height, left).into_iter();
        let first = g
            .picked
            .saturating_sub(height / 2)
            .min(g.indices.len().saturating_sub(height));
        if labels {
            let label = format!(
                "{} models · {} of {}",
                friendly(&g.name),
                g.picked + 1,
                g.indices.len()
            );
            let mut line = Vec::new();
            if wide || !self.models {
                line.push((
                    format!("{:<left$}", format!("Providers · {}", self.groups.len())),
                    if self.models { DIM } else { ACCENT },
                ));
            }
            if wide {
                line.push((" │ ".into(), DIM));
            }
            if wide || self.models {
                line.push((label, if self.models { ACCENT } else { DIM }));
            }
            out.push(line);
        }
        for n in 0..height {
            let mut line = if wide || !self.models {
                providers.next().unwrap_or_default()
            } else {
                vec![]
            };
            let model = g.indices.get(first + n).filter(|_| wide || self.models);
            if line.is_empty() && model.is_none() {
                break;
            }
            if wide {
                let used: usize = line.iter().map(|(s, _)| cells(s)).sum();
                line.push((format!("{} │ ", " ".repeat(left.saturating_sub(used))), DIM));
            }
            if let Some(&index) = model {
                let r = &self.rows[index];
                let selected = n + first == g.picked;
                let current = self.current.as_ref() == Some(&r.spec);
                // Without the label naming the provider, a narrow row
                // names it itself.
                let name = if wide || labels { &r.id } else { &r.spec };
                line.push((
                    format!("{}{name}", self.marker(selected, true)),
                    self.highlight(selected, true),
                ));
                if current {
                    line.push((
                        if !wide && cells(name) + 11 > width {
                            " in use"
                        } else {
                            "  current"
                        }
                        .into(),
                        ACCENT,
                    ));
                } else if wide && let Some(window) = r.window {
                    line.push((format!("  {}", tokens(window)), DIM));
                }
            }
            out.push(line);
        }
        if details {
            let detail = if let Some(msg) = self.message {
                msg.to_owned()
            } else if !row.key_set {
                let note = row.note.as_deref().unwrap_or_default();
                if axio_term::width(note) > width
                    && let Some(key) = &row.key
                {
                    format!("needs {key}")
                } else {
                    note.to_owned()
                }
            } else if !self.models && row.provider == "chatgpt" {
                "Using ChatGPT plan".to_owned()
            } else if !self.models && g.section == Section::Authenticated {
                let source = if row.saved_key {
                    "Saved key"
                } else {
                    row.key.as_deref().unwrap_or("Key set")
                };
                let detail = format!("{source} · access unchecked");
                if cells(&detail) <= width {
                    detail
                } else {
                    "Key set · unchecked".to_owned()
                }
            } else if row.details.is_empty() {
                row.spec.clone()
            } else {
                row.details.clone()
            };
            out.push(vec![(detail, DIM)]);
        }
        if hint {
            let hint = if !row.key_set
                && BUILT_IN.contains(&g.name.as_str())
                && row.key.as_deref() != Some(crate::provider::DEV_KEY_VARIABLE)
            {
                if width < 38 {
                    "Enter add key · Esc close"
                } else {
                    "Enter add key · Tab switch · Esc close"
                }
            } else if !self.models {
                if !row.key_set {
                    "↑↓ provider · → models · Esc close"
                } else if width >= 44 {
                    "↑↓ provider · Enter models · Esc close"
                } else {
                    "Enter models · Esc close"
                }
            } else if !row.key_set {
                "← providers · Esc close"
            } else if width >= 72 {
                "← providers · Enter use · Ctrl+S save as default · Esc close"
            } else if width >= 40 {
                "Enter use · Ctrl+S default · Esc close"
            } else {
                "← back · Enter use · Esc close"
            };
            out.push(vec![(hint.into(), DIM)]);
        }
        let lines = out.into_iter().map(|l| fit(l, width)).collect();
        (lines, cursor)
    }
}

/// A provider's name as people write it.
fn friendly(name: &str) -> &str {
    match name {
        "opencode-go" => "OpenCode Go",
        "openai" => "OpenAI",
        "chatgpt" => "ChatGPT",
        "anthropic" => "Anthropic",
        _ => name,
    }
}
