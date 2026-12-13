//! A scripted provider for offline turns and tests.

use std::time::{Duration, Instant};

use crate::{Item, ItemId, Stop, Stream};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Step {
    /// Continue the open assistant message, starting one if none is open.
    Text(String),
    /// One complete reasoning item.
    Reasoning(String),
    /// One complete tool call, with its arguments in a single delta.
    ToolCall {
        call_id: String,
        name: String,
        arguments: String,
    },
    /// Wait for this long unless the turn stops first.
    Pause(Duration),
    /// End the reply with a provider failure.
    Fail,
}

/// Plays the steps in order. A message stays open across pauses and ends
/// when another item starts; the turn completes one left open at the end.
pub fn play(steps: &[Step], stream: &mut Stream<'_>) -> Result<(), Stop> {
    let mut message: Option<ItemId> = None;
    for step in steps {
        match step {
            Step::Text(text) => {
                let id = match message {
                    Some(id) => id,
                    None => *message.insert(stream.start(Item::message())?),
                };
                stream.delta(id, text)?;
            }
            Step::Reasoning(text) => {
                end(&mut message, stream)?;
                whole(stream, Item::reasoning(), text)?;
            }
            Step::ToolCall {
                call_id,
                name,
                arguments,
            } => {
                end(&mut message, stream)?;
                whole(stream, Item::tool_call(call_id, name), arguments)?;
            }
            // A deadline past the clock's range waits until the turn stops.
            Step::Pause(duration) => stream.wait_until(Instant::now().checked_add(*duration))?,
            Step::Fail => return Err(Stop::Provider),
        }
    }
    Ok(())
}

fn end(message: &mut Option<ItemId>, stream: &mut Stream<'_>) -> Result<(), Stop> {
    match message.take() {
        Some(id) => stream.complete(id),
        None => Ok(()),
    }
}

fn whole(stream: &mut Stream<'_>, item: Item, content: &str) -> Result<(), Stop> {
    let id = stream.start(item)?;
    if !content.is_empty() {
        stream.delta(id, content)?;
    }
    stream.complete(id)
}
