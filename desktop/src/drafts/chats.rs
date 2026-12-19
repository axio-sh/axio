// Local preferences only. Session logs and generated chat labels never enter this file.
use super::*;
use crate::project::Chat;
use crate::saved::Saved;

const LIMIT: u64 = 256 * 1024;

#[derive(Clone)]
struct Preference {
    pinned: bool,
    archived: bool,
    title: String,
    changed: u64,
}

impl Preference {
    fn read(row: &Value, updated: u64) -> io::Result<Self> {
        let title = row["title"].as_str().ok_or_else(reject)?;
        let changed = row["changed"].as_u64().ok_or_else(reject)?;
        if changed > updated || !valid_title(title) || row.as_object().is_none_or(|o| o.len() != 4)
        {
            return Err(reject());
        }
        Ok(Self {
            title: title.into(),
            pinned: row["pinned"].as_bool().ok_or_else(reject)?,
            archived: row["archived"].as_bool().ok_or_else(reject)?,
            changed,
        })
    }
}

fn valid_title(title: &str) -> bool {
    title == title.trim()
        && title.chars().count() <= 80
        && !title
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        && !sensitive("", title)
}

type Preferences = BTreeMap<String, Preference>;
pub struct Organization {
    store: Store,
    rows: Preferences,
    updated: u64,
}

impl Organization {
    fn save(&mut self, rows: Preferences, updated: u64) -> io::Result<()> {
        if rows.len() > MAX_COUNT || updated < self.updated {
            return Err(reject());
        }
        let chats: serde_json::Map<_, _> = rows
            .iter()
            .map(|(key, row)| {
                (
                    key.clone(),
                    json!({
                        "pinned":row.pinned,"archived":row.archived,
                        "title":row.title,"changed":row.changed,
                    }),
                )
            })
            .collect();
        let doc = json!({"version":1,"project":self.store.id(),"updated":updated,"chats":chats});
        self.store.version = self.store.replace(&doc, LIMIT)?;
        self.rows = rows;
        self.updated = updated;
        Ok(())
    }

    pub(super) fn preflight(&self) -> io::Result<()> {
        self.store.unchanged()
    }
    pub(super) fn erase(&mut self) -> io::Result<()> {
        self.store.unchanged()?;
        self.store.erase()
    }

    fn open(data: &Path, root: &Path, time: u64) -> io::Result<Option<Self>> {
        let mut store = Store::lock_at(data, root, CHAT_FILE)?;
        let Some(doc) = store.document(LIMIT)? else {
            return Ok(None);
        };
        let updated = doc["updated"].as_u64().ok_or_else(reject)?;
        let all = doc["chats"].as_object().ok_or_else(reject)?;
        if updated > time || all.len() > MAX_COUNT || doc.as_object().is_none_or(|o| o.len() != 4) {
            return Err(reject());
        }
        let mut rows = Preferences::new();
        for (key, row) in all {
            if key.len() != 64
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            {
                return Err(reject());
            }
            let preference = Preference::read(row, updated)?;
            if time - preference.changed < TTL {
                rows.insert(key.clone(), preference);
            }
        }
        let mut active = Self {
            store,
            rows,
            updated,
        };
        if time - updated >= TTL {
            active.erase()?;
            return Ok(None);
        }
        if active.rows.len() != all.len() {
            let kept = std::mem::take(&mut active.rows);
            active.save(kept, updated)?;
        }
        Ok(Some(active))
    }
}

fn collect(rows: &mut Preferences, chat: &Chat, time: u64) -> bool {
    let Some(id) = &chat.agent.session else {
        return false;
    };
    let key = fingerprint(id.as_bytes());
    let skipped = !valid_title(&chat.custom_title);
    let title = if skipped {
        String::new()
    } else {
        chat.custom_title.clone()
    };
    if !chat.pinned && !chat.archived && title.is_empty() {
        rows.remove(&key);
    } else {
        rows.insert(
            key,
            Preference {
                title,
                pinned: chat.pinned,
                archived: chat.archived,
                changed: time,
            },
        );
    }
    skipped
}

impl Project {
    pub(super) fn open_organization(&mut self, data: &Path, time: u64) -> io::Result<()> {
        if CHAT_FILE.available(data, &self.root) {
            self.organization = Organization::open(data, &self.root, time)?;
        }
        Ok(())
    }

