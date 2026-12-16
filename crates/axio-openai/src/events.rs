use std::borrow::Cow;
use std::ops::ControlFlow::{self, Break, Continue};

use axio_core::{Item as Core, ItemId};
use serde::Deserialize;

use super::fields::{ITEM_LIMIT, Object, Str, Text, content, optional, outputs};
use super::{Busy, Error, Reasoning, Reply, SEPARATOR, Stream, TOOL_NAMESPACE, Usage, valid_id};

/// Streamed output of one reply, counting text, function arguments and
/// reasoning summaries together.
const OUTPUT_LIMIT: usize = 256 * 1024;

#[derive(Deserialize)]
struct Event<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    sequence_number: u64,
    #[serde(borrow, default, deserialize_with = "optional")]
    response: Option<Response<'a>>,
    output_index: Option<usize>,
    #[serde(borrow, default, deserialize_with = "optional")]
    item: Option<Item<'a>>,
    #[serde(borrow, default)]
    item_id: Cow<'a, str>,
    content_index: Option<usize>,
    summary_index: Option<usize>,
    #[serde(borrow, default, deserialize_with = "optional")]
    part: Option<Part<'a>>,
    #[serde(borrow, default)]
    delta: Option<Str<'a>>,
    text: Option<Text>,
    arguments: Option<Text>,
}

#[derive(Deserialize)]
struct Response<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(borrow)]
    status: Cow<'a, str>,
    #[serde(borrow, default = "no_items")]
    output: Option<Output<'a>>,
    #[serde(default, deserialize_with = "optional")]
    usage: Option<Tokens>,
}

#[derive(Deserialize)]
#[serde(transparent)]
struct Output<'a>(#[serde(borrow, deserialize_with = "outputs")] Vec<Item<'a>>);

// Preserve the distinction between a missing field and an explicit null.
fn no_items<'a>() -> Option<Output<'a>> {
    Some(Output(Vec::new()))
}

#[derive(Deserialize)]
struct Item<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow, default)]
    role: Option<Str<'a>>,
    #[serde(borrow, default)]
    status: Option<Str<'a>>,
    #[serde(borrow, default, deserialize_with = "content")]
    content: Vec<Part<'a>>,
    #[serde(borrow, default)]
    call_id: Option<Str<'a>>,
    #[serde(borrow, default)]
    namespace: Option<Str<'a>>,
    #[serde(borrow, default)]
    name: Option<Str<'a>>,
    arguments: Option<Text>,
    #[serde(borrow, default, deserialize_with = "outputs")]
    summary: Vec<Summary<'a>>,
    #[serde(borrow, default)]
    encrypted_content: Option<Str<'a>>,
}

#[derive(Deserialize)]
struct Part<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    text: Option<Text>,
}

#[derive(Deserialize)]
struct Summary<'a> {
    #[serde(rename = "type", borrow)]
    kind: Cow<'a, str>,
    #[serde(borrow)]
    text: Cow<'a, str>,
}

#[derive(Deserialize)]
struct Tokens {
    input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
    #[serde(default, deserialize_with = "optional")]
    input_tokens_details: Option<InputDetails>,
    #[serde(default, deserialize_with = "optional")]
    output_tokens_details: Option<OutputDetails>,
}

#[derive(Deserialize)]
struct InputDetails {
    cached_tokens: Option<u64>,
    #[serde(default)]
    cache_write_tokens: Option<u64>,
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
            cached: self
                .input_tokens_details
                .as_ref()
                .and_then(|d| d.cached_tokens),
            cache_write: self
                .input_tokens_details
                .as_ref()
                .and_then(|d| d.cache_write_tokens),
            reasoning: self.output_tokens_details.and_then(|d| d.reasoning_tokens),
        };
        let cache = usage
            .cached
            .unwrap_or(0)
            .checked_add(usage.cache_write.unwrap_or(0));
        if usage.input.checked_add(usage.output) != Some(usage.total)
            || cache.is_none_or(|n| n > usage.input)
            || usage.reasoning.is_some_and(|n| n > usage.output)
        {
            return Err(Error::Protocol);
        }
        Ok(usage)
    }
}

