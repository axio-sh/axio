//! Tool status text as emitted and stored in session results. Front ends can
//! use these strings to recognise outcomes in saved transcripts.

pub const USER_DECLINED: &str = "the user declined this call";
pub const DENY_RULE_PREFIX: &str = "denied by the rule ";
/// The default hook reason and the beginning of a hook refusal.
pub const HOOK_BLOCKED: &str = "blocked by a hook";
pub const PLAN_MODE_DENIAL: &str = "plan mode: files and commands are read-only; propose a plan instead, and the user will switch modes to carry it out";
pub const WORK_SCOPE_REFUSAL_PREFIX: &str = "Refused by axio work's scope: ";
/// Follows the tool name in a refusal and precedes suggestions for allowing it.
pub const PERMISSION_WITHOUT_PROMPT: &str =
    " needs permission and there is no one to ask; the user can allow it with ";

pub const NOT_RUN_PREFIX: &str = "not run:";
pub const NOT_FINISHED_PREFIX: &str = "not finished:";
pub const HOOK_ENDED_TURN_PREFIX: &str = "not run: a hook ended the turn (";
pub const SKIPPED_AFTER_STOP: &str = "not run: the user stopped the turn";
pub const TURN_LIMIT_REACHED: &str = "not run: the turn limit was reached";
pub const INTERRUPTED_BEFORE_RUN: &str = "interrupted before the tool ran";
/// Ends the output of a command the user stopped.
pub const STOPPED: &str = "[stopped by the user]";

pub const POST_TOOL_USE_MARKER: &str = "[PostToolUse hook]";
pub const BASH_EXIT_CODE_PREFIX: &str = "[exit code ";

#[cfg(test)]
mod tests {
    #[test]
    fn each_status_is_used_by_an_emitter() {
        let agent = include_str!("agent.rs");
        let permissions = include_str!("permissions.rs");
        let tools = include_str!("tools.rs");
        let emitters = [
            (agent, "Some(USER_DECLINED.into())"),
            (agent, "format!(\"{USER_DECLINED}{why}\")"),
            (permissions, "format!(\"{DENY_RULE_PREFIX}{r}\")"),
            (agent, "format!(\"{HOOK_BLOCKED}: {reason}\")"),
            (permissions, "Verdict::Deny(PLAN_MODE_DENIAL.into())"),
            (
                include_str!("scope.rs"),
                "format!(\"{WORK_SCOPE_REFUSAL_PREFIX}{given}: {why}.\")",
            ),
            (
                agent,
                "{NOT_RUN_PREFIX} {name}{PERMISSION_WITHOUT_PROMPT}{how}",
            ),
            (agent, "format!(\"{HOOK_ENDED_TURN_PREFIX}{reason})\")"),
            (agent, "Err(SKIPPED_AFTER_STOP.into())"),
            (agent, "output: TURN_LIMIT_REACHED.into()"),
            (
                include_str!("session.rs"),
                "output: INTERRUPTED_BEFORE_RUN.into()",
            ),
            (agent, "format!(\"{POST_TOOL_USE_MARKER} {reason}\")"),
            (
                tools,
                "format!(\"{text}\\n{BASH_EXIT_CODE_PREFIX}{code}]\")",
            ),
            (tools, "format!(\"{text}\\n{STOPPED}\")"),
            (
                include_str!("subagent.rs"),
                "format!(\"{NOT_FINISHED_PREFIX} {STOPPED}\")",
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
