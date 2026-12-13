use std::borrow::Cow;
use std::ops::ControlFlow::{self, Break, Continue};

use serde::Deserialize;

use super::{Error, Stream, Usage};

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    sequence_number: u64,
    response: Option<Response>,
    output_index: Option<usize>,
    item: Option<Item>,
    #[serde(borrow, default)]
    item_id: Cow<'a, str>,
    content_index: Option<usize>,
    part: Option<Part>,
    #[serde(borrow, default)]
    delta: Cow<'a, str>,
    text: Option<String>,
}

#[derive(Deserialize)]
struct Response {
    id: String,
    status: String,
    #[serde(default, deserialize_with = "snapshot")]
    output: Vec<Item>,
    usage: Option<Tokens>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    role: Option<String>,
    status: Option<String>,
    #[serde(default, deserialize_with = "snapshot")]
    content: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

// At most one opaque reasoning item and one assistant message. Reject
// oversized arrays while parsing, before allocating a full collection.
fn snapshot<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Snapshot<T>(std::marker::PhantomData<T>);

    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Snapshot<T> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded snapshot")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut items = Vec::new();
            while items.len() < 2 {
                let Some(item) = seq.next_element()? else {
                    return Ok(items);
                };
                items.push(item);
            }
            if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                return Err(serde::de::Error::custom("unexpected extra item"));
            }
            Ok(items)
        }
    }

    deserializer.deserialize_seq(Snapshot(std::marker::PhantomData))
}

#[derive(Deserialize)]
struct Tokens {
    input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
    input_tokens_details: Option<InputDetails>,
    output_tokens_details: Option<OutputDetails>,
}