fn get<'b>(field: &'b Option<Str<'_>>) -> Option<&'b str> {
    field.as_ref().map(|value| value.0.as_ref())
}

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Start,
    Created,
    Ready,
}

/// Where a message's single output text part is.
#[derive(PartialEq)]
enum TextAt {
    Expected,
    Open,
    Done,
    PartDone,
}

/// Where a reasoning item's current summary part is.
#[derive(PartialEq)]
enum SummaryAt {
    Between,
    Open,
    Done,
}

enum Body {
    Message {
        at: TextAt,
        text: Text,
        meaningful: bool,
    },
    Reasoning {
        at: SummaryAt,
        parts: usize,
        part: Text,
        whole: Text,
        record: Option<Box<Reasoning>>,
    },
    Call {
        call_id: String,
        namespace: Option<&'static str>,
        name: String,
        arguments: Text,
        finished: bool,
    },
}

/// One output item, by output index.
struct Slot {
    id: String,
    core: ItemId,
    done: bool,
    body: Body,
}

#[derive(Default)]
pub(super) struct State {
    plan: bool,
    phase: Phase,
    next: Option<u64>,
    response: String,
    slots: Vec<Slot>,
    output: usize,
}

impl State {
    pub(super) fn chatgpt() -> Self {
        Self {
            plan: true,
            ..Self::default()
        }
    }

    fn protocol(&self, check: &'static str) -> Error {
        if self.plan {
            Error::PlanProtocol(check)
        } else {
            Error::Protocol
        }
    }

