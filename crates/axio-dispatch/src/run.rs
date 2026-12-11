use crate::store::Locked;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io, path::PathBuf};

pub struct Occurrence;

impl Occurrence {
    pub fn once(job: &str) -> String {
        format!("{job}:once")
    }

    pub fn interval(job: &str, due_ms: i64) -> String {
        format!("{job}:{due_ms}")
    }

    pub fn civil(job: &str, date: &str) -> String {
        format!("{job}:{date}")
    }

    pub fn manual(job: &str, at_ms: i64) -> String {
        format!("{job}:manual:{at_ms}")
    }

    pub fn workflow(job: &str, start_key: Option<&str>, run_id: &str) -> String {
        match start_key {
            Some(key) => format!("{job}:start:{key}"),
            None => format!("{job}:{run_id}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Claimed,
    Running,
    Heartbeat,
    Waiting,
    Paused,
    Done,
    Failed,
    Cancelled,
    Missed,
    Expired,
    LockRecovered,
}

impl State {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Claimed | Self::Running | Self::Heartbeat | Self::Waiting
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub run_id: String,
    pub job_id: String,
    pub occurrence: String,
    pub state: State,
    pub at_ms: i64,
    pub job_hash: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub late: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<crate::tick::Approval>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopping: bool,
}

impl Run {
    pub fn new(job_id: &str, key: &str, hash: &str, now: i64, late: bool) -> io::Result<Self> {
        Ok(Self {
            run_id: crate::new_id()?,
            job_id: job_id.into(),
            occurrence: key.into(),
            state: State::Claimed,
            at_ms: now,
            job_hash: hash.into(),
            late,
            pid: None,
            session: None,
            reason: None,
            approval: None,
            stopping: false,
        })
    }

    pub fn active(&self) -> bool {
        self.state.active() || self.stopping
    }

    pub fn transition(&mut self, state: State, now: i64, reason: Option<&str>) {
        self.state = state;
        self.at_ms = now;
        self.reason = reason.map(str::to_owned);
        self.approval = None;
        self.stopping = false;
    }
}

pub struct Journal {
    latest: BTreeMap<String, Run>,
}

impl Journal {
    pub fn read(lock: &Locked<'_>) -> io::Result<Self> {
        let latest = lock
            .runs()?
            .into_iter()
            .filter(|run| run.state != State::LockRecovered)
            .map(|run| (run.occurrence.clone(), run))
            .collect();
        Ok(Self { latest })
    }

    pub fn get(&self, key: &str) -> Option<&Run> {
        self.latest.get(key)
    }

    pub fn entries(&self) -> impl Iterator<Item = &Run> {
        self.latest.values()
    }

    pub fn claim(
        &mut self,
        lock: &Locked<'_>,
        job: &str,
        key: &str,
        hash: &str,
        now: i64,
        late: bool,
    ) -> io::Result<Run> {
        if let Some(existing) = self.get(key) {
            return Ok(existing.clone());
        }
        let mut new = Run::new(job, key, hash, now, late)?;
        if self.entries().any(|run| run.job_id == job && run.active()) {
            new.transition(State::Missed, now, Some("job already has an active run"));
        }
        self.record(lock, new.clone())?;
        Ok(new)
    }

    pub fn record(&mut self, lock: &Locked<'_>, run: Run) -> io::Result<()> {
        lock.append(&run)?;
        self.latest.insert(run.occurrence.clone(), run);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fixture::Home, store::Store};

    #[test]
    fn occurrence_keys_separate_manual_and_scheduled_slots() {
        assert_eq!(Occurrence::once("job"), "job:once");
        assert_eq!(Occurrence::interval("job", 123), "job:123");
        assert_eq!(Occurrence::civil("job", "2026-11-01"), "job:2026-11-01");
        assert_eq!(Occurrence::manual("job", 123), "job:manual:123");
        assert_ne!(
            Occurrence::workflow("job", Some("start"), "first"),
            Occurrence::workflow("other", Some("start"), "first")
        );
        assert_eq!(
            Occurrence::workflow("job", Some("start"), "first"),
            Occurrence::workflow("job", Some("start"), "second")
        );
    }

    #[test]
    fn flushed_claim_survives_restart_and_a_contending_tick() {
        let home = Home::new();
        let store = Store::new(&home.0);
        let lock = store.lock(0).unwrap().unwrap();
        let key = Occurrence::once("job");
        let mut journal = Journal::read(&lock).unwrap();
        let first = journal.claim(&lock, "job", &key, "hash", 0, false).unwrap();
        assert_eq!(first.state, State::Claimed);
        assert!(store.lock(1).unwrap().is_none());
        drop(lock);
        let lock = store.lock(2).unwrap().unwrap();
        let mut journal = Journal::read(&lock).unwrap();
        let second = journal.claim(&lock, "job", &key, "hash", 2, true).unwrap();
        assert_eq!(second.run_id, first.run_id);
        assert_eq!(lock.runs().unwrap().len(), 1);
    }

    #[test]
    fn another_slot_for_an_active_job_is_missed_once() {
        let home = Home::new();
        let store = Store::new(&home.0);
        let lock = store.lock(0).unwrap().unwrap();
        let mut journal = Journal::read(&lock).unwrap();
        journal
            .claim(&lock, "job", "job:0", "hash", 0, false)
            .unwrap();
        let second = journal
            .claim(&lock, "job", "job:900000", "hash", 900000, false)
            .unwrap();
        assert_eq!(second.state, State::Missed);
        assert_eq!(
            journal
                .claim(&lock, "job", "job:900000", "hash", 900000, false)
                .unwrap()
                .run_id,
            second.run_id
        );
        assert_eq!(lock.runs().unwrap().len(), 2);
    }
}