#[derive(Deserialize)]
struct InputDetails {
    cached_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct OutputDetails {
    reasoning_tokens: Option<u64>,
}

impl Tokens {
    fn checked(self) -> Result<Usage, Error> {
        let usage = Usage {
            input: self.input_tokens,
            output: self.output_tokens,
            total: self.total_tokens,
            cached: self.input_tokens_details.and_then(|d| d.cached_tokens),
            reasoning: self.output_tokens_details.and_then(|d| d.reasoning_tokens),
        };
        if usage.input.checked_add(usage.output) != Some(usage.total)
            || usage.cached.is_some_and(|n| n > usage.input)
            || usage.reasoning.is_some_and(|n| n > usage.output)
        {
            return Err(Error::Protocol);
        }
        Ok(usage)
    }
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Start,
    Created,
    Ready,
    Reasoning,
    Message,
    Text,
    TextDone,
    PartDone,
    MessageDone,
}

#[derive(Default)]
pub(super) struct State {
    phase: Phase,
    next: Option<u64>,
    response: String,
    reasoning: Option<String>,
    message: String,
    output_bytes: usize,
    meaningful: bool,
}

impl State {
    pub(super) fn accept(
        &mut self,
        name: &str,
        data: &str,
        stream: &mut Stream<'_>,
    ) -> Result<ControlFlow<Option<Usage>>, Error> {
        use Phase::*;

        let event: Event<'_> = serde_json::from_str(data).map_err(|_| Error::Protocol)?;
        if (!name.is_empty() && name != event.kind)
            || self.next.is_some_and(|n| n != event.sequence_number)
        {
            return Err(Error::Protocol);
        }
        self.next = Some(event.sequence_number.checked_add(1).ok_or(Error::Protocol)?);
        let index = usize::from(self.reasoning.is_some());
        let at_part = event.output_index == Some(index)
            && event.item_id == self.message
            && event.content_index == Some(0);

        match event.kind.as_ref() {
            "error" => return Err(Error::Failed),
            "response.created" if self.phase == Start => {
                let response = event.response.ok_or(Error::Protocol)?;
                if response.id.is_empty()
                    || response.status != "in_progress"
                    || !response.output.is_empty()
                {
                    return Err(Error::Protocol);
                }
                self.response = response.id;
                self.phase = Created;
            }
            "response.in_progress" if self.phase == Created => {
                let response = self.response(event.response, "in_progress")?;
                if !response.output.is_empty() {
                    return Err(Error::Protocol);
                }
                self.phase = Ready;
            }
            "response.output_item.added" if matches!(self.phase, Created | Ready) => {
                let item = event.item.ok_or(Error::Protocol)?;
                if event.output_index != Some(index) || item.id.is_empty() || !item.content.is_empty()
                {
                    return Err(Error::Protocol);
                }
                match item.kind.as_str() {
                    "reasoning" if index == 0 => {
                        self.reasoning = Some(item.id);
                        self.phase = Reasoning;
                    }
                    "message"
                        if item.role.as_deref() == Some("assistant")
                            && item.status.as_deref() == Some("in_progress")
                            && self.reasoning.as_ref() != Some(&item.id) =>
                    {
                        self.message = item.id;
                        self.phase = Message;
                    }
                    _ => return Err(Error::Protocol),
                }
            }
            "response.output_item.done" if self.phase == Reasoning => {
                let item = event.item.ok_or(Error::Protocol)?;
                if event.output_index != Some(0) || !self.is_reasoning(&item) {
                    return Err(Error::Protocol);
                }
                self.phase = Ready;
            }
            "response.content_part.added" if self.phase == Message && at_part => {
                let part = event.part.ok_or(Error::Protocol)?;
                match part.kind.as_str() {
                    "output_text" if part.text.as_deref() == Some("") => self.phase = Text,
                    "refusal" => return Err(Error::Refusal),
                    _ => return Err(Error::Protocol),
                }
            }
            "response.output_text.delta" if self.phase == Text && at_part => {
                if event.delta.is_empty() {
                    return Err(Error::Protocol);
                }
                self.output_bytes += event.delta.len();
                if self.output_bytes > 256 * 1024 {
                    return Err(Error::Limit);
                }
                self.meaningful |= !event.delta.trim().is_empty();
                stream.text(&event.delta).map_err(Error::Stopped)?;
            }
            "response.output_text.done" if self.phase == Text && at_part => {
                if !self.meaningful || event.text.ok_or(Error::Protocol)?.len() != self.output_bytes {
                    return Err(Error::Protocol);
                }
                self.phase = TextDone;
            }
            "response.content_part.done" if self.phase == TextDone && at_part => {
                self.check_part(&event.part.ok_or(Error::Protocol)?)?;
                self.phase = PartDone;
            }
            "response.output_item.done" if self.phase == PartDone => {
                if event.output_index != Some(index) {
                    return Err(Error::Protocol);
                }
                self.check_message(&event.item.ok_or(Error::Protocol)?)?;
                self.phase = MessageDone;
            }
            "response.completed" if self.phase == MessageDone => {
                let response = self.response(event.response, "completed")?;
                match response.output.as_slice() {
                    [message] if index == 0 => self.check_message(message)?,
                    [reasoning, message] if self.is_reasoning(reasoning) => {
                        self.check_message(message)?;
                    }
                    _ => return Err(Error::Protocol),
                }
                return Ok(Break(response.usage.map(Tokens::checked).transpose()?));
            }
            "response.failed" => {
                self.response(event.response, "failed")?;
                return Err(Error::Failed);
            }
            "response.incomplete" => {
                self.response(event.response, "incomplete")?;
                return Err(Error::Incomplete);
            }
            _ => return Err(Error::Protocol),
        }
        Ok(Continue(()))
    }

    fn response(&self, response: Option<Response>, status: &str) -> Result<Response, Error> {
        let response = response.ok_or(Error::Protocol)?;
        if self.phase == Phase::Start || response.id != self.response || response.status != status {
            return Err(Error::Protocol);
        }
        Ok(response)
    }

    fn is_reasoning(&self, item: &Item) -> bool {
        item.kind == "reasoning" && self.reasoning.as_ref() == Some(&item.id)
    }

    fn check_message(&self, item: &Item) -> Result<(), Error> {
        if item.kind != "message"
            || item.id != self.message
            || item.role.as_deref() != Some("assistant")
            || item.status.as_deref() != Some("completed")
        {
            return Err(Error::Protocol);
        }
        let [part] = item.content.as_slice() else {
            return Err(Error::Protocol);
        };
        self.check_part(part)
    }

    fn check_part(&self, part: &Part) -> Result<(), Error> {
        if part.kind != "output_text" || part.text.as_ref().map(String::len) != Some(self.output_bytes)
        {
            return Err(Error::Protocol);
        }
        Ok(())
    }
}