    pub(super) fn accept(
        &mut self,
        name: &str,
        data: &str,
        stream: &mut Stream<'_>,
    ) -> Result<ControlFlow<Reply>, Error> {
        let result = self.apply(name, data, stream);
        if self.plan && matches!(result, Err(Error::Protocol)) {
            // Only inspect the tag after a failure. Neither a server-supplied
            // event name nor a deserialiser message is safe to print.
            #[derive(Deserialize)]
            struct Tag<'a> {
                #[serde(rename = "type", borrow)]
                kind: Cow<'a, str>,
            }
            const KNOWN: &[&str] = &[
                "response.created",
                "response.in_progress",
                "response.output_item.added",
                "response.output_item.done",
                "response.content_part.added",
                "response.content_part.done",
                "response.output_text.delta",
                "response.output_text.done",
                "response.output_text.annotation.added",
                "response.function_call_arguments.delta",
                "response.function_call_arguments.done",
                "response.reasoning_summary_part.added",
                "response.reasoning_summary_part.done",
                "response.reasoning_summary_text.delta",
                "response.reasoning_summary_text.done",
                "response.failed",
                "response.incomplete",
            ];
            let check = match serde_json::from_str::<Tag<'_>>(data) {
                Ok(tag) if tag.kind == "response.completed" => "response.completed fields",
                Ok(tag) => KNOWN
                    .iter()
                    .copied()
                    .find(|name| *name == tag.kind)
                    .unwrap_or("unknown event"),
                Err(_) if data.trim() == "[DONE]" => "missing response.completed",
                Err(_) if self.phase != Phase::Start => "invalid event data",
                Err(_) => return result,
            };
            return Err(Error::PlanProtocol(check));
        }
        result
    }

    fn apply(
        &mut self,
        name: &str,
        data: &str,
        stream: &mut Stream<'_>,
    ) -> Result<ControlFlow<Reply>, Error> {
        use Phase::*;

        let Object(event): Object<Event<'_>> =
            serde_json::from_str(data).map_err(|_| Error::Protocol)?;
        if !name.is_empty() && name != event.kind {
            return Err(self.protocol("event name"));
        }
        if self.next.is_some_and(|n| n != event.sequence_number) {
            return Err(self.protocol("event sequence"));
        }
        if event.response.as_ref().is_some_and(|r| r.output.is_none())
            && !(self.plan && event.kind == "response.completed")
        {
            return Err(self.protocol("null response output"));
        }
        self.next = Some(
            event
                .sequence_number
                .checked_add(1)
                .ok_or(Error::Protocol)?,
        );

        match event.kind.as_ref() {
            "error" => return Err(self.fault(data)),
            "response.created" => {
                if self.phase != Start {
                    return Err(self.protocol("duplicate response.created"));
                }
                let response = event.response.ok_or(Error::Protocol)?;
                if !valid_id(&response.id)
                    || response.status != "in_progress"
                    || response.output.is_some_and(|items| !items.0.is_empty())
                {
                    return Err(Error::Protocol);
                }
                self.response = response.id.into_owned();
                self.phase = Created;
            }
            "response.in_progress" => {
                if !self.plan && (self.phase != Created || !self.slots.is_empty()) {
                    return Err(Error::Protocol);
                }
                let response = self.response(event.response, "in_progress")?;
                if response.output.is_some_and(|items| !items.0.is_empty()) {
                    return Err(Error::Protocol);
                }
                self.phase = Ready;
            }
            "response.output_item.added" if self.phase != Start => self.add(event, stream)?,
            "response.output_item.done" => {
                let item = event.item.as_ref().ok_or(Error::Protocol)?;
                let slot = slot(&mut self.slots, event.output_index, &item.id)?;
                let finished = match &slot.body {
                    Body::Message { at, .. } => *at == TextAt::PartDone,
                    Body::Reasoning { at, .. } => *at == SummaryAt::Between,
                    Body::Call { finished, .. } => *finished,
                };
                if !finished {
                    return Err(Error::Protocol);
                }
                check(slot, item, "completed")?;
                if let Body::Reasoning { record, .. } = &mut slot.body {
                    *record = Some(Box::new(Reasoning {
                        id: slot.id.clone(),
                        summary: item.summary.iter().map(|s| s.text.to_string()).collect(),
                        encrypted: get(&item.encrypted_content).map(str::to_owned),
                    }));
                }
                slot.done = true;
                stream.complete(slot.core).map_err(Error::Stopped)?;
            }
            "response.content_part.added" => {
                let slot = slot(&mut self.slots, event.output_index, &event.item_id)?;
                let Body::Message { at, .. } = &mut slot.body else {
                    return Err(Error::Protocol);
                };
                if *at != TextAt::Expected || event.content_index != Some(0) {
                    return Err(Error::Protocol);
                }
                let part = event.part.ok_or(Error::Protocol)?;
                match part.kind.as_ref() {
                    "output_text" if part.text.is_some_and(|t| t.bytes == 0) => *at = TextAt::Open,
                    "refusal" => return Err(Error::Refusal),
                    _ => return Err(Error::Protocol),
                }
            }
            "response.output_text.delta" => {
                let slot = slot(&mut self.slots, event.output_index, &event.item_id)?;
                let Body::Message {
                    at,
                    text,
                    meaningful,
                } = &mut slot.body
                else {
                    return Err(Error::Protocol);
                };
                if *at != TextAt::Open || event.content_index != Some(0) {
                    return Err(Error::Protocol);
                }
                let delta = get(&event.delta).ok_or(Error::Protocol)?;
                if self.plan && delta.is_empty() {
                    return Ok(Continue(()));
                }
                admit(&mut self.output, delta)?;
                text.append(delta);
                *meaningful |= !delta.trim().is_empty();
                stream.delta(slot.core, delta).map_err(Error::Stopped)?;
            }
            "response.output_text.done" => {
                let slot = slot(&mut self.slots, event.output_index, &event.item_id)?;
                let Body::Message {
                    at,
                    text,
                    meaningful,
                } = &mut slot.body
                else {
                    return Err(Error::Protocol);
                };
                if *at != TextAt::Open
                    || event.content_index != Some(0)
                    || !*meaningful
                    || event.text.as_ref() != Some(text)
                {
                    return Err(Error::Protocol);
                }
                *at = TextAt::Done;
            }
            "response.content_part.done" => {
                let slot = slot(&mut self.slots, event.output_index, &event.item_id)?;
                let Body::Message { at, text, .. } = &mut slot.body else {
                    return Err(Error::Protocol);
                };
                let part = event.part.as_ref().ok_or(Error::Protocol)?;
                if *at != TextAt::Done || event.content_index != Some(0) || !same_text(part, text) {
                    return Err(Error::Protocol);
                }
                *at = TextAt::PartDone;
            }
            "response.reasoning_summary_part.added" => {
                let given = event.part.as_ref().ok_or(Error::Protocol)?;
                let (
                    core,
                    Body::Reasoning {
                        at,
                        parts,
                        part,
                        whole,
                        ..
                    },
                ) = reasoning(&mut self.slots, &event)?
                else {
                    unreachable!("only reasoning items have summary parts");
                };
                if *at != SummaryAt::Between
                    || given.kind != "summary_text"
                    || given.text.as_ref().is_none_or(|t| t.bytes != 0)
                {
                    return Err(Error::Protocol);
                }
                *at = SummaryAt::Open;
                *part = Text::default();
                if *parts > 0 {
                    admit(&mut self.output, SEPARATOR)?;
                    whole.append(SEPARATOR);
                    stream.delta(core, SEPARATOR).map_err(Error::Stopped)?;
                }
            }
            "response.reasoning_summary_text.delta" => {
                let (
                    core,
                    Body::Reasoning {
                        at, part, whole, ..
                    },
                ) = reasoning(&mut self.slots, &event)?
                else {
                    unreachable!("only reasoning items have summary parts");
                };
                if *at != SummaryAt::Open {
                    return Err(Error::Protocol);
                }
                let delta = get(&event.delta).ok_or(Error::Protocol)?;
                admit(&mut self.output, delta)?;
                part.append(delta);
                whole.append(delta);
                stream.delta(core, delta).map_err(Error::Stopped)?;
            }
            "response.reasoning_summary_text.done" => {
                let (_, Body::Reasoning { at, part, .. }) = reasoning(&mut self.slots, &event)?
                else {
                    unreachable!("only reasoning items have summary parts");
                };
                if *at != SummaryAt::Open || event.text.as_ref() != Some(part) {
                    return Err(Error::Protocol);
                }
                *at = SummaryAt::Done;
            }
            "response.reasoning_summary_part.done" => {
                let given = event.part.as_ref().ok_or(Error::Protocol)?;
                let (
                    _,
                    Body::Reasoning {
                        at, parts, part, ..
                    },
                ) = reasoning(&mut self.slots, &event)?
                else {
                    unreachable!("only reasoning items have summary parts");
                };
                if *at != SummaryAt::Done
                    || given.kind != "summary_text"
                    || given.text.as_ref() != Some(part)
                {
                    return Err(Error::Protocol);
                }
                *at = SummaryAt::Between;
                *parts += 1;
            }
            "response.function_call_arguments.delta" => {
                let slot = slot(&mut self.slots, event.output_index, &event.item_id)?;
                let Body::Call {
                    arguments,
                    finished: false,
                    ..
                } = &mut slot.body
                else {
                    return Err(Error::Protocol);
                };
                let delta = get(&event.delta).ok_or(Error::Protocol)?;
                admit(&mut self.output, delta)?;
                arguments.append(delta);
                stream.delta(slot.core, delta).map_err(Error::Stopped)?;
            }
            "response.function_call_arguments.done" => {
                let slot = slot(&mut self.slots, event.output_index, &event.item_id)?;
                let Body::Call {
                    arguments,
                    finished: finished @ false,
                    ..
                } = &mut slot.body
                else {
                    return Err(Error::Protocol);
                };
                if event.arguments.as_ref() != Some(arguments) {
                    return Err(Error::Protocol);
                }
                *finished = true;
            }
            "response.completed" if self.phase != Start => {
                let response = self
                    .response(event.response, "completed")
                    .map_err(|_| self.protocol("response.completed identity or status"))?;
                let answered = self
                    .slots
                    .iter()
                    .any(|slot| !matches!(slot.body, Body::Reasoning { .. }));
                if !answered || self.slots.iter().any(|slot| !slot.done) {
                    return Err(self.protocol("response.completed unfinished items"));
                }
                // Every item has already matched its final snapshot. Only
                // the plan route can omit the entire duplicate list. Even
                // one supplied item requires a complete, matching list.
                let output = response.output.map_or_else(Vec::new, |items| items.0);
                if !(self.plan && output.is_empty()) && output.len() != self.slots.len() {
                    return Err(self.protocol("response.completed item count"));
                }
                for (slot, item) in self.slots.iter().zip(&output) {
                    check(slot, item, "completed")
                        .map_err(|_| self.protocol("response.completed snapshot"))?;
                }
                let usage = response
                    .usage
                    .map(Tokens::checked)
                    .transpose()
                    .map_err(|_| self.protocol("response.completed usage"))?;
                let reasoning = std::mem::take(&mut self.slots)
                    .into_iter()
                    .filter_map(|slot| match slot.body {
                        Body::Reasoning { record, .. } => record.map(|record| *record),
                        _ => None,
                    })
                    .collect();
                return Ok(Break(Reply { usage, reasoning }));
            }
            "response.failed" => {
                self.response(event.response, "failed")?;
                return Err(self.fault(data));
            }
            "response.incomplete" => {
                self.response(event.response, "incomplete")?;
                return Err(Error::Incomplete);
            }
            "response.cancelled" | "response.canceled" if self.plan => {
                return Err(self.protocol("response cancelled"));
            }
            _ if self.plan && self.phase != Start => self.plan_notice(&event, data)?,
            _ => return Err(self.protocol("unexpected event before response.created")),
        }
        Ok(Continue(()))
    }

    // The plan stream can add notifications between output and completion.
    // They consume a sequence number, but cannot contribute to the reply.
    // Only inspect these extra fields on the uncommon path.
    fn plan_notice(&self, event: &Event<'_>, data: &str) -> Result<(), Error> {
        use serde::de::IgnoredAny;

        #[derive(Deserialize)]
        struct Notice<'a> {
            #[serde(borrow)]
            response_id: Option<Str<'a>>,
            annotation_index: Option<usize>,
            annotation: Option<Object<IgnoredAny>>,
            // Any of these fields makes this more than a notification.
            #[serde(
                rename = "error",
                alias = "code",
                alias = "status",
                alias = "output",
                alias = "action",
                alias = "required_action",
                alias = "call_id",
                alias = "tool_calls",
                alias = "content",
                alias = "refusal"
            )]
            reserved: Option<IgnoredAny>,
        }

        if event.response.is_some() {
            return Err(self.protocol("unknown event with a response snapshot"));
        }
        if event.item.is_some()
            || event.part.is_some()
            || event.delta.is_some()
            || event.text.is_some()
            || event.arguments.is_some()
            || event.summary_index.is_some()
        {
            return Err(self.protocol("unknown event with output"));
        }
        let notice: Notice<'_> = serde_json::from_str(data).map_err(|_| Error::Protocol)?;
        if get(&notice.response_id).is_some_and(|id| id != self.response) {
            return Err(self.protocol("notification identity"));
        }
        const RESERVED: &[&str] = &[
            "error",
            "failed",
            "incomplete",
            "cancelled",
            "canceled",
            "queued",
            "refusal",
            "action",
            "tool",
            "call",
            "delta",
            "done",
            "completed",
        ];
        if notice.reserved.is_some()
            || !valid_id(&event.kind)
            || event
                .kind
                .split(['.', '_'])
                .any(|word| RESERVED.contains(&word))
        {
            return Err(self.protocol("unknown event with status or action"));
        }

        let annotation = event.kind == "response.output_text.annotation.added";
        if annotation
            && (notice.annotation_index.is_none()
                || notice.annotation.is_none()
                || event.content_index != Some(0))
        {
            return Err(self.protocol("response.output_text.annotation.added fields"));
        }
        if event.output_index.is_none() && event.item_id.is_empty() && event.content_index.is_none()
        {
            return Ok(());
        }
        // An annotation can arrive after the message has closed. It may
        // refer to that text, but must never reopen the item.
        let slot = event.output_index.and_then(|index| self.slots.get(index));
        if event.content_index.is_some_and(|index| index != 0)
            || !slot.is_some_and(|s| {
                s.id == event.item_id
                    && matches!(&s.body, Body::Message { at, .. } if *at != TextAt::Expected)
            })
        {
            return Err(self.protocol(if annotation {
                "response.output_text.annotation.added identity or order"
            } else {
                "notification item identity or order"
            }));
        }
        Ok(())
    }

    /// An error event or a failed response. A rate limit before any item
    /// began left nothing in Core, so the request can be sent again, and
    /// an overflow of the context then can be sent once compacted. A
    /// server error at any point broke the reply off. Anything else is a
    /// failure. Only the error's code is read, never its message.
    fn fault(&self, data: &str) -> Error {
        #[derive(Deserialize)]
        struct Reported<'a> {
            #[serde(borrow, default)]
            code: Option<Str<'a>>,
            #[serde(borrow, default)]
            response: Option<Failed<'a>>,
        }
        #[derive(Deserialize)]
        struct Failed<'a> {
            #[serde(borrow, default)]
            error: Option<Code<'a>>,
        }
        #[derive(Deserialize)]
        struct Code<'a> {
            #[serde(borrow, default)]
            code: Option<Str<'a>>,
        }
        let reported = serde_json::from_str::<Reported<'_>>(data).ok();
        let code =
            reported.and_then(|reported| reported.code.or_else(|| reported.response?.error?.code));
        match (
            self.slots.is_empty(),
            code.as_ref().map(|code| code.0.as_ref()),
        ) {
            (_, Some("subscription_sharing_usage_limit_exceeded")) => Error::PlanLimit,
            (true, Some("rate_limit_exceeded")) => Error::Busy(Busy::RateLimit),
            (true, Some("context_length_exceeded")) => Error::ContextLength,
            (_, Some("server_error")) => Error::Broken(Busy::Server),
            _ => Error::Failed,
        }
    }

    fn add(&mut self, event: Event<'_>, stream: &mut Stream<'_>) -> Result<(), Error> {
        let item = event.item.ok_or(Error::Protocol)?;
        if event.output_index != Some(self.slots.len())
            || self.slots.len() == ITEM_LIMIT
            || !valid_id(&item.id)
            || self.slots.iter().any(|slot| slot.id == item.id)
            || !item.content.is_empty()
            || !item.summary.is_empty()
        {
            return Err(Error::Protocol);
        }
        let status = get(&item.status);
        let (body, core) = match item.kind.as_ref() {
            "reasoning" if matches!(status, None | Some("in_progress")) => {
                let body = Body::Reasoning {
                    at: SummaryAt::Between,
                    parts: 0,
                    part: Text::default(),
                    whole: Text::default(),
                    record: None,
                };
                (body, Core::reasoning())
            }
            "message" if get(&item.role) == Some("assistant") && status == Some("in_progress") => {
                let body = Body::Message {
                    at: TextAt::Expected,
                    text: Text::default(),
                    meaningful: false,
                };
                (body, Core::message())
            }
            "function_call" if status == Some("in_progress") => {
                let (Some(call_id), Some(name)) = (get(&item.call_id), get(&item.name)) else {
                    return Err(Error::Protocol);
                };
                // Some streams omit the namespace throughout. If supplied,
                // it must match the declaration before Core sees a short name.
                let namespace = match get(&item.namespace) {
                    None => None,
                    Some(TOOL_NAMESPACE) if self.plan => Some(TOOL_NAMESPACE),
                    Some(_) => return Err(self.protocol("tool namespace")),
                };
                if !valid_id(call_id)
                    || !valid_id(name)
                    || item.arguments.as_ref().is_some_and(|a| a.bytes != 0)
                {
                    return Err(Error::Protocol);
                }
                let body = Body::Call {
                    call_id: call_id.to_owned(),
                    namespace,
                    name: name.to_owned(),
                    arguments: Text::default(),
                    finished: false,
                };
                (body, Core::tool_call(call_id, name))
            }
            _ => return Err(Error::Protocol),
        };
        let core = stream.start(core).map_err(Error::Stopped)?;
        // A text-only reply has one item; keep its slot as small as it is.
        if self.slots.capacity() == 0 {
            self.slots.reserve_exact(1);
        }
        self.slots.push(Slot {
            id: item.id.into_owned(),
            core,
            done: false,
            body,
        });
        Ok(())
    }

    fn response<'a>(
        &self,
        response: Option<Response<'a>>,
        status: &str,
    ) -> Result<Response<'a>, Error> {
        let response = response.ok_or(Error::Protocol)?;
        if self.phase == Phase::Start || response.id != self.response || response.status != status {
            return Err(Error::Protocol);
        }
        Ok(response)
    }
}

