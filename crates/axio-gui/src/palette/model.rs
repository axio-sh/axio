//! What the palette shows, without GPUI: the commands it may run, the
//! query, the matches in their groups, and the highlighted one.

use super::fuzzy;
use crate::keys::commands::Group;

/// A command the palette can run, with its key as this system shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: &'static str,
    pub title: &'static str,
    pub group: Group,
    pub keys: Option<String>,
}

/// A shown entry and the title's matched characters (by `char` index).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub entry: usize,
    pub positions: Vec<usize>,
}

/// A line of the list: a group's heading or a shown entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Heading(&'static str),
    Item(usize),
}

/// Most recently run first; how many the palette keeps.
pub const RECENT: usize = 8;
const RECENT_HEADING: &str = "Recently used";
/// What being recent is worth in a match's score, for the most recent; it
/// settles near ties, not a better match elsewhere.
const RECENT_BONUS: i32 = 24;

#[derive(Clone, Debug)]
pub struct Model {
    entries: Vec<Entry>,
    recent: Vec<&'static str>,
    query: String,
    shown: Vec<Shown>,
    lines: Vec<Line>,
    selected: usize,
}

impl Model {
    /// `recent` holds command ids, most recent first.
    pub fn new(entries: Vec<Entry>, recent: Vec<&'static str>) -> Model {
        let mut model = Model {
            entries,
            recent,
            query: String::new(),
            shown: Vec::new(),
            lines: Vec::new(),
            selected: 0,
        };
        model.refresh();
        model
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.refresh();
    }

    pub fn type_text(&mut self, text: &str) {
        self.query.push_str(text);
        self.refresh();
    }

    pub fn delete_back(&mut self) {
        self.query.pop();
        self.refresh();
    }

    pub fn entry(&self, ix: usize) -> &Entry {
        &self.entries[ix]
    }

    pub fn shown(&self) -> &[Shown] {
        &self.shown
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The highlighted entry, if anything matches.
    pub fn selected(&self) -> Option<&Entry> {
        self.shown
            .get(self.selected)
            .map(|s| &self.entries[s.entry])
    }

    /// Which shown entry is highlighted.
    pub fn selected_ix(&self) -> Option<usize> {
        (self.selected < self.shown.len()).then_some(self.selected)
    }

    /// The highlighted entry's line, to scroll to.
    pub fn selected_line(&self) -> Option<usize> {
        let ix = self.selected_ix()?;
        self.lines.iter().position(|l| *l == Line::Item(ix))
    }

    pub fn select(&mut self, ix: usize) {
        if ix < self.shown.len() {
            self.selected = ix;
        }
    }

    pub fn select_next(&mut self) {
        if !self.shown.is_empty() {
            self.selected = (self.selected + 1) % self.shown.len();
        }
    }

    pub fn select_previous(&mut self) {
        if !self.shown.is_empty() {
            self.selected = (self.selected + self.shown.len() - 1) % self.shown.len();
        }
    }

    fn recency(&self, id: &str) -> Option<usize> {
        self.recent.iter().position(|r| *r == id)
    }

    fn refresh(&mut self) {
        // A leading `>` asks for commands, which is all there is so far.
        let query = self.query.trim_start();
        let query = query.strip_prefix('>').unwrap_or(query).trim();
        let mut groups: Vec<(Group, Vec<(i32, Shown)>)> = Vec::new();
        let mut recent: Vec<(usize, Shown)> = Vec::new();
        for (ix, entry) in self.entries.iter().enumerate() {
            let (score, positions) = if query.is_empty() {
                (0, Vec::new())
            } else {
                // The title is what the person reads, so it wins when it
                // matches at all; the id (what keybindings.json names) is
                // the fallback.
                match fuzzy::score(query, entry.title) {
                    Some(t) => (t.score, t.positions),
                    None => match fuzzy::score(query, entry.id) {
                        Some(i) => (i.score, Vec::new()),
                        None => continue,
                    },
                }
            };
            let shown = Shown {
                entry: ix,
                positions,
            };
            let rank = self.recency(entry.id);
            if query.is_empty() {
                if let Some(rank) = rank {
                    recent.push((rank, shown));
                    continue;
                }
            }
            let bonus = rank.map_or(0, |r| (RECENT_BONUS - 3 * r as i32).max(0));
            match groups.iter_mut().find(|(g, _)| *g == entry.group) {
                Some((_, members)) => members.push((score + bonus, shown)),
                None => groups.push((entry.group, vec![(score + bonus, shown)])),
            }
        }
        recent.sort_by_key(|(rank, _)| *rank);
        groups.sort_by_key(|(g, _)| *g);
        self.shown.clear();
        self.lines.clear();
        let mut add = |heading: &'static str, members: Vec<Shown>| {
            if members.is_empty() {
                return;
            }
            self.lines.push(Line::Heading(heading));
            for shown in members {
                self.lines.push(Line::Item(self.shown.len()));
                self.shown.push(shown);
            }
        };
        add(RECENT_HEADING, recent.into_iter().map(|(_, s)| s).collect());
        for (group, mut members) in groups {
            // Stable: equal scores keep the table's order.
            members.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
            add(group.label(), members.into_iter().map(|(_, s)| s).collect());
        }
        self.selected = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &'static str, title: &'static str, group: Group) -> Entry {
        Entry {
            id,
            title,
            group,
            keys: None,
        }
    }

