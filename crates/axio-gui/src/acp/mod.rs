//! ACP v1 client over a blocking, newline-delimited JSON-RPC connection.

pub mod handlers;
pub mod wire;

#[cfg(test)]
mod tests;

use handlers::{
    CallbackId, ClientCapabilities, ClientHandlers, PermissionDecision, PermissionRequest,
    ReadFile, RpcError, TerminalMethod, TerminalRequest, WriteFile,
};
use wire::{MAX_PENDING_REQUESTS, ProcessExit, SpawnAgent, Wire};

use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PROTOCOL_VERSION: u64 = 1;
const MAX_SKIPS_PER_POLL: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(u64);

impl RequestId {
    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Closed,
    UnexpectedEof { partial: bool },
    ChildCrashed(ProcessExit),
    Timeout(RequestId),
    LineTooLong,
    Backpressure,
    PendingLimit,
    RequestIdsExhausted,
    NotInitialized,
    AlreadyInitializing,
    UnsupportedVersion(u64),
    UnsupportedLoad,
    UnsupportedContent(Capability),
    InvalidResponse(RequestId),
    InvalidDirectory,
    UnknownSession,
    SessionInUse,
    NoActivePrompt,
    UnknownPermission,
    UnknownTerminalRequest,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "ACP stdio: {error}"),
            Self::Closed => f.write_str("ACP connection closed"),
            Self::UnexpectedEof { partial: false } => f.write_str("ACP agent closed stdout"),
            Self::UnexpectedEof { partial: true } => {
                f.write_str("ACP agent ended an incomplete line")
            }
            Self::ChildCrashed(exit) => write!(f, "ACP agent crashed (exit code {:?})", exit.code),
            Self::Timeout(id) => write!(f, "ACP request {} timed out", id.get()),
            Self::LineTooLong => f.write_str("ACP line exceeds 16 MiB"),
            Self::Backpressure => f.write_str("ACP write queue is full"),
            Self::PendingLimit => f.write_str("too many pending ACP requests"),
            Self::RequestIdsExhausted => f.write_str("ACP request IDs exhausted"),
            Self::NotInitialized => f.write_str("ACP initialization required"),
            Self::AlreadyInitializing => f.write_str("ACP initialization already requested"),
            Self::UnsupportedVersion(version) => write!(f, "unsupported ACP version {version}"),
            Self::UnsupportedLoad => f.write_str("ACP agent does not support loading sessions"),
            Self::UnsupportedContent(capability) => {
                write!(f, "unsupported ACP prompt content: {capability:?}")
            }
            Self::InvalidResponse(id) => write!(f, "invalid ACP response to request {}", id.get()),
            Self::InvalidDirectory => {
                f.write_str("ACP session requires an absolute UTF-8 directory")
            }
            Self::UnknownSession => f.write_str("unknown ACP session"),
            Self::SessionInUse => f.write_str("ACP session already active"),
            Self::NoActivePrompt => f.write_str("no ACP prompt to cancel"),
            Self::UnknownPermission => f.write_str("ACP permission request is no longer pending"),
            Self::UnknownTerminalRequest => {
                f.write_str("ACP terminal request is no longer pending")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub trait Clock: Send {
    fn now(&self) -> Instant;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    LoadSession,
    Image,
    Audio,
    EmbeddedContext,
    McpHttp,
    McpSse,
}

#[derive(Debug)]
pub struct Initialization(Value);

impl Initialization {
    pub fn metadata(&self) -> &Value {
        &self.0
    }

    pub fn capabilities(&self) -> &Value {
        &self.0["agentCapabilities"]
    }

    pub fn supports(&self, capability: Capability) -> bool {
        let pointer = match capability {
            Capability::LoadSession => "/loadSession",
            Capability::Image => "/promptCapabilities/image",
            Capability::Audio => "/promptCapabilities/audio",
            Capability::EmbeddedContext => "/promptCapabilities/embeddedContext",
            Capability::McpHttp => "/mcpCapabilities/http",
            Capability::McpSse => "/mcpCapabilities/sse",
        };
        self.capabilities()
            .pointer(pointer)
            .and_then(Value::as_bool)
            == Some(true)
    }
}

#[derive(Debug)]
pub struct Session {
    pub cwd: PathBuf,
    pub metadata: Value,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Cancelled,
    Other(String),
}

impl From<&str> for StopReason {
    fn from(reason: &str) -> Self {
        match reason {
            "end_turn" => Self::EndTurn,
            "max_tokens" => Self::MaxTokens,
            "max_turn_requests" => Self::MaxTurnRequests,
            "refusal" => Self::Refusal,
            "cancelled" => Self::Cancelled,
            other => Self::Other(other.into()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateKind {
    UserMessage,
    AgentMessage,
    AgentThought,
    ToolCall,
    ToolCallUpdate,
    Plan,
    Other,
}

impl From<&str> for UpdateKind {
    fn from(kind: &str) -> Self {
        match kind {
            "user_message_chunk" => Self::UserMessage,
            "agent_message_chunk" => Self::AgentMessage,
            "agent_thought_chunk" => Self::AgentThought,
            "tool_call" => Self::ToolCall,
            "tool_call_update" => Self::ToolCallUpdate,
            "plan" => Self::Plan,
            _ => Self::Other,
        }
    }
}

#[derive(Debug)]
pub struct SessionUpdate {
    pub session_id: String,
    pub kind: UpdateKind,
    pub payload: Value,
}

#[derive(Debug)]
pub enum Event {
    Initialized(RequestId),
    SessionReady {
        request: RequestId,
        session_id: String,
    },
    Update(SessionUpdate),
    PermissionRequested(Arc<PermissionRequest>),
    TerminalRequested(TerminalRequest),
    PromptFinished {
        request: RequestId,
        session_id: String,
        reason: StopReason,
    },
    RequestFailed {
        request: RequestId,
        error: RpcError,
    },
}

#[derive(Debug, Default)]
pub struct Stats {
    pub malformed: u64,
    pub unknown_replies: u64,
    pub unknown_notifications: u64,
}

enum Request {
    Initialize,
    New { cwd: PathBuf },
    Load { id: String, cwd: PathBuf },
    Prompt { id: String, cancelled: bool },
}

struct Pending {
    request: Request,
    started: Instant,
}

/// Send operations queue their wire messages. Poll `next_event` on a worker to
/// dispatch callbacks, collect replies and advance request deadlines.
pub struct Client {
    wire: Option<Wire>,
    handlers: Box<dyn ClientHandlers>,
    client_capabilities: ClientCapabilities,
    clock: Box<dyn Clock>,
    timeout: Duration,
    next_id: u64,
    pending: HashMap<RequestId, Pending>,
    permissions: Vec<Arc<PermissionRequest>>,
    terminals: Vec<(CallbackId, Value)>,
    initialized: Option<Initialization>,
    sessions: HashMap<String, Session>,
    stats: Stats,
}

impl Client {
    pub fn connect(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        handlers: impl ClientHandlers + 'static,
        clock: impl Clock + 'static,
        timeout: Duration,
    ) -> Result<Self, Error> {
        Ok(Self::new(
            Wire::connect(reader, writer)?,
            handlers,
            clock,
            timeout,
        ))
    }

    pub fn spawn(
        spawner: &mut impl SpawnAgent,
        handlers: impl ClientHandlers + 'static,
        clock: impl Clock + 'static,
        timeout: Duration,
    ) -> Result<Self, Error> {
        Ok(Self::new(
            Wire::spawned(spawner.spawn()?)?,
            handlers,
            clock,
            timeout,
        ))
    }

    fn new(
        wire: Wire,
        handlers: impl ClientHandlers + 'static,
        clock: impl Clock + 'static,
        timeout: Duration,
    ) -> Self {
        Self {
            wire: Some(wire),
            client_capabilities: handlers.capabilities(),
            handlers: Box::new(handlers),
            clock: Box::new(clock),
            timeout,
            next_id: 1,
            pending: HashMap::new(),
            permissions: Vec::new(),
            terminals: Vec::new(),
            initialized: None,
            sessions: HashMap::new(),
            stats: Stats::default(),
        }
    }

    pub fn initialize(&mut self) -> Result<RequestId, Error> {
        if self.initialized.is_some()
            || self
                .pending
                .values()
                .any(|p| matches!(p.request, Request::Initialize))
        {
            return Err(Error::AlreadyInitializing);
        }
        self.request("initialize", json!({
            "protocolVersion":PROTOCOL_VERSION, "clientCapabilities":self.client_capabilities.to_wire(),
            "clientInfo":{"name":"axio","title":"Axio","version":env!("CARGO_PKG_VERSION")},
        }), Request::Initialize)
    }

    pub fn initialized(&self) -> Option<&Initialization> {
        self.initialized.as_ref()
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn session(&self, id: &str) -> Option<&Session> {
        self.sessions.get(id)
    }

    pub fn new_session(&mut self, cwd: &Path, mcp_servers: &[Value]) -> Result<RequestId, Error> {
        self.initialized.as_ref().ok_or(Error::NotInitialized)?;
        let (path, cwd) = session_directory(cwd)?;
        self.request(
            "session/new",
            json!({"cwd":path,"mcpServers":mcp_servers}),
            Request::New { cwd },
        )
    }

    pub fn load_session(
        &mut self,
        id: &str,
        cwd: &Path,
        mcp_servers: &[Value],
    ) -> Result<RequestId, Error> {
        let initialized = self.initialized.as_ref().ok_or(Error::NotInitialized)?;
        if !initialized.supports(Capability::LoadSession) {
            return Err(Error::UnsupportedLoad);
        }
        if self.knows_session(id) {
            return Err(Error::SessionInUse);
        }
        let (path, cwd) = session_directory(cwd)?;
        self.request(
            "session/load",
            json!({"sessionId":id,"cwd":path,"mcpServers":mcp_servers}),
            Request::Load { id: id.into(), cwd },
        )
    }

    pub fn prompt(&mut self, id: &str, content: &[Value]) -> Result<RequestId, Error> {
        let initialized = self.initialized.as_ref().ok_or(Error::NotInitialized)?;
        if !self.sessions.contains_key(id) {
            return Err(Error::UnknownSession);
        }
        if self.prompt_id(id).is_some() {
            return Err(Error::SessionInUse);
        }
        for block in content {
            let capability = match block["type"].as_str() {
                Some("image") => Capability::Image,
                Some("audio") => Capability::Audio,
                Some("resource") => Capability::EmbeddedContext,
                _ => continue,
            };
            if !initialized.supports(capability) {
                return Err(Error::UnsupportedContent(capability));
            }
        }
        self.request(
            "session/prompt",
            json!({"sessionId":id,"prompt":content}),
            Request::Prompt {
                id: id.into(),
                cancelled: false,
            },
        )
    }

    pub fn cancel(&mut self, id: &str) -> Result<(), Error> {
        let (request, cancelled) = self.prompt_id(id).ok_or(Error::NoActivePrompt)?;
        if cancelled {
            return Ok(());
        }
        self.send(&json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":id}}))?;
        if let Some(Pending {
            request: Request::Prompt { cancelled, .. },
            ..
        }) = self.pending.get_mut(&request)
        {
            *cancelled = true;
        }
        self.cancel_permissions(id)
    }

    pub fn resolve_permission(
        &mut self,
        id: &CallbackId,
        decision: PermissionDecision,
    ) -> Result<(), Error> {
        let index = self
            .permissions
            .iter()
            .position(|request| request.id() == id)
            .ok_or(Error::UnknownPermission)?;
        let request = self.permissions.remove(index);
        self.reply(&request.wire_id, request.outcome(decision))
    }

    pub fn resolve_terminal(
        &mut self,
        id: &CallbackId,
        result: Result<Value, RpcError>,
    ) -> Result<(), Error> {
        let index = self
            .terminals
            .iter()
            .position(|(callback, _)| callback == id)
            .ok_or(Error::UnknownTerminalRequest)?;
        let (_, wire_id) = self.terminals.remove(index);
        self.reply(&wire_id, result)
    }

    pub fn next_event(&mut self, max_wait: Duration) -> Result<Option<Event>, Error> {
        let started = self.clock.now();
        for _ in 0..MAX_SKIPS_PER_POLL {
            let remaining =
                max_wait.saturating_sub(self.clock.now().saturating_duration_since(started));
            let wait = remaining.min(self.time_left()?);
            let received = self.wire.as_mut().ok_or(Error::Closed)?.receive(wait);
            let Some(frame) = self.close_on_error(received)? else {
                self.time_left()?;
                return Ok(None);
            };
            self.time_left()?;
            let event = self.route(&frame);
            if let Some(event) = self.close_on_error(event)? {
                return Ok(Some(event));
            }
        }
        Ok(None)
    }

    fn time_left(&mut self) -> Result<Duration, Error> {
        let Some((id, elapsed)) = self
            .pending
            .iter()
            .min_by_key(|(id, p)| (p.started, **id))
            .map(|(&id, pending)| {
                (
                    id,
                    self.clock.now().saturating_duration_since(pending.started),
                )
            })
        else {
            return Ok(Duration::MAX);
        };
        if elapsed >= self.timeout {
            return self.close_on_error(Err(Error::Timeout(id)));
        }
        Ok(self.timeout - elapsed)
    }

    fn close_on_error<T>(&mut self, result: Result<T, Error>) -> Result<T, Error> {
        if result.is_err() {
            self.wire.take();
            self.pending.clear();
            self.permissions.clear();
            self.terminals.clear();
        }
        result
    }

    fn send(&mut self, message: &Value) -> Result<(), Error> {
        self.time_left()?;
        let result = self.wire.as_mut().ok_or(Error::Closed)?.send(message);
        if matches!(result, Err(Error::Backpressure | Error::LineTooLong)) {
            return result;
        }
        self.close_on_error(result)
    }

    fn request(
        &mut self,
        method: &str,
        params: Value,
        request: Request,
    ) -> Result<RequestId, Error> {
        if self.pending.len() >= MAX_PENDING_REQUESTS {
            return Err(Error::PendingLimit);
        }
        let id = RequestId(self.next_id);
        let next = self
            .next_id
            .checked_add(1)
            .ok_or(Error::RequestIdsExhausted)?;
        let started = self.clock.now();
        self.send(&json!({"jsonrpc":"2.0","method":method,"id":id.get(),"params":params}))?;
        self.next_id = next;
        self.pending.insert(id, Pending { request, started });
        Ok(id)
    }

    fn reply(&mut self, id: &Value, result: Result<Value, RpcError>) -> Result<(), Error> {
        let message = match result {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(error) => json!({"jsonrpc":"2.0","id":id,"error":error.into_wire()}),
        };
        let outcome = match self.send(&message) {
            Err(Error::LineTooLong) => self.send(&json!({"jsonrpc":"2.0","id":id,
                "error":{"code":-32603,"message":"client response exceeds the ACP frame limit"}})),
            other => other,
        };
        self.close_on_error(outcome)
    }

    fn route(&mut self, frame: &[u8]) -> Result<Option<Event>, Error> {
        let Ok(mut message) = serde_json::from_slice::<Value>(frame) else {
            return Ok(self.malformed());
        };
        if message["jsonrpc"] != "2.0" {
            return Ok(self.malformed());
        }
        match message.get("method") {
            Some(Value::String(method)) => {
                if message.get("result").is_some() || message.get("error").is_some() {
                    return Ok(self.malformed());
                }
                match message.get("id") {
                    Some(id) if id.is_string() || id.is_i64() || id.is_u64() => {
                        self.handle_request(id.clone(), method, &message["params"])
                    }
                    Some(_) => Ok(self.malformed()),
                    None => Ok(self.notification(&mut message)),
                }
            }
            Some(_) => Ok(self.malformed()),
            None => self.response(&mut message),
        }
    }

    fn malformed(&mut self) -> Option<Event> {
        self.stats.malformed = self.stats.malformed.saturating_add(1);
        None
    }

    fn notification(&mut self, message: &mut Value) -> Option<Event> {
        if message["method"] != "session/update" {
            self.stats.unknown_notifications = self.stats.unknown_notifications.saturating_add(1);
            return None;
        }
        let params = &mut message["params"];
        let (Some(id), Some(kind)) = (
            params["sessionId"].as_str(),
            params["update"]["sessionUpdate"].as_str(),
        ) else {
            return self.malformed();
        };
        if !self.knows_session(id) {
            return self.malformed();
        }
        Some(Event::Update(SessionUpdate {
            session_id: id.into(),
            kind: kind.into(),
            payload: params["update"].take(),
        }))
    }

    fn response(&mut self, message: &mut Value) -> Result<Option<Event>, Error> {
        let has_result = message.get("result").is_some();
        let has_error = message.get("error").is_some();
        if has_result == has_error || message.get("id").is_none() {
            return Ok(self.malformed());
        }
        let Some(id) = message["id"]
            .as_u64()
            .map(RequestId)
            .filter(|id| self.pending.contains_key(id))
        else {
            self.stats.unknown_replies = self.stats.unknown_replies.saturating_add(1);
            return Ok(None);
        };
        let result = if has_result {
            Ok(message["result"].take())
        } else if let Some(error) = RpcError::from_wire(&message["error"]) {
            Err(error)
        } else {
            return Ok(self.malformed());
        };
        let Some(pending) = self.pending.remove(&id) else {
            return Ok(None);
        };
        if let Request::Prompt { id, .. } = &pending.request {
            self.cancel_permissions(id)?;
        }
        match result {
            Ok(result) => self.finish(id, pending.request, result).map(Some),
            Err(error) => Ok(Some(Event::RequestFailed { request: id, error })),
        }
    }

    fn finish(
        &mut self,
        request: RequestId,
        pending: Request,
        result: Value,
    ) -> Result<Event, Error> {
        let invalid = Error::InvalidResponse(request);
        if !result.is_object() {
            return Err(invalid);
        }
        match pending {
            Request::Initialize => {
                let version = result["protocolVersion"].as_u64().ok_or(invalid)?;
                if version != PROTOCOL_VERSION {
                    return Err(Error::UnsupportedVersion(version));
                }
                self.initialized = Some(Initialization(result));
                Ok(Event::Initialized(request))
            }
            Request::New { cwd } => {
                let id = result["sessionId"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or(invalid)?
                    .to_owned();
                if self.knows_session(&id) {
                    return Err(Error::SessionInUse);
                }
                Ok(self.register_session(request, id, cwd, result))
            }
            Request::Load { id, cwd } => Ok(self.register_session(request, id, cwd, result)),
            Request::Prompt { id, .. } => Ok(Event::PromptFinished {
                request,
                session_id: id,
                reason: result["stopReason"].as_str().ok_or(invalid)?.into(),
            }),
        }
    }

    fn register_session(
        &mut self,
        request: RequestId,
        id: String,
        cwd: PathBuf,
        metadata: Value,
    ) -> Event {
        self.sessions.insert(id.clone(), Session { cwd, metadata });
        Event::SessionReady {
            request,
            session_id: id,
        }
    }

    fn knows_session(&self, id: &str) -> bool {
        self.sessions.contains_key(id) || self.pending.values().any(|pending| {
            matches!(&pending.request, Request::Load { id: loading, .. } if loading == id)
        })
    }

    fn prompt_id(&self, id: &str) -> Option<(RequestId, bool)> {
        self.pending
            .iter()
            .find_map(|(&request, pending)| match &pending.request {
                Request::Prompt {
                    id: active,
                    cancelled,
                } if active == id => Some((request, *cancelled)),
                _ => None,
            })
    }

    fn handle_request(
        &mut self,
        id: Value,
        method: &str,
        params: &Value,
    ) -> Result<Option<Event>, Error> {
        if self.permissions.iter().any(|request| request.wire_id == id)
            || self.terminals.iter().any(|(_, wire_id)| *wire_id == id)
        {
            return Ok(self.malformed());
        }
        if self.initialized.is_none() {
            self.reply(
                &id,
                Err(RpcError::new(-32600, "ACP initialization required")),
            )?;
        } else if method == "session/request_permission" {
            return self.permission(id, params);
        } else if let Some(terminal) = TerminalMethod::from_wire(method) {
            return self.terminal(id, terminal, params);
        } else {
            let answer = self.file_request(method, params);
            self.reply(&id, answer)?;
        }
        Ok(None)
    }

    fn file_request(&mut self, method: &str, params: &Value) -> Result<Value, RpcError> {
        let supported = match method {
            "fs/read_text_file" => self.client_capabilities.read_text_file,
            "fs/write_text_file" => self.client_capabilities.write_text_file,
            _ => false,
        };
        if !supported {
            return Err(RpcError::missing_method());
        }
        let session_id = params["sessionId"]
            .as_str()
            .ok_or_else(RpcError::invalid_params)?;
        let root = &self
            .sessions
            .get(session_id)
            .ok_or_else(|| unknown_session(session_id))?
            .cwd;
        let path = Path::new(
            params["path"]
                .as_str()
                .ok_or_else(RpcError::invalid_params)?,
        );
        let write = method == "fs/write_text_file";
        let path = handlers::file_path(path, root, write)?;
        if write {
            let content = params["content"]
                .as_str()
                .ok_or_else(RpcError::invalid_params)?;
            self.handlers.write_text_file(WriteFile {
                session_id,
                path: &path,
                content,
            })?;
            Ok(json!({}))
        } else {
            let line = handlers::optional_u32(params, "line", 1)?;
            let limit = handlers::optional_u32(params, "limit", 0)?;
            let content = self.handlers.read_text_file(ReadFile {
                session_id,
                path: &path,
                line,
                limit,
            })?;
            Ok(json!({"content":content}))
        }
    }

    fn permission(&mut self, id: Value, params: &Value) -> Result<Option<Event>, Error> {
        let Some(request) = PermissionRequest::from_wire(id.clone(), params) else {
            self.reply(&id, Err(RpcError::invalid_params()))?;
            return Ok(None);
        };
        let answer = match self.prompt_id(&request.session_id) {
            Some((_, true)) => Ok(cancelled_permission()),
            None => Err(unknown_session(&request.session_id)),
            Some((_, false)) if self.callbacks_full() => Err(callback_limit()),
            Some((_, false)) => match self.handlers.request_permission(&request) {
                Some(decision) => request.outcome(decision),
                None => {
                    let request = Arc::new(request);
                    self.permissions.push(Arc::clone(&request));
                    return Ok(Some(Event::PermissionRequested(request)));
                }
            },
        };
        self.reply(&id, answer)?;
        Ok(None)
    }

    fn terminal(
        &mut self,
        id: Value,
        method: TerminalMethod,
        params: &Value,
    ) -> Result<Option<Event>, Error> {
        let request = if !self.client_capabilities.terminal {
            Err(RpcError::missing_method())
        } else if self.callbacks_full() {
            Err(callback_limit())
        } else if let Some(session_id) = params["sessionId"].as_str() {
            self.sessions
                .get(session_id)
                .map(|session| TerminalRequest {
                    id: CallbackId::new(),
                    method,
                    session_cwd: session.cwd.clone(),
                    params: params.clone(),
                })
                .ok_or_else(|| unknown_session(session_id))
        } else {
            Err(RpcError::invalid_params())
        };
        let answer = match request {
            Ok(request) => match self.handlers.terminal(&request) {
                Some(result) => result,
                None => {
                    self.terminals.push((request.id().clone(), id));
                    return Ok(Some(Event::TerminalRequested(request)));
                }
            },
            Err(error) => Err(error),
        };
        self.reply(&id, answer)?;
        Ok(None)
    }

    fn callbacks_full(&self) -> bool {
        self.permissions.len() + self.terminals.len() >= MAX_PENDING_REQUESTS
    }

    fn cancel_permissions(&mut self, session: &str) -> Result<(), Error> {
        while let Some(index) = self
            .permissions
            .iter()
            .position(|request| request.session_id == session)
        {
            let request = self.permissions.remove(index);
            self.reply(&request.wire_id, Ok(cancelled_permission()))?;
        }
        Ok(())
    }
}

fn callback_limit() -> RpcError {
    RpcError::new(-1, "too many pending client requests")
}

fn unknown_session(session_id: &str) -> RpcError {
    RpcError {
        code: -32002,
        message: "session unavailable".into(),
        data: Some(json!({"sessionId":session_id})),
    }
}

fn cancelled_permission() -> Value {
    json!({"outcome":{"outcome":"cancelled"}})
}

fn session_directory(path: &Path) -> Result<(&str, PathBuf), Error> {
    let wire = path
        .to_str()
        .filter(|_| path.is_absolute())
        .ok_or(Error::InvalidDirectory)?;
    let cwd = path.canonicalize()?;
    if !cwd.is_dir() {
        return Err(Error::InvalidDirectory);
    }
    Ok((wire, cwd))
}