/// The open item an event names by output index and item id.
fn slot<'s>(slots: &'s mut [Slot], index: Option<usize>, id: &str) -> Result<&'s mut Slot, Error> {
    match index.and_then(|index| slots.get_mut(index)) {
        Some(slot) if !slot.done && slot.id == id => Ok(slot),
        _ => Err(Error::Protocol),
    }
}

/// The reasoning item a summary event names, with its Core id. The event
/// must name the item's current part.
fn reasoning<'s>(
    slots: &'s mut [Slot],
    event: &Event<'_>,
) -> Result<(ItemId, &'s mut Body), Error> {
    let slot = slot(slots, event.output_index, &event.item_id)?;
    match &slot.body {
        Body::Reasoning { parts, .. }
            if event.summary_index == Some(*parts) && *parts < ITEM_LIMIT =>
        {
            Ok((slot.core, &mut slot.body))
        }
        _ => Err(Error::Protocol),
    }
}

/// Counts a delta against the output limit before any of it is used.
fn admit(output: &mut usize, delta: &str) -> Result<(), Error> {
    if delta.is_empty() {
        return Err(Error::Protocol);
    }
    if delta.len() > OUTPUT_LIMIT - *output {
        return Err(Error::Limit);
    }
    *output += delta.len();
    Ok(())
}

