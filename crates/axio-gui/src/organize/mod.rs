//! Local sidebar metadata keyed by the session path. The caller supplies the
//! catalog and the current time, so queries need no disk access or timers.

mod disk;

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_ENTRIES: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidFile {
    Malformed,
    UnsupportedVersion(u64),
    TooLarge,
    TooManyEntries,
}

#[derive(Debug)]
pub struct Recovery {
    pub reason: InvalidFile,
    pub preserved_at: PathBuf,
}

pub type CategoryId = u64;
/// Milliseconds since the Unix epoch.
pub type UnixMillis = u64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attention {
    #[default]
    Quiet,
    UnreadResult,
    NeedsYou,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ThreadState {
    pinned: bool,
    archived: bool,
    category: Option<CategoryId>,
    order: Option<u32>,
    attention: Attention,
    settled: bool,
    snoozed_until: Option<UnixMillis>,
}

impl ThreadState {
    fn active_snooze(self, now: UnixMillis) -> Option<UnixMillis> {
        self.snoozed_until.filter(|&until| now < until)
    }

    fn visible_attention(self, now: UnixMillis) -> Attention {
        if self.active_snooze(now).is_some() {
            Attention::Quiet
        } else {
            self.attention
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    pub parent: Option<CategoryId>,
    pub order: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeError {
    UnknownCategory,
    CategoryDepth,
    TooManyEntries,
    CategoryIdsExhausted,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Store {
    next_category_id: CategoryId,
    categories: BTreeMap<CategoryId, Category>,
    threads: BTreeMap<PathBuf, ThreadState>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            next_category_id: 1,
            categories: BTreeMap::new(),
            threads: BTreeMap::new(),
        }
    }
}

impl Store {
    pub fn set_pinned(&mut self, id: &Path, pinned: bool) -> Result<(), ChangeError> {
        self.change_thread(id, |state| state.pinned = pinned)
    }

    pub fn set_archived(&mut self, id: &Path, archived: bool) -> Result<(), ChangeError> {
        self.change_thread(id, |state| state.archived = archived)
    }

    /// Explicit positions sort before threads ordered by activity.
    pub fn set_order(&mut self, id: &Path, order: Option<u32>) -> Result<(), ChangeError> {
        self.change_thread(id, |state| state.order = order)
    }

    /// Replaces the last attention state. While snoozed it stays pending
    /// until the deadline. Permission and turn state belong to the caller.
    pub fn set_attention(&mut self, id: &Path, attention: Attention) -> Result<(), ChangeError> {
        self.change_thread(id, |state| {
            state.attention = attention;
            if attention != Attention::Quiet {
                state.settled = false;
            }
        })
    }

    pub fn attention(&self, id: &Path, now: UnixMillis) -> Attention {
        self.thread_state(id).visible_attention(now)
    }

    pub fn settle(&mut self, id: &Path) -> Result<(), ChangeError> {
        self.change_thread(id, |state| {
            state.attention = Attention::Quiet;
            state.snoozed_until = None;
            state.settled = true;
        })
    }

    pub fn snooze_until(&mut self, id: &Path, until: UnixMillis) -> Result<(), ChangeError> {
        self.change_thread(id, |state| {
            state.snoozed_until = Some(until);
            state.settled = false;
        })
    }

    pub fn wake(&mut self, id: &Path) -> Result<(), ChangeError> {
        self.change_thread(id, |state| state.snoozed_until = None)
    }

    pub fn create_category(
        &mut self,
        name: &str,
        parent: Option<CategoryId>,
        order: u32,
    ) -> Result<CategoryId, ChangeError> {
        self.check_parent(parent)?;
        self.check_room()?;
        let id = self.next_category_id;
        self.next_category_id = id.checked_add(1).ok_or(ChangeError::CategoryIdsExhausted)?;
        self.categories.insert(
            id,
            Category {
                id,
                name: name.to_owned(),
                parent,
                order,
            },
        );
        Ok(id)
    }

    pub fn move_category(
        &mut self,
        id: CategoryId,
        parent: Option<CategoryId>,
        order: u32,
    ) -> Result<(), ChangeError> {
        self.check_parent(parent)?;
        if parent.is_some()
            && (parent == Some(id)
                || self
                    .categories
                    .values()
                    .any(|child| child.parent == Some(id)))
        {
            return Err(ChangeError::CategoryDepth);
        }
        let category = self
            .categories
            .get_mut(&id)
            .ok_or(ChangeError::UnknownCategory)?;
        category.parent = parent;
        category.order = order;
        Ok(())
    }

    pub fn categorize(
        &mut self,
        id: &Path,
        category: Option<CategoryId>,
    ) -> Result<(), ChangeError> {
        if category.is_some_and(|id| !self.categories.contains_key(&id)) {
            return Err(ChangeError::UnknownCategory);
        }
        self.change_thread(id, |state| state.category = category)
    }

    /// Removes the category and its child categories. Only the placements
    /// of their threads are removed.
    pub fn delete_category(&mut self, id: CategoryId) -> Result<(), ChangeError> {
        self.categories
            .remove(&id)
            .ok_or(ChangeError::UnknownCategory)?;
        self.categories
            .retain(|_, category| category.parent != Some(id));
        self.threads.retain(|_, state| {
            if state
                .category
                .is_some_and(|id| !self.categories.contains_key(&id))
            {
                state.category = None;
            }
            *state != ThreadState::default()
        });
        Ok(())
    }

    fn check_parent(&self, parent: Option<CategoryId>) -> Result<(), ChangeError> {
        if let Some(id) = parent {
            let parent = self
                .categories
                .get(&id)
                .ok_or(ChangeError::UnknownCategory)?;
            if parent.parent.is_some() {
                return Err(ChangeError::CategoryDepth);
            }
        }
        Ok(())
    }

    fn check_room(&self) -> Result<(), ChangeError> {
        if self.categories.len() + self.threads.len() >= MAX_ENTRIES {
            Err(ChangeError::TooManyEntries)
        } else {
            Ok(())
        }
    }

    fn thread_state(&self, id: &Path) -> ThreadState {
        self.threads.get(id).copied().unwrap_or_default()
    }

    fn change_thread(
        &mut self,
        id: &Path,
        change: impl FnOnce(&mut ThreadState),
    ) -> Result<(), ChangeError> {
        if let Some(state) = self.threads.get_mut(id) {
            change(state);
            if *state == ThreadState::default() {
                self.threads.remove(id);
            }
        } else {
            let mut state = ThreadState::default();
            change(&mut state);
            if state != ThreadState::default() {
                self.check_room()?;
                self.threads.insert(id.to_path_buf(), state);
            }
        }
        Ok(())
    }

    /// Pinned threads appear once, followed by the category tree and then
    /// uncategorized threads. The supplied catalog remains the source of
    /// thread existence, titles and activity.
    pub fn groups<'a>(
        &'a self,
        catalog: impl IntoIterator<Item = Thread<'a>>,
        filter: Filter<'_>,
        now: UnixMillis,
    ) -> Vec<Group<'a>> {
        let search = filter.search.to_lowercase();
        let words: Vec<_> = search.split_whitespace().collect();
        let mut pinned = Vec::new();
        let mut placed = BTreeMap::<_, Vec<_>>::new();
        for thread in catalog {
            let state = self.thread_state(thread.id);
            if !filter.archive.includes(state.archived) || !thread.matches(&words) {
                continue;
            }
            let row = Row {
                thread,
                archived: state.archived,
                category: state.category,
                attention: state.visible_attention(now),
                settled: state.settled,
                snoozed_until: state.active_snooze(now),
                order: state.order,
            };
            if state.pinned {
                pinned.push(row);
            } else {
                placed.entry(state.category).or_default().push(row);
            }
        }

        let mut groups = Vec::new();
        if !pinned.is_empty() {
            groups.push(Group::new(GroupKind::Pinned, pinned));
        }
        let show_empty = words.is_empty() && filter.archive == Archive::Active;
        let mut categories = BTreeMap::<_, Vec<_>>::new();
        for category in self.categories.values() {
            categories
                .entry(category.parent)
                .or_default()
                .push(category);
        }
        for siblings in categories.values_mut() {
            siblings.sort_unstable_by_key(|category| (category.order, category.id));
        }
        for root in categories.remove(&None).unwrap_or_default() {
            let children = categories.remove(&Some(root.id)).unwrap_or_default();
            let direct = placed.remove(&Some(root.id)).unwrap_or_default();
            if show_empty
                || !direct.is_empty()
                || children
                    .iter()
                    .any(|child| placed.contains_key(&Some(child.id)))
            {
                groups.push(Group::new(GroupKind::Category(root), direct));
                for child in children {
                    let rows = placed.remove(&Some(child.id)).unwrap_or_default();
                    if show_empty || !rows.is_empty() {
                        groups.push(Group::new(GroupKind::Category(child), rows));
                    }
                }
            }
        }
        if let Some(rows) = placed.remove(&None) {
            groups.push(Group::new(GroupKind::Uncategorized, rows));
        }
        groups
    }
}

/// The sidebar can borrow its catalog rows directly. The path is the same
/// identity its selection uses, including after a thread is archived.
#[derive(Clone, Copy)]
pub struct Thread<'a> {
    pub id: &'a Path,
    pub title: &'a str,
    pub project: &'a str,
    pub branch: &'a str,
    pub last_activity: SystemTime,
}