    fn entries() -> Vec<Entry> {
        vec![
            entry("close-window", "Close the window", Group::Commands),
            entry("quit", "Quit axio", Group::Commands),
            entry(
                "toggle-theme",
                "Switch between light and dark",
                Group::Settings,
            ),
            entry("new-chat", "Start a new chat", Group::New),
            entry("full-screen", "Enter or leave full screen", Group::Commands),
        ]
    }

    fn ids(model: &Model) -> Vec<&'static str> {
        model
            .shown()
            .iter()
            .map(|s| model.entry(s.entry).id)
            .collect()
    }

    fn headings(model: &Model) -> Vec<&'static str> {
        model
            .lines()
            .iter()
            .filter_map(|l| match l {
                Line::Heading(h) => Some(*h),
                Line::Item(_) => None,
            })
            .collect()
    }

    #[test]
    fn empty_it_lists_recent_first_then_the_groups_in_order() {
        let model = Model::new(entries(), vec!["quit", "toggle-theme"]);
        assert_eq!(
            ids(&model),
            [
                "quit",
                "toggle-theme",
                "new-chat",
                "close-window",
                "full-screen"
            ]
        );
        assert_eq!(headings(&model), ["Recently used", "New", "Commands"]);
        assert_eq!(model.selected().unwrap().id, "quit");
        assert_eq!(model.selected_line(), Some(1));
    }

    #[test]
    fn typing_ranks_within_groups_and_highlights_the_best() {
        let mut model = Model::new(entries(), Vec::new());
        model.type_text("cl");
        // Groups keep their order whatever the scores.
        assert_eq!(ids(&model), ["close-window", "toggle-theme"]);
        assert_eq!(model.shown()[0].positions, [0, 1]);
        model.type_text("o");
        assert_eq!(ids(&model), ["close-window"]);
        model.delete_back();
        model.delete_back();
        model.delete_back();
        assert_eq!(model.query(), "");
        assert_eq!(model.shown().len(), 5);
    }

    #[test]
    fn ids_match_too_without_highlighting_the_title() {
        let mut model = Model::new(entries(), Vec::new());
        model.set_query("toggle-theme");
        assert_eq!(ids(&model), ["toggle-theme"]);
        assert!(model.shown()[0].positions.is_empty());
    }

    #[test]
    fn recent_breaks_near_ties_while_typing() {
        let twins = || {
            vec![
                entry("a", "Alpha one", Group::Commands),
                entry("b", "Alpha two", Group::Commands),
                entry("c", "Something else", Group::Commands),
            ]
        };
        let mut model = Model::new(twins(), Vec::new());
        model.set_query("alpha");
        assert_eq!(ids(&model), ["a", "b"]);
        let mut model = Model::new(twins(), vec!["b"]);
        model.set_query("alpha");
        assert_eq!(ids(&model), ["b", "a"]);
        // No "Recently used" heading once there is a query.
        assert_eq!(headings(&model), ["Commands"]);
        // But a clearly better match still wins over a recent one.
        let mut model = Model::new(twins(), vec!["c"]);
        model.set_query("o");
        assert_eq!(ids(&model), ["a", "c", "b"]);
    }

    #[test]
    fn a_leading_chevron_asks_for_commands() {
        let mut model = Model::new(entries(), Vec::new());
        model.set_query("> quit");
        assert_eq!(ids(&model), ["quit"]);
    }

    #[test]
    fn arrows_wrap_and_nothing_found_selects_nothing() {
        let mut model = Model::new(entries(), Vec::new());
        model.select_previous();
        assert_eq!(model.selected_ix(), Some(4));
        model.select_next();
        assert_eq!(model.selected_ix(), Some(0));
        model.select_next();
        assert_eq!(model.selected_ix(), Some(1));
        model.type_text("zzz");
        assert_eq!(model.selected(), None);
        assert_eq!(model.selected_line(), None);
        model.select_next();
        assert_eq!(model.selected_ix(), None);
    }
}
