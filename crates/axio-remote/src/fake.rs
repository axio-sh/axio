//! Scripted host for deterministic tests and demos. Its fixture strings are
//! the same JSON lines used by the protocol crate's wire tests.

use axio_protocol::{self as wire, Frame, method};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};

const INITIALIZE: &str = include_str!("../../axio-protocol/fixtures/initialize.jsonl");
const SESSIONS: &str = include_str!("../../axio-protocol/fixtures/sessions.jsonl");

struct Exchange {
    method: String,
    params: Option<Value>,
    reply: Result<Value, wire::RpcError>,
    following: Vec<Frame>,
}

pub struct Script {
    pub supported: [u32; 2],
    ready: bool,
    expected: VecDeque<Exchange>,
    prompt_ids: BTreeMap<String, VecDeque<(String, Value)>>,
    started_turns: usize,
    questions: BTreeMap<String, wire::Question>,
    resolutions: BTreeMap<(String, String), wire::PermissionResolved>,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            supported: [wire::VERSION, wire::VERSION],
            ready: false,
            expected: VecDeque::new(),
            prompt_ids: BTreeMap::new(),
            started_turns: 0,
            questions: BTreeMap::new(),
            resolutions: BTreeMap::new(),
        }
    }
}

impl Script {
    pub fn connected(&mut self) {
        if self.ready {
            self.disconnected();
        }
    }

    pub fn disconnected(&mut self) -> Vec<wire::PermissionResolved> {
        self.ready = false;
        std::mem::take(&mut self.questions)
            .into_iter()
            .map(|(session, question)| {
                self.record(
                    &session,
                    question.unanswered(wire::Unanswered::Disconnected),
                )
            })
            .collect()
    }

    pub fn end_question(
        &mut self,
        session: &str,
        cause: wire::Unanswered,
    ) -> Option<wire::PermissionResolved> {
        let question = self.questions.remove(session)?;
        Some(self.record(session, question.unanswered(cause)))
    }

    pub fn resolution(&self, session: &str, id: &str) -> Option<&wire::PermissionResolved> {
        self.resolutions.get(&(session.into(), id.into()))
    }

    fn record(
        &mut self,
        session: &str,
        resolution: wire::PermissionResolved,
    ) -> wire::PermissionResolved {
        self.resolutions.insert(
            (session.into(), resolution.question_id.clone()),
            resolution.clone(),
        );
        resolution
    }

    fn answer(&mut self, id: u64, answer: wire::PermissionParams) -> Result<Frame, String> {
        let session = &answer.session_id;
        if let Some(resolved) = self.resolution(session, &answer.question_id) {
            let err = wire::ErrorReason::AlreadyAnswered;
            let data = wire::Extras::from([
                ("outcome".into(), json!(resolved.outcome)),
                ("by".into(), json!(resolved.by)),
            ]);
            return Ok(host_error(id, err, data));
        }
        let Some(question) = self
            .questions
            .get(session)
            .filter(|question| question.question_id == answer.question_id)
        else {
            return Ok(host_error(
                id,
                wire::ErrorReason::UnknownQuestion,
                wire::Extras::new(),
            ));
        };
        if !question.can_select(&answer.option_id) {
            return Ok(host_error(
                id,
                wire::ErrorReason::InvalidParams,
                wire::Extras::new(),
            ));
        }
        self.questions.remove(session);
        self.record(
            session,
            wire::PermissionResolved {
                question_id: answer.question_id,
                outcome: wire::PermissionOutcome::Selected {
                    option_id: answer.option_id,
                },
                by: wire::Source {
                    kind: "device".into(),
                    name: "iPhone".into(),
                    extra: wire::Extras::new(),
                },
                cause: None,
                extra: wire::Extras::new(),
            },
        );
        response(id, json!({}))
    }

    pub fn started_turns(&self) -> usize {
        self.started_turns
    }

    pub fn expect(
        &mut self,
        method: &str,
        params: Option<Value>,
        reply: Result<Value, wire::RpcError>,
    ) {
        self.expected.push_back(Exchange {
            method: method.into(),
            params,
            reply,
            following: Vec::new(),
        });
    }

    pub fn expect_fixture(&mut self, method: &str, occurrence: usize) {
        let (params, result) = fixture_exchange(method, occurrence);
        self.expect(method, Some(params), Ok(result));
    }