impl Thread<'_> {
    fn matches(self, words: &[&str]) -> bool {
        if words.is_empty() {
            return true;
        }
        let fields = [self.title, self.project, self.branch].map(str::to_lowercase);
        words
            .iter()
            .all(|word| fields.iter().any(|field| field.contains(word)))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Archive {
    #[default]
    Active,
    Archived,
    All,
}

impl Archive {
    fn includes(self, archived: bool) -> bool {
        match self {
            Self::Active => !archived,
            Self::Archived => archived,
            Self::All => true,
        }
    }
}

#[derive(Default)]
pub struct Filter<'a> {
    pub archive: Archive,
    pub search: &'a str,
}

pub enum GroupKind<'a> {
    Pinned,
    Category(&'a Category),
    Uncategorized,
}

pub struct Group<'a> {
    pub kind: GroupKind<'a>,
    pub rows: Vec<Row<'a>>,
}

impl<'a> Group<'a> {
    fn new(kind: GroupKind<'a>, mut rows: Vec<Row<'a>>) -> Self {
        rows.sort_unstable_by_key(|row| {
            (
                row.order.is_none(),
                row.order,
                Reverse(row.thread.last_activity),
                row.thread.id,
            )
        });
        Self { kind, rows }
    }
}

pub struct Row<'a> {
    pub thread: Thread<'a>,
    pub archived: bool,
    pub category: Option<CategoryId>,
    pub attention: Attention,
    pub settled: bool,
    /// The deadline, while the snooze is still active.
    pub snoozed_until: Option<UnixMillis>,
    order: Option<u32>,
}

#[cfg(test)]
mod tests;
