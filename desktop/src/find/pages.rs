//! Find in a restored conversation. Typing searches the screen. The first
//! explicit step reads the saved pages, retaining only counts until Find
//! closes or the query changes. Live messages follow the saved pages once.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub struct History {
    query: String,
    counts: Option<Arc<Vec<usize>>>,
    pending: Option<Arc<AtomicBool>>,
}

impl History {
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn check_query(&mut self, query: &str) {
        if self.query != query && (self.busy() || self.indexed()) {
            *self = Self::default();
        }
    }
    pub fn indexed(&self) -> bool {
        self.counts.is_some()
    }
}

impl Drop for History {
    fn drop(&mut self) {
        if let Some(flag) = &self.pending {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

// Page and hit numbers are one-based. A zero hit means no selected match.
fn position(counts: &[usize], page: usize, (visible, selected): (usize, usize)) -> (usize, usize) {
    let saved = counts[page - 1];
    let all: usize = counts.iter().sum();
    let total = all + visible.saturating_sub(saved);
    let at = if selected > saved {
        all + selected - saved
    } else if selected > 0 {
        counts[..page - 1].iter().sum::<usize>() + selected
    } else {
        0
    };
    (total, at)
}

fn advance(
    counts: &[usize],
    page: usize,
    local: (usize, usize),
    forward: bool,
) -> Option<(usize, usize)> {
    let (total, at) = position(counts, page, local);
    if total == 0 {
        return None;
    }
    let mut next = if at == 0 {
        let before: usize = counts[..page - 1].iter().sum();
        if forward {
            before + 1
        } else {
            before + counts[page - 1]
        }
    } else if forward {
        at + 1
    } else {
        at - 1
    };
    if next == 0 {
        next = total
    }
    if next > total {
        next = 1
    }
    for (i, &hits) in counts.iter().enumerate() {
        if next <= hits || i + 1 == counts.len() {
            return Some((i + 1, next));
        }
        next -= hits;
    }
    None
}

impl Axio {
    pub fn find_pages(&self) -> Option<&saved::Cursor> {
        if !matches!(self.find, Some(Surface::Conversation | Surface::Prompt)) {
            return None;
        }
        let chat = self.project().chat();
        chat.saved_cursor
            .as_ref()
            .filter(|c| c.pages > 1 && !chat.agent.pending_review().is_some_and(|(_, r)| r.open))
    }

    fn message_hit(&self, query: &str, ordinal: usize) -> (usize, usize) {
        #[cfg(not(axio_appkit))]
        {
            self.transcript.find_message(query, ordinal)
        }
        #[cfg(axio_appkit)]
        {
            let mut selected = 0;
            // SAFETY: the transcript owns its text view and borrows the
            // query and result only for this main-thread call.
            let count = unsafe {
                axio_message_find(
                    self.transcript.raw.as_ptr(),
                    query.as_ptr(),
                    query.len(),
                    ordinal,
                    &mut selected,
                )
            };
            (count, selected)
        }
    }

    pub(super) fn page_matches(&mut self, query: &str, ordinal: usize) -> (usize, usize) {
        let local = self.message_hit(query, ordinal);
        if let (Some(cursor), Some(counts)) = (self.find_pages(), &self.page_find.counts) {
            position(counts, cursor.page, local)
        } else {
            local
        }
    }

    pub(super) fn step_pages(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = self.find_box.text();
        self.page_find.check_query(&query);
        if self.page_find.busy() || query.is_empty() {
            return;
        }
        let Some(cursor) = self.find_pages().cloned() else {
            return;
        };
        let p = self.project();
        let Some(id) = p.chat().agent.session.clone() else {
            return;
        };
        let local = self.message_hit(&query, 0);
        if p.loading || p.chat().agent.running() {
            self.tell("Wait for the chat to finish loading or responding to search all pages.");
            return;
        }
        let known = self.page_find.counts.clone();
        if let Some(counts) = &known {
            match advance(counts, cursor.page, local, forward) {
                None => return,
                Some((page, ordinal)) if page == cursor.page => {
                    self.show_page_hit(&query, ordinal);
                    return;
                }
                _ => {}
            }
        }
        let index = self.index;
        let selected = p.selected;
        let root = p.root.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.page_find.query.clone_from(&query);
        self.page_find.pending = Some(cancel.clone());
        self.find_count = "Searching…".into();
        let (needle, session, start, flag) =
            (query.clone(), id.clone(), cursor.clone(), cancel.clone());
        let task = cx.background_executor().spawn(async move {
            let exe = work::executable().map_err(|_| "Could not find the bundled engine.")?;
            let counts = match known {
                Some(counts) => counts,
                None => Arc::new(saved::find_counts(
                    &exe,
                    &root,
                    &session,
                    &start,
                    &needle,
                    flag.clone(),
                )?),
            };
            let target = advance(&counts, start.page, local, forward);
            let data = match target {
                Some((page, _)) if page != start.page && !flag.load(Ordering::Relaxed) => {
                    let destination = saved::Cursor { page, ..start };
                    Some(saved::turn_page(
                        &exe,
                        &root,
                        &session,
                        &destination,
                        None,
                        Some(&flag),
                    )?)
                }
                _ => None,
            };
            Ok::<_, &'static str>((counts, data, target))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, move |app, _, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                app.page_find.pending = None;
                cx.notify();
                app.update_find(2);
                let p = app.project();
                if app.index != index
                    || p.selected != selected
                    || app.confirming
                    || app.input.is_some()
                    || app.picker.is_some()
                    || p.loading
                    || p.chat().agent.running()
                    || p.chat().agent.session.as_ref() != Some(&id)
                    || app.find_pages() != Some(&cursor)
                    || app.find_box.text() != query
                    || app.message_hit(&query, 0) != local
                {
                    return;
                }
                let (counts, data, target) = match result {
                    Ok(result) => result,
                    Err(message) => {
                        app.fail(message);
                        return;
                    }
                };
                if let Some(history) = data {
                    let chat = app.project_mut().chat_mut();
                    if history.recall != chat.saved_recall {
                        app.fail("The saved chat changed. Reopen it to read the current history.");
                        return;
                    }
                    chat.transcript = Some(history.parts);
                    chat.saved_cursor = Some(history.cursor);
                    chat.earlier_parts = 0;
                    app.sync_transcript();
                }
                app.page_find.counts = Some(counts);
                app.show_page_hit(&query, target.map_or(0, |(_, n)| n));
            });
        })
        .detach();
    }

    fn show_page_hit(&mut self, query: &str, ordinal: usize) {
        let (count, current) = self.page_matches(query, ordinal);
        self.show_matches(count, current, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_across_empty_pages_and_counts_live_replies_once() {
        let counts = [2, 0, 1, 0];
        // Page 3 contains its own match plus two new matches after history.
        let at = |selected, forward| advance(&counts, 3, (3, selected), forward);
        assert_eq!(at(1, false), Some((1, 2)));
        assert_eq!(at(1, true), Some((4, 1)));
        assert_eq!(at(2, false), Some((3, 1)));
        assert_eq!(at(3, true), Some((1, 1)));
        assert_eq!(advance(&counts, 1, (4, 1), false), Some((4, 2)));
        assert_eq!(advance(&counts, 2, (0, 0), true), Some((3, 1)));
        assert_eq!(advance(&counts, 2, (0, 0), false), Some((1, 2)));
        assert_eq!(advance(&[0, 0], 1, (0, 0), true), None);
        assert_eq!(position(&counts, 1, (4, 4)), (5, 5));
        assert_eq!(position(&counts, 2, (2, 1)), (5, 4));
    }
}
