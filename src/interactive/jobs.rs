//! Live view of the session's background commands.
use std::time::{Duration, Instant};

use axio_runtime::background::{Job, Monitor};
use axio_term::{Key, KeyCode, Style, sanitize};

use super::{BOLD, CHOSEN, DIM, palette};

const GUARD: Duration = Duration::from_millis(300);

pub(super) struct View {
    selected: String,
    confirm: Option<Instant>,
}

impl View {
    pub fn open(monitor: &Monitor) -> Option<Self> {
        let first = monitor.jobs().into_iter().next()?;
        Some(Self {
            selected: first.handle,
            confirm: None,
        })
    }

    // A model poll can remove any finished handle while the picker is open.
    // Never transfer a pending stop to the row that takes its place.
    fn focus(&mut self, jobs: &[Job]) -> usize {
        if let Some(index) = jobs.iter().position(|job| job.handle == self.selected) {
            if !jobs[index].running {
                self.confirm = None;
            }
            return index;
        }
        self.confirm = None;
        if let Some(job) = jobs.first() {
            self.selected.clone_from(&job.handle);
        }
        0
    }

    pub fn key(&mut self, monitor: &Monitor, key: Key) {
        let jobs = monitor.jobs();
        let index = self.focus(&jobs);
        let Some(job) = jobs.get(index) else { return };
        if let Some(next) = palette::navigate(index, jobs.len(), key.code) {
            self.confirm = None;
            self.selected.clone_from(&jobs[next].handle);
        } else if key == Key::plain(KeyCode::Char('x')) && job.running {
            self.confirm = Some(Instant::now());
        } else if key == Key::plain(KeyCode::Char('n')) {
            self.confirm = None;
        } else if key == Key::plain(KeyCode::Char('y'))
            && self.confirm.is_some_and(|since| since.elapsed() >= GUARD)
        {
            self.confirm = None;
            monitor.stop(&job.handle);
        }
    }

    pub fn rows(
        &mut self,
        monitor: &Monitor,
        room: usize,
        live_timers: bool,
    ) -> Vec<Vec<(String, Style)>> {
        let jobs = monitor.jobs();
        let index = self.focus(&jobs);
        let Some(job) = jobs.get(index) else {
            return vec![vec![("No background commands. Esc closes.".into(), DIM)]];
        };
        let mut rows = Vec::new();
        if room >= 4 {
            rows.push(vec![(
                format!("Background commands · {}/{}", index + 1, jobs.len()),
                BOLD,
            )]);
        }
        let count = room
            .saturating_sub(rows.len() + 2)
            .clamp(1, 5)
            .min(jobs.len());
        let start = (index + 1).saturating_sub(count);
        for (offset, item) in jobs[start..start + count].iter().enumerate() {
            let (marker, style) = if start + offset == index {
                ("›", CHOSEN)
            } else {
                (" ", Style::PLAIN)
            };
            rows.push(vec![(
                format!(
                    "{marker} {} · {}",
                    if item.running && !live_timers {
                        format!("{} running", sanitize(&item.handle))
                    } else {
                        sanitize(&item.status)
                    },
                    sanitize(&item.label)
                ),
                style,
            )]);
        }
        let tail = room.saturating_sub(rows.len() + 1).min(5);
        if tail > 0
            && let Some(output) = monitor.preview(&job.handle)
        {
            let text = sanitize(&output);
            let lines: Vec<_> = text.lines().rev().take(tail).collect();
            for line in lines.into_iter().rev() {
                rows.push(vec![(format!("  {}", line.replace('\t', "    ")), DIM)]);
            }
        }
        let hint = if let Some(since) = self.confirm {
            let choices = if since.elapsed() < GUARD {
                "Review first"
            } else {
                "y stop · n cancel"
            };
            format!("Stop {}? · {choices}", job.handle)
        } else if job.running {
            "↑ ↓ select · x stop · Esc close".into()
        } else {
            "↑ ↓ select · Esc close".into()
        };
        rows.push(vec![(hint, BOLD)]);
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(handle: &str) -> Job {
        Job {
            handle: handle.into(),
            label: "example".into(),
            status: "running".into(),
            running: true,
        }
    }

    #[test]
    fn a_pending_stop_tracks_the_handle_and_never_moves_to_its_replacement() {
        let mut view = View {
            selected: "bg-2".into(),
            confirm: Some(Instant::now()),
        };
        assert_eq!(view.focus(&[job("bg-1"), job("bg-2")]), 1);
        assert_eq!(view.focus(&[job("bg-2")]), 0);
        assert!(view.confirm.is_some());
        assert_eq!(view.focus(&[job("bg-3")]), 0);
        assert!(view.confirm.is_none());
        assert_eq!(view.selected, "bg-3");
        view.confirm = Some(Instant::now());
        view.focus(&[]);
        assert!(view.confirm.is_none());
    }
}