    /// Queue a notification immediately after the most recently scripted reply.
    pub fn after_reply(&mut self, note: Frame) -> Result<(), &'static str> {
        if !matches!(note, Frame::Notification { .. }) {
            return Err("expected a notification");
        }
        self.expected
            .back_mut()
            .ok_or("no scripted reply")?
            .following
            .push(note);
        Ok(())
    }

    pub fn receive(&mut self, frame: Frame) -> Result<Vec<Frame>, String> {
        let Frame::Request {
            id, method, params, ..
        } = frame
        else {
            return Err("expected client request".into());
        };
        if !self.ready {
            if method != method::INITIALIZE {
                return Ok(vec![host_error(
                    id,
                    wire::ErrorReason::InvalidRequest,
                    wire::Extras::new(),
                )]);
            }
            let hello: wire::InitializeParams =
                serde_json::from_value(params).map_err(|err| err.to_string())?;
            if hello.protocol_version < self.supported[0]
                || !(self.supported[0]..=self.supported[1]).contains(&wire::VERSION)
            {
                let data = BTreeMap::from([("supported".into(), json!(self.supported))]);
                return Ok(vec![host_error(
                    id,
                    wire::ErrorReason::UnsupportedVersion,
                    data,
                )]);
            }
            self.ready = true;
            return Ok(vec![response(id, fixture_result(method::INITIALIZE, 0))?]);
        }
        if method == method::PING {
            return Ok(vec![response(id, json!({}))?]);
        }
        if method == method::PROMPT {
            let session = params["sessionId"].as_str().ok_or("missing session id")?;
            let prompt_id = params["clientMessageId"]
                .as_str()
                .ok_or("missing client message id")?;
            if let Some(existing) = self
                .prompt_ids
                .get(session)
                .and_then(|entries| entries.iter().find(|(key, _)| key == prompt_id))
            {
                return Ok(vec![response(id, existing.1.clone())?]);
            }
        }
        if method == method::PERMISSION
            && self
                .expected
                .front()
                .is_none_or(|next| next.method != method)
        {
            let answer = serde_json::from_value(params).map_err(|err| err.to_string())?;
            return Ok(vec![self.answer(id, answer)?]);
        }
        let expected = self
            .expected
            .pop_front()
            .ok_or_else(|| format!("unexpected request {method}"))?;
        if method != expected.method || expected.params.as_ref().is_some_and(|want| *want != params)
        {
            return Err(format!(
                "request {method} with {params} differs from script for {} with {:?}",
                expected.method, expected.params
            ));
        }
        let frame = match expected.reply {
            Ok(mut result) => {
                if method == method::ATTACH {
                    let session = params["sessionId"].as_str().ok_or("missing session id")?;
                    if let Some(question) = result["state"].get("pending") {
                        let question: wire::Question = serde_json::from_value(question.clone())
                            .map_err(|err| err.to_string())?;
                        if self.resolution(session, &question.question_id).is_some() {
                            result["state"].as_object_mut().unwrap().remove("pending");
                        } else {
                            self.questions.insert(session.into(), question);
                        }
                    } else {
                        self.questions.remove(session);
                    }
                }
                if method == method::DETACH {
                    let session = params["sessionId"].as_str().ok_or("missing session id")?;
                    self.end_question(session, wire::Unanswered::Withdrawn);
                }
                if method == method::PROMPT {
                    let session = params["sessionId"].as_str().unwrap();
                    let prompt_id = params["clientMessageId"].as_str().unwrap();
                    let ids = self.prompt_ids.entry(session.into()).or_default();
                    if ids.len() == 256 {
                        ids.pop_front();
                    }
                    ids.push_back((prompt_id.into(), result.clone()));
                    self.started_turns += 1;
                }
                response(id, result)?
            }
            Err(error) => Frame::error(Some(id), error),
        };
        let mut frames = vec![frame];
        frames.extend(expected.following);
        Ok(frames)
    }
}

pub fn session_notifications() -> Vec<Frame> {
    frames(SESSIONS)
        .filter(|frame| matches!(frame, Frame::Notification { .. }))
        .collect()
}

pub fn fixture_result(method: &str, occurrence: usize) -> Value {
    fixture_exchange(method, occurrence).1
}

fn fixture_exchange(name: &str, occurrence: usize) -> (Value, Value) {
    let transcript = if matches!(name, method::INITIALIZE | method::PING) {
        INITIALIZE
    } else {
        SESSIONS
    };
    let mut matching = frames(transcript).filter_map(|frame| match frame {
        Frame::Request {
            method, id, params, ..
        } if method == name => Some((id, params)),
        _ => None,
    });
    let (request, params) = matching.nth(occurrence).expect("fixture request");
    let result = frames(transcript)
        .find_map(|frame| match frame {
            Frame::Response { id, result, .. } if id == request => Some(result),
            _ => None,
        })
        .expect("fixture reply");
    (params, result)
}

fn frames(transcript: &str) -> impl Iterator<Item = Frame> {
    transcript
        .lines()
        .map(|line| wire::decode(line.as_bytes()).expect("checked wire fixture"))
}

fn response(id: u64, result: Value) -> Result<Frame, String> {
    Frame::response(id, result).map_err(|err| err.to_string())
}

fn host_error(id: u64, reason: wire::ErrorReason, data: wire::Extras) -> Frame {
    Frame::error(Some(id), wire::RpcError::new(reason, reason.as_str(), data))
}
