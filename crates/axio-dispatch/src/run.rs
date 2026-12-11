use crate::{
    job::Job,
    store::Locked,
    time::{Clock, Due, MINUTE_MS, Schedule, Slot, disposition},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
};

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
    #[serde(rename = "timed_out")]
    TimedOut,
}

impl State {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Claimed | Self::Running | Self::Heartbeat | Self::Waiting
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "trigger", rename_all = "camelCase")]
pub(crate) enum Admission {
    Scheduled { claimed_at_ms: i64, slot: Slot },
    Manual { claimed_at_ms: i64 },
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
    #[serde(skip_serializing_if = "Option::is_none")]
    admission: Option<Admission>,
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
            admission: None,
            late,
            pid: None,
            session: None,
            reason: None,
            approval: None,
            stopping: false,
        })
    }

    pub(crate) fn admit_scheduled(&mut self, slot: Slot) {
        self.admission = Some(Admission::Scheduled {
            claimed_at_ms: self.at_ms,
            slot,
        });
    }

    pub(crate) fn admit_manual(&mut self) {
        self.admission = Some(Admission::Manual {
            claimed_at_ms: self.at_ms,
        });
    }

    pub(crate) fn is_manual(&self) -> bool {
        matches!(self.admission, Some(Admission::Manual { .. }))
    }

    fn valid_admission(&self, job: &Job, clock: &dyn Clock, can_resume: bool) -> bool {
        match self.admission {
            Some(Admission::Manual { claimed_at_ms }) => {
                let key = if matches!(job.definition.schedule, Schedule::Once { .. }) {
                    job.key()
                } else {
                    Occurrence::manual(&job.id, claimed_at_ms)
                };
                self.occurrence == key
                    && !self.late
                    && (!can_resume || claimed_at_ms <= clock.now())
                    && job
                        .expires_ms
                        .is_none_or(|expires| claimed_at_ms <= expires)
            }
            Some(Admission::Scheduled {
                claimed_at_ms,
                slot,
            }) => {
                let Some(first) = job.first_slot else {
                    return false;
                };
                let schedule = &job.definition.schedule;
                let valid_slot = match schedule {
                    Schedule::Once { at_ms } => slot == Slot::instant(*at_ms),
                    Schedule::Every { minutes } => {
                        let span = i128::from(slot.due_ms) - i128::from(first.due_ms);
                        slot.date.is_none() && span >= 0
                            && span % (i128::from(*minutes) * i128::from(MINUTE_MS)) == 0
                    }
                    Schedule::Daily { .. } | Schedule::Weekdays { .. } => {
                        slot.date.is_some_and(|date| {
                            first.date.is_some_and(|first| date >= first)
                                && !matches!(schedule, Schedule::Weekdays { days, .. } if !days.contains(&date.weekday()))
                        }) && (!can_resume || schedule.refresh(clock, slot).is_ok_and(|due| due == slot))
                    }
                };
                valid_slot
                    && self.occurrence == job.key_for(slot)
                    && disposition(claimed_at_ms, slot, job.grace_ms, job.expires_ms)
                        == (Due::Fire { late: self.late })
                    && (!can_resume || claimed_at_ms <= clock.now())
            }
            None => false,
        }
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
    run_ids: BTreeSet<String>,
    active_jobs: BTreeSet<String>,
}

impl Journal {
    #[cfg(test)]
    fn read(lock: &Locked<'_>) -> io::Result<Self> {
        Self::read_history(lock, None)
    }

    pub fn read_at(lock: &Locked<'_>, clock: &dyn Clock) -> io::Result<Self> {
        let jobs = lock.checked_jobs()?;
        Self::read_history(lock, Some((&jobs, clock)))
    }

    fn read_history(lock: &Locked<'_>, context: Option<(&[Job], &dyn Clock)>) -> io::Result<Self> {
        let mut journal = Self {
            latest: BTreeMap::new(),
            run_ids: BTreeSet::new(),
            active_jobs: BTreeSet::new(),
        };
        let jobs = context.map(|(jobs, _)| {
            jobs.iter()
                .map(|job| (job.id.as_str(), job))
                .collect::<BTreeMap<_, _>>()
        });
        for row in lock.runs()? {
            if row.state == State::LockRecovered
                && row.job_id.is_empty()
                && row.occurrence.is_empty()
            {
                continue;
            }
            let first_claim = row.state == State::Claimed && journal.get(&row.occurrence).is_none();
            if first_claim
                && let Some((_, clock)) = context
                && let Some(job) = jobs.as_ref().and_then(|jobs| jobs.get(row.job_id.as_str()))
                && job.approved_hash.as_deref() == Some(&row.job_hash)
                && !row.valid_admission(job, clock, false)
            {
                return lock.reject_journal("invalid dispatch claim");
            }
            if !journal.accepts(&row) {
                return lock.reject_journal("invalid dispatch run transition");
            }
            journal.observe(row);
        }
        if let Some((_, clock)) = context {
            for row in journal.entries().filter(|row| row.state == State::Claimed) {
                let approved = jobs
                    .as_ref()
                    .and_then(|jobs| jobs.get(row.job_id.as_str()))
                    .is_some_and(|job| {
                        job.approved_hash.as_deref() == Some(&row.job_hash)
                            && row.valid_admission(job, clock, true)
                    });
                if !approved {
                    return lock.reject_journal("dispatch claim is not an approved due slot");
                }
            }
        }
        Ok(journal)
    }