fn same_text(part: &Part<'_>, text: &Text) -> bool {
    part.kind == "output_text" && part.text.as_ref() == Some(text)
}

/// Checks a finished item's snapshot against what was streamed for it.
fn check(slot: &Slot, item: &Item<'_>, status: &str) -> Result<(), Error> {
    let fine = item.id == slot.id
        && match &slot.body {
            Body::Message { text, .. } => {
                item.kind == "message"
                    && get(&item.role) == Some("assistant")
                    && get(&item.status) == Some(status)
                    && matches!(item.content.as_slice(), [part] if same_text(part, text))
            }
            Body::Reasoning {
                parts,
                whole,
                record,
                ..
            } => {
                let mut summary = Text::default();
                for (index, part) in item.summary.iter().enumerate() {
                    if index > 0 {
                        summary.append(SEPARATOR);
                    }
                    summary.append(&part.text);
                }
                item.kind == "reasoning"
                    && matches!(get(&item.status), None | Some("completed"))
                    && item.content.is_empty()
                    && item.summary.len() == *parts
                    && item.summary.iter().all(|part| part.kind == "summary_text")
                    && summary == *whole
                    && record.as_ref().is_none_or(|record| {
                        record.encrypted.as_deref() == get(&item.encrypted_content)
                    })
            }
            Body::Call {
                call_id,
                namespace,
                name,
                arguments,
                ..
            } => {
                item.kind == "function_call"
                    && get(&item.status) == Some(status)
                    && get(&item.call_id) == Some(call_id)
                    && get(&item.namespace) == *namespace
                    && get(&item.name) == Some(name)
                    && item.arguments.as_ref() == Some(arguments)
            }
        };
    if fine { Ok(()) } else { Err(Error::Protocol) }
}
