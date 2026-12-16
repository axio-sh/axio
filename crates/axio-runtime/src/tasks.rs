//! A model-supplied list of work on the active session branch.

use axio_core::{Effect, Tool};
use serde::Deserialize;
use serde_json::json;

pub const NAME: &str = "update_tasks";
const LIMIT: usize = 12;
const TITLE: usize = 120;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    tasks: Vec<Task>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Task {
    title: String,
    status: State,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
enum State {
    Pending,
    Active,
    Done,
}

pub fn tool() -> Tool {
    Tool::new(NAME, format!(
        "Replace the visible task list for multi-step work. Send all tasks in order, at most {LIMIT}. Use short single-line titles up to {TITLE} characters. Status is pending, active (at most one), or done. Update as work progresses. An empty list clears it."
    ), json!({
        "type":"object","required":["tasks"],"additionalProperties":false,
        "properties":{"tasks":{"type":"array","items":{
            "type":"object","required":["title","status"],"additionalProperties":false,
            "properties":{"title":{"type":"string"},"status":{"type":"string"}}
        }}}
    }), Effect::Mutating).expect("valid task list schema")
}

impl Plan {
    pub fn parse(arguments: &str) -> Result<Self, String> {
        let mut plan: Self = serde_json::from_str(arguments).map_err(|_| {
            "Provide tasks with a title and status pending, active or done.".to_owned()
        })?;
        if plan.tasks.len() > LIMIT {
            return Err(format!("Use at most {LIMIT} tasks."));
        }
        let mut active = false;
        for task in &mut plan.tasks {
            if task.status == State::Active && std::mem::replace(&mut active, true) {
                return Err("Mark only one task active.".into());
            }
            if task.title.trim().is_empty()
                || task.title.chars().any(char::is_control)
                || task.title.chars().count() > TITLE
            {
                return Err(format!(
                    "Use a single line of 1 to {TITLE} characters for each task title."
                ));
            }
            task.title = task.title.trim().to_owned();
        }
        Ok(plan)
    }

    pub fn progress(&self) -> Option<String> {
        let total = self.tasks.len();
        if total == 0 {
            return None;
        }
        let done = self
            .tasks
            .iter()
            .filter(|t| t.status == State::Done)
            .count();
        let focus = self
            .tasks
            .iter()
            .find(|t| t.status == State::Active)
            .or_else(|| self.tasks.iter().find(|t| t.status == State::Pending));
        let label = focus.map_or("Complete", |t| t.title.as_str());
        Some(format!("Tasks {done}/{total} · {label}"))
    }

    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.tasks.iter().map(|task| {
            let mark = match task.status {
                State::Active => ">",
                State::Pending => " ",
                State::Done => "x",
            };
            format!("[{mark}] {}", task.title)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_lists_are_bounded_and_can_be_cleared() {
        let task = json!({"title":"Check", "status":"done"});
        let full = json!({"tasks":vec![task.clone(); LIMIT]}).to_string();
        tool().validate(&full).unwrap();
        assert_eq!(
            Plan::parse(&full).unwrap().progress().unwrap(),
            "Tasks 12/12 · Complete"
        );
        assert!(Plan::parse(&json!({"tasks":vec![task; LIMIT+1]}).to_string()).is_err());
        assert_eq!(Plan::parse(r#"{"tasks":[]}"#).unwrap().progress(), None);
        for title in ["", " ", "line\nbreak", "\x1b[1m", &"a".repeat(TITLE + 1)] {
            assert!(
                Plan::parse(&json!({"tasks":[{"title":title,"status":"active"}]}).to_string())
                    .is_err()
            );
        }
    }
}