    pub fn get(&self, key: &str) -> Option<&Run> {
        self.latest.get(key)
    }

    pub fn entries(&self) -> impl Iterator<Item = &Run> {
        self.latest.values()
    }

    pub(crate) fn claim(&mut self, lock: &Locked<'_>, mut new: Run) -> io::Result<Run> {
        if let Some(existing) = self.get(&new.occurrence) {
            return Ok(existing.clone());
        }
        if self.active_jobs.contains(&new.job_id) {
            new.transition(
                State::Missed,
                new.at_ms,
                Some("job already has an active run"),
            );
        }
        self.record(lock, new.clone())?;
        Ok(new)
    }

    pub(crate) fn record(&mut self, lock: &Locked<'_>, run: Run) -> io::Result<()> {
        if !self.accepts(&run) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid dispatch run transition",
            ));
        }
        lock.append(&run)?;
        self.observe(run);
        Ok(())
    }

    pub(crate) fn retire_claim(
        &mut self,
        lock: &Locked<'_>,
        job_id: &str,
        now: i64,
    ) -> io::Result<()> {
        let pending = self
            .entries()
            .find(|run| run.job_id == job_id && run.state == State::Claimed)
            .cloned();
        if let Some(mut run) = pending {
            run.transition(
                State::Cancelled,
                now,
                Some("job approval replaced or removed"),
            );
            self.record(lock, run)?;
        }
        Ok(())
    }

    fn observe(&mut self, run: Run) {
        self.run_ids.insert(run.run_id.clone());
        if run.active() {
            self.active_jobs.insert(run.job_id.clone());
        } else if self.get(&run.occurrence).is_some_and(Run::active) {
            self.active_jobs.remove(&run.job_id);
        }
        self.latest.insert(run.occurrence.clone(), run);
    }

    fn accepts(&self, next: &Run) -> bool {
        use State::*;
        if next.job_id.is_empty()
            || next.run_id.is_empty()
            || !next
                .occurrence
                .strip_prefix(&next.job_id)
                .is_some_and(|suffix| suffix.starts_with(':'))
            || (next.stopping && !matches!(next.state, Cancelled | TimedOut))
            || (next.approval.is_some() != (next.state == Waiting))
        {
            return false;
        }
        let Some(prev) = self.get(&next.occurrence) else {
            return !self.run_ids.contains(&next.run_id)
                && !(next.active() && self.active_jobs.contains(&next.job_id))
                && matches!(next.state, Claimed | Missed | Expired)
                && next.pid.is_none();
        };
        if prev.run_id != next.run_id
            || prev.job_id != next.job_id
            || prev.job_hash != next.job_hash
            || prev.admission != next.admission
            || prev.late != next.late
        {
            return false;
        }
        match (prev.state, next.state) {
            (Claimed, Running) => next.pid.is_none(),
            (Claimed, Paused | Cancelled) => true,
            (Running, Running) => prev.pid.is_none() && next.pid.is_some_and(|pid| pid != 0),
            (Running | Heartbeat, Heartbeat | Done | Waiting) => {
                prev.pid.is_some() && prev.pid == next.pid
            }
            (Running | Heartbeat, Failed | Paused | Cancelled | TimedOut)
            | (Waiting, Cancelled) => prev.pid == next.pid,
            (Cancelled, Cancelled) | (TimedOut, TimedOut) => {
                prev.stopping && !next.stopping && next.pid.is_none()
            }
            (Cancelled | TimedOut, Paused) => prev.stopping,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fixture::Home, store::Store};

    #[test]
    fn terminal_one_shot_history_cannot_start_again() {
        let home = Home::new();
        let store = Store::new(&home.0);
        let lock = store.lock(1).unwrap().unwrap();
        let first = Run::new("job", "job:once", "hash", 1, false).unwrap();
        let mut running = first.clone();
        running.transition(State::Running, 1, None);
        let mut spawned = running.clone();
        spawned.pid = Some(42);
        let mut done = spawned.clone();
        done.transition(State::Done, 2, None);
        for row in [
            first,
            running,
            spawned,
            done,
            Run::new("job", "job:once", "hash", 3, false).unwrap(),
        ] {
            lock.append(&row).unwrap();
        }
        assert!(Journal::read(&lock).is_err());
        assert!(store.root.join("quarantine/runs.jsonl/original").is_file());
    }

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
        let first = journal
            .claim(&lock, Run::new("job", &key, "hash", 0, false).unwrap())
            .unwrap();
        assert_eq!(first.state, State::Claimed);
        assert!(store.lock(1).unwrap().is_none());
        drop(lock);
        let lock = store.lock(2).unwrap().unwrap();
        let mut journal = Journal::read(&lock).unwrap();
        let second = journal
            .claim(&lock, Run::new("job", &key, "hash", 2, true).unwrap())
            .unwrap();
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
            .claim(&lock, Run::new("job", "job:0", "hash", 0, false).unwrap())
            .unwrap();
        let second = journal
            .claim(
                &lock,
                Run::new("job", "job:900000", "hash", 900000, false).unwrap(),
            )
            .unwrap();
        assert_eq!(second.state, State::Missed);
        assert_eq!(
            journal
                .claim(
                    &lock,
                    Run::new("job", "job:900000", "hash", 900000, false).unwrap()
                )
                .unwrap()
                .run_id,
            second.run_id
        );
        assert_eq!(lock.runs().unwrap().len(), 2);
    }
}
