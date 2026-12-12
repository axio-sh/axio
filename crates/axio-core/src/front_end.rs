//! Blocking front-end callbacks for one session. Events borrow their payloads
//! for the duration of the call. A GUI can construct its adapter on a worker,
//! or move a `FrontEnd + Send` there, and forward owned updates to its UI thread.

use crate::cost::Spend;
use crate::message::Block;
use crate::provider::{Stop, Usage};
use crate::tool_status::ASK_USER_UNAVAILABLE;
use crate::tool_types::{Answer, Question};
use serde_json::Value;
use std::sync::Arc;

/// The caller owns the adapter and invokes it on the thread running the turn.
/// A blocking question should return on cancellation or connection closure.
pub trait FrontEnd {
    /// Receives an update at the point it occurs, in turn order.
    fn event(&mut self, event: Event<'_>);

    /// Whether the caller should stop the turn. Polled while work is in flight.
    fn interrupted(&mut self) -> bool {
        false
    }

    /// Installs a callback to call after making input available to `interrupted`.
    /// Adapters can clone it for each input producer. `None` ends the
    /// registration, and polling still works without one.
    fn set_input_waker(&mut self, _: Option<InputWake>) {}

    /// Takes queued messages to include with the next tool results.
    fn take_steered(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Whether a permission question can reach a person.
    fn can_ask_permission(&self) -> bool {
        false
    }

    /// Chooses a zero-based option. Closing the question returns `None`.
    fn permission(&mut self, _: Permission<'_>) -> Option<usize> {
        None
    }

    /// Asks a model's multiple-choice question in a front end with a user.
    fn answer_question(&mut self, _: Question<'_>) -> Result<Answer, &'static str> {
        Err(ASK_USER_UNAVAILABLE)
    }

    /// Asks a yes/no question. The default answer is no.
    fn confirm(&mut self, _: &str) -> bool {
        false
    }

    /// Runs a tool the front end owns. Returns `None` to use the local runner.
    fn remote_tool(&mut self, _: &str, _: &Value) -> Option<ToolReply> {
        None
    }
}

/// Wakes the turn thread from an input-producing thread.
pub type InputWake = Arc<dyn Fn() + Send + Sync>;

/// A tool result and any image blocks to send to the model.
pub type ToolReply = (Result<String, String>, Vec<Block>);

/// An ordered permission picker. The core interprets the selected index.
#[derive(Clone, Copy, Debug)]
pub struct Permission<'a> {
    pub prompt: &'a str,
    pub options: &'a [String],
    /// The tool and input for a local call. Relayed child questions omit them.
    pub tool: Option<(&'a str, &'a Value)>,
}

/// Notifications sent to the front end. Each streamed piece is delivered
/// separately, with its original boundaries.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Event<'a> {
    Text(&'a str),
    Thinking,
    ThinkingText(&'a str),
    ToolCallDelta(&'a str),
    ToolInputDelta(&'a str),
    /// Sent before the corresponding local permission question.
    PermissionPreview {
        name: &'a str,
        input: &'a Value,
    },
    ToolStart {
        name: &'a str,
        input: &'a Value,
    },
    ToolEnd(&'a Result<String, String>),
    /// Bash progress, between its `ToolStart` and `ToolEnd`. `Some` carries
    /// the newest non-blank line the command has printed, cleaned, each time
    /// it changes. `None` comes once, after the command ends, and only if a
    /// `Some` came before it.
    CommandLine(Option<&'a str>),
    /// Usage reported by a model reply.
    Usage(Usage),
    /// Cumulative session spend after a model reply or child result is counted.
    Cost(Spend),
    Stopped(&'a Stop),
    Waiting(&'a str),
    Notice(&'a str),
    /// The prompt returned this error.
    TurnError(&'a str),
    /// The tool just started will finish through `SubagentDone`.
    SubagentPlanned {
        call: &'a str,
        label: &'a str,
    },
    SubagentsRunning(&'a str),
    SubagentStep {
        call: &'a str,
        title: &'a str,
    },
    SubagentDone {
        call: &'a str,
        label: &'a str,
        result: &'a Result<String, String>,
        summary: &'a str,
    },
}
