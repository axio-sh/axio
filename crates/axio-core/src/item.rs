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
    Message,
    Reasoning,
    ToolCall,
}

/// One unit of a turn's output. Deltas append to its content.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Item {
    /// Assistant text for the user.
    Message { text: String },
    /// Model reasoning. Hosts decide whether to show it.
    Reasoning { text: String },
    /// A request to run a tool. The arguments are complete only once the
    /// item completes without a stop. Core does not run tools yet.
    ToolCall {
        call_id: String,
        name: String,
        arguments: String,
    },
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
            Item::Message { .. } => Kind::Message,
            Item::Reasoning { .. } => Kind::Reasoning,
            Item::ToolCall { .. } => Kind::ToolCall,
        }
    }

    pub(crate) fn content_mut(&mut self) -> &mut String {
        match self {
            Item::Message { text } | Item::Reasoning { text } => text,
            Item::ToolCall { arguments, .. } => arguments,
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
    /// `stop` is set when the turn stopped before the provider completed it.
    ItemCompleted {
        id: ItemId,
        item: &'a Item,
        stop: Option<Stop>,
    },
    TurnEnded {
        outcome: Result<(), Stop>,
    },
}