    pub(crate) fn enable_organization(&mut self, data: &Path, time: u64) -> io::Result<bool> {
        if self.organization.is_some() || self.loading {
            return Err(reject());
        }
        let store = Store::lock_at(data, &self.root, CHAT_FILE)?;
        // A concurrent window may have enabled it after this project was opened.
        store.unchanged()?;
        let mut active = Organization {
            store,
            rows: Preferences::new(),
            updated: time,
        };
        let mut rows = Preferences::new();
        let mut skipped = false;
        for chat in &self.work.chats {
            skipped |= collect(&mut rows, chat, time);
        }
        active.save(rows, time)?;
        self.organization = Some(active);
        self.organization_unavailable = false;
        Ok(skipped)
    }

    pub(super) fn inactive_organization(&self, data: &Path) -> io::Result<Option<Store>> {
        if self.organization.is_none() && CHAT_FILE.available(data, &self.root) {
            return Store::lock_at(data, &self.root, CHAT_FILE).map(Some);
        }
        Ok(None)
    }

    pub(crate) fn forget_organization(&mut self, data: &Path) -> io::Result<()> {
        if self.loading {
            return Err(reject());
        }
        if let Some(active) = &mut self.organization {
            active.erase()?;
        } else if let Some(mut store) = self.inactive_organization(data)? {
            store.erase()?;
        }
        self.organization = None;
        self.organization_unavailable = false;
        self.organized.clear();
        Ok(())
    }

    pub fn remember_chat(&mut self, index: usize, time: u64) -> io::Result<bool> {
        let chat = &mut self.work.chats[index];
        chat.remember_pending = chat.agent.session.is_none();
        let Some(active) = &mut self.organization else {
            return Ok(false);
        };
        if chat.remember_pending {
            return Ok(false);
        }
        let mut rows = active.rows.clone();
        rows.retain(|_, r| time.saturating_sub(r.changed) < TTL);
        let skipped = collect(&mut rows, chat, time);
        active.save(rows, time)?;
        Ok(skipped)
    }

    fn preference(&self, id: &str) -> Option<&Preference> {
        self.organization
            .as_ref()?
            .rows
            .get(&fingerprint(id.as_bytes()))
    }

    pub fn organized_keys(&self) -> Vec<String> {
        self.organization
            .iter()
            .flat_map(|org| org.rows.keys().cloned())
            .collect()
    }

    pub fn apply_organization(&self, chat: &mut Chat, id: &str) {
        if let Some(row) = self.preference(id) {
            chat.archived = row.archived;
            chat.pinned = row.pinned;
            chat.custom_title.clone_from(&row.title);
        }
    }

    pub fn has_archives(&self) -> bool {
        self.organization
            .as_ref()
            .is_some_and(|org| org.rows.values().any(|r| r.archived))
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.preference(id).is_some_and(|r| r.pinned)
    }

    pub fn saved_label<'a>(&'a self, row: &'a Saved) -> &'a str {
        self.preference(&row.id)
            .map(|r| r.title.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&row.title)
    }
    pub fn saved_rows(&self, query: &str) -> Vec<&Saved> {
        self.visible_saved(query, false)
    }

    pub fn visible_saved(&self, query: &str, archived: bool) -> Vec<&Saved> {
        let searched = self.saved_page(query);
        let page = searched
            .or(self.catalog.as_ref())
            .into_iter()
            .flat_map(|p| &p.rows);
        let mut seen = self
            .work
            .chats
            .iter()
            .filter_map(|c| c.agent.session.as_deref())
            .collect::<std::collections::HashSet<_>>();
        let mut pinned = Vec::new();
        let mut rest = Vec::new();
        // A prompt search can include a row whose local name doesn't match.
        // Prefer the page's fresher result over the extra cross-page lookup.
        for (row, on_page) in page
            .map(|r| (r, true))
            .chain(self.organized.iter().map(|r| (r, false)))
        {
            if !seen.insert(&row.id) {
                continue;
            }
            let pref = self.preference(&row.id);
            if archived != pref.is_some_and(|r| r.archived) {
                continue;
            }
            let pin = pref.is_some_and(|r| r.pinned);
            let name = pref.map(|r| r.title.as_str()).filter(|s| !s.is_empty());
            let label = name.unwrap_or(&row.title);
            if !on_page && !pin && !archived && (query.is_empty() || name.is_none()) {
                continue;
            }
            if !(query.is_empty()
                || (on_page && searched.is_some())
                || label.to_lowercase().contains(query))
            {
                continue;
            }
            if pin {
                pinned.push(row);
            } else {
                rest.push(row);
            }
        }
        pinned.extend(rest);
        pinned
    }
}
