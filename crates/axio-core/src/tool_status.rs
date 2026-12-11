//! Tool status text as emitted and stored in session results. Front ends can
//! use these strings to recognise outcomes in saved transcripts.

// Keep static text in the format string so formatting it takes no extra
// arguments in the release binary. This also defines the public constants.
macro_rules! tool_status_text {
    (USER_DECLINED) => {
        "the user declined this call"
    };
    (DENY_RULE_PREFIX) => {
        "denied by the rule "
    };
    (HOOK_BLOCKED) => {
        "blocked by a hook"
    };
    (WORK_SCOPE_REFUSAL_PREFIX) => {
        "Refused by axio work's scope: "
    };
    (PERMISSION_WITHOUT_PROMPT) => {
        " needs permission and there is no one to ask; the user can allow it with "
    };
    (NOT_RUN_PREFIX) => {
        "not run:"
    };
    (NOT_FINISHED_PREFIX) => {
        "not finished:"
    };
    (HOOK_ENDED_TURN_PREFIX) => {
        concat!(
            tool_status_text!(NOT_RUN_PREFIX),
            " a hook ended the turn ("
        )
    };
    (POST_TOOL_USE_MARKER) => {
        "[PostToolUse hook]"
    };
    (BASH_EXIT_CODE_PREFIX) => {
        "[exit code "
    };
}
pub(crate) use tool_status_text;

pub const USER_DECLINED: &str = tool_status_text!(USER_DECLINED);
pub const DENY_RULE_PREFIX: &str = tool_status_text!(DENY_RULE_PREFIX);
/// The default hook reason and the beginning of a hook refusal.
pub const HOOK_BLOCKED: &str = tool_status_text!(HOOK_BLOCKED);
pub const PLAN_MODE_DENIAL: &str = "plan mode: files and commands are read-only; propose a plan instead, and the user will switch modes to carry it out";
pub const WORK_SCOPE_REFUSAL_PREFIX: &str = tool_status_text!(WORK_SCOPE_REFUSAL_PREFIX);
/// Follows the tool name in a refusal and precedes suggestions for allowing it.
pub const PERMISSION_WITHOUT_PROMPT: &str = tool_status_text!(PERMISSION_WITHOUT_PROMPT);

pub const NOT_RUN_PREFIX: &str = tool_status_text!(NOT_RUN_PREFIX);
pub const NOT_FINISHED_PREFIX: &str = tool_status_text!(NOT_FINISHED_PREFIX);
pub const HOOK_ENDED_TURN_PREFIX: &str = tool_status_text!(HOOK_ENDED_TURN_PREFIX);
pub const SKIPPED_AFTER_STOP: &str = concat!(
    tool_status_text!(NOT_RUN_PREFIX),
    " the user stopped the turn"
);
pub const TURN_LIMIT_REACHED: &str = concat!(
    tool_status_text!(NOT_RUN_PREFIX),
    " the turn limit was reached"
);
pub const INTERRUPTED_BEFORE_RUN: &str = "interrupted before the tool ran";
/// Ends the output of a command the user stopped.
pub const STOPPED: &str = "[stopped by the user]";

pub const POST_TOOL_USE_MARKER: &str = tool_status_text!(POST_TOOL_USE_MARKER);
pub const BASH_EXIT_CODE_PREFIX: &str = tool_status_text!(BASH_EXIT_CODE_PREFIX);

#[cfg(test)]
mod tests {
    #[test]
    fn each_status_is_used_by_an_emitter() {
        let agent = include_str!("agent.rs");
        let permissions = include_str!("permissions.rs");
        let tools = include_str!("tools.rs");
        let emitters = [
            (agent, "Some(USER_DECLINED.into())"),
            (agent, "tool_status_text!(USER_DECLINED)"),
            (permissions, "tool_status_text!(DENY_RULE_PREFIX)"),
            (agent, "tool_status_text!(HOOK_BLOCKED)"),
            (permissions, "Verdict::Deny(PLAN_MODE_DENIAL.into())"),
            (
                include_str!("scope.rs"),
                "tool_status_text!(WORK_SCOPE_REFUSAL_PREFIX)",
            ),
            (agent, "tool_status_text!(NOT_RUN_PREFIX)"),
            (agent, "tool_status_text!(PERMISSION_WITHOUT_PROMPT)"),
            (agent, "tool_status_text!(HOOK_ENDED_TURN_PREFIX)"),
            (agent, "Err(SKIPPED_AFTER_STOP.into())"),
            (agent, "output: TURN_LIMIT_REACHED.into()"),
            (
                include_str!("session.rs"),
                "output: INTERRUPTED_BEFORE_RUN.into()",
            ),
            (agent, "tool_status_text!(POST_TOOL_USE_MARKER)"),
            (tools, "tool_status_text!(BASH_EXIT_CODE_PREFIX)"),
            (tools, "format!(\"{text}\\n{STOPPED}\")"),
            (
                include_str!("subagent.rs"),
                "tool_status_text!(NOT_FINISHED_PREFIX)",
            ),
        ];

        let missing: Vec<_> = emitters
            .into_iter()
            .filter_map(|(source, emitter)| {
                let production = source.split("\nmod tests {").next().unwrap();
                (!production.contains(emitter)).then_some(emitter)
            })
            .collect();
        assert!(missing.is_empty(), "missing status emitters: {missing:#?}");
    }
}
