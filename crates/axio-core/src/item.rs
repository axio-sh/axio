use crate::Stop;

/// Identifies an item within its turn. Ids increase in start order.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ItemId(pub(crate) u32);

impl ItemId {
    pub fn get(self) -> u32 {
        self.0
    }
}

/// What an item holds, without its content. Hosts must ignore kinds they
/// do not know.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Kind {
    Steer,
    Message,
    Reasoning,
    ToolCall,
    ToolResult,
}

/// One unit of a turn's output. Deltas append to its content.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Item {
    /// User input accepted between a tool batch and the next request.
    Steer { text: String },
    /// Assistant text for the user.
    Message { text: String },
    /// Model reasoning. Hosts decide whether to show it.
    Reasoning { text: String },
    /// A request to run a tool. The arguments are complete only once the
    /// provider completes the item. A call still open when its reply ends
    /// was cut off with the reply and is never run.
    ToolCall {
        call_id: String,
        name: String,
        arguments: String,
    },
    /// The answer to the tool call with the same id. It follows the call
    /// in the transcript, and results follow their calls' reply order.
    ToolResult {
        call_id: String,
        status: Status,
        output: String,
    },
}

/// Where a tool result came from. Only `Done` and `Failed` hold the
/// tool's own output; Axio writes every other result itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Status {
    /// The executor has the call and has not answered yet.
    Running,
    /// The tool ran and returned this output.
    Done,
    /// The tool ran and reported this failure.
    Failed,
    /// The executor had the call when the turn stopped without its answer,
    /// so the tool may have partly run.
    Interrupted,
    /// The tool never started, for this reason.
    NotRun(Reason),
}

/// Why a tool call was never run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Reason {
    /// The reply was cut off before the call's arguments were complete.
    Truncated,
    /// No declared tool has the call's name.
    Unknown,
    /// The arguments did not match the tool's parameters.
    Invalid,
    /// The approval rules did not let the call run.
    Refused,
    /// The turn stopped first, for this reason.
    Stopped(Stop),
}

impl Item {
    pub fn message() -> Self {
        Item::Message {
            text: String::new(),
        }
    }

    pub fn reasoning() -> Self {
        Item::Reasoning {
            text: String::new(),
        }
    }

    pub fn tool_call(call_id: impl Into<String>, name: impl Into<String>) -> Self {
        Item::ToolCall {
            call_id: call_id.into(),
            name: name.into(),
            arguments: String::new(),
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Item::Steer { .. } => Kind::Steer,
            Item::Message { .. } => Kind::Message,
            Item::Reasoning { .. } => Kind::Reasoning,
            Item::ToolCall { .. } => Kind::ToolCall,
            Item::ToolResult { .. } => Kind::ToolResult,
        }
    }

    pub(crate) fn content_mut(&mut self) -> &mut String {
        match self {
            Item::Steer { text } | Item::Message { text } | Item::Reasoning { text } => text,
            Item::ToolCall { arguments, .. } => arguments,
            Item::ToolResult { output, .. } => output,
        }
    }
}

/// A turn's lifecycle, keyed by item id so a host can apply each event as
/// an upsert. A turn reports `TurnStarted` first, then each item's start,
/// deltas and one completion, and `TurnEnded` last.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Event<'a> {
    TurnStarted,
    /// A turn with tools is about to send request number `step`, counting
    /// from 1. Every item started after it belongs to that step.
    StepStarted {
        step: u32,
    },
    ItemStarted {
        id: ItemId,
        item: &'a Item,
    },
    ItemDelta {
        id: ItemId,
        kind: Kind,
        delta: &'a str,
    },
    /// The item's final state, holding every delta the sink accepted.
    /// `stop` is set when the turn stopped before the item was finished.
    ItemCompleted {
        id: ItemId,
        item: &'a Item,
        stop: Option<Stop>,
    },
    /// The provider abandoned the reply in progress, which broke off, to
    /// send its request again. Every item it names was started by that
    /// reply and is void: earlier events about it, its completion
    /// included, must be dropped, and it never reaches the transcript.
    /// Ids are not reused, so later events name only new items.
    ReplyDiscarded {
        ids: &'a [ItemId],
    },
    TurnEnded {
        outcome: Result<(), Stop>,
    },
}
