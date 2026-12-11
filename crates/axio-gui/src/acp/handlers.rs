use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub(super) fn from_wire(value: &Value) -> Option<Self> {
        Some(Self {
            code: value["code"].as_i64()?,
            message: value["message"].as_str()?.into(),
            data: value.get("data").cloned(),
        })
    }

    pub(super) fn into_wire(self) -> Value {
        let mut error = json!({"code":self.code,"message":self.message});
        if let Some(data) = self.data {
            error["data"] = data;
        }
        error
    }

    pub(super) fn missing_method() -> Self {
        Self::new(-32601, "method not found")
    }

    pub(super) fn invalid_params() -> Self {
        Self::new(-32602, "invalid params")
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ClientCapabilities {
    pub read_text_file: bool,
    pub write_text_file: bool,
    pub terminal: bool,
}

impl ClientCapabilities {
    pub(super) fn to_wire(self) -> Value {
        json!({
            "fs": {"readTextFile":self.read_text_file, "writeTextFile":self.write_text_file},
            "terminal": self.terminal,
        })
    }
}

#[derive(Clone, Debug)]
pub struct CallbackId(Arc<()>);

impl CallbackId {
    pub(super) fn new() -> Self {
        Self(Arc::new(()))
    }
}

impl PartialEq for CallbackId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CallbackId {}

#[derive(Debug)]
pub struct PermissionRequest {
    id: CallbackId,
    pub(super) wire_id: Value,
    pub session_id: String,
    pub tool_call: Value,
    pub options: Vec<PermissionOption>,
}

impl PermissionRequest {
    pub fn id(&self) -> &CallbackId {
        &self.id
    }

    pub(super) fn from_wire(id: Value, params: &Value) -> Option<Self> {
        let tool_call = params.get("toolCall")?;
        tool_call["toolCallId"].as_str()?;
        Some(Self {
            id: CallbackId::new(),
            wire_id: id,
            session_id: params["sessionId"].as_str()?.into(),
            tool_call: tool_call.clone(),
            options: params["options"]
                .as_array()?
                .iter()
                .map(PermissionOption::from_wire)
                .collect::<Option<Vec<_>>>()?,
        })
    }

    pub(super) fn outcome(&self, decision: PermissionDecision) -> Result<Value, RpcError> {
        let option = match decision {
            PermissionDecision::Select(id) => self.options.iter().find(|option| option.id == id),
            PermissionDecision::Deny => self
                .options
                .iter()
                .find(|option| option.kind == "reject_once"),
        };
        match option {
            Some(option) => Ok(json!({"outcome":{"outcome":"selected","optionId":option.id}})),
            None => Err(RpcError::new(-1, "permission denied")),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PermissionOption {
    pub id: String,
    pub name: String,
    pub kind: String,
}

impl PermissionOption {
    fn from_wire(option: &Value) -> Option<Self> {
        Some(Self {
            id: option["optionId"].as_str()?.into(),
            name: option["name"].as_str()?.into(),
            kind: option["kind"].as_str()?.into(),
        })
    }
}

#[derive(Debug)]
pub enum PermissionDecision {
    Deny,
    Select(String),
}

pub struct ReadFile<'a> {
    pub session_id: &'a str,
    pub path: &'a Path,
    pub line: Option<u32>,
    pub limit: Option<u32>,
}

pub struct WriteFile<'a> {
    pub session_id: &'a str,
    pub path: &'a Path,
    pub content: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalMethod {
    Create,
    Output,
    WaitForExit,
    Kill,
    Release,
}

impl TerminalMethod {
    pub(super) fn from_wire(method: &str) -> Option<Self> {
        Some(match method {
            "terminal/create" => Self::Create,
            "terminal/output" => Self::Output,
            "terminal/wait_for_exit" => Self::WaitForExit,
            "terminal/kill" => Self::Kill,
            "terminal/release" => Self::Release,
            _ => return None,
        })
    }
}

#[derive(Debug)]
pub struct TerminalRequest {
    pub(super) id: CallbackId,
    pub method: TerminalMethod,
    pub session_cwd: PathBuf,
    pub params: Value,
}

impl TerminalRequest {
    pub fn id(&self) -> &CallbackId {
        &self.id
    }
}

/// Callbacks run on the worker polling the client. Defer UI decisions and
/// long-running terminal operations by returning `None`. The client keeps
/// routing messages until the caller supplies the decision or terminal result.
pub trait ClientHandlers: Send {
    fn capabilities(&self) -> ClientCapabilities {
        ClientCapabilities::default()
    }

    fn request_permission(&mut self, _request: &PermissionRequest) -> Option<PermissionDecision> {
        Some(PermissionDecision::Deny)
    }

    // A disk-backed adapter must preserve containment when it opens a path
    // if another process can replace directories after this check.
    fn read_text_file(&mut self, _request: ReadFile<'_>) -> Result<String, RpcError> {
        Err(RpcError::missing_method())
    }

    fn write_text_file(&mut self, _request: WriteFile<'_>) -> Result<(), RpcError> {
        Err(RpcError::missing_method())
    }

    fn terminal(&mut self, _request: &TerminalRequest) -> Option<Result<Value, RpcError>> {
        Some(Err(RpcError::missing_method()))
    }
}

pub struct DenyAll;

impl ClientHandlers for DenyAll {}

pub(super) fn file_path(path: &Path, root: &Path, create: bool) -> Result<PathBuf, RpcError> {
    if !path.is_absolute() {
        return Err(RpcError::invalid_params());
    }
    let outside = || RpcError::new(-1, "file access outside the session directory");
    let inaccessible = || RpcError::new(-32002, "file unavailable");
    match path.canonicalize() {
        Ok(target) if !target.starts_with(root) => Err(outside()),
        Ok(target) if target.is_file() => Ok(target),
        Ok(_) => Err(inaccessible()),
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .ok_or_else(inaccessible)?
                .canonicalize()
                .map_err(|_| inaccessible())?;
            if !parent.starts_with(root) {
                return Err(outside());
            }
            let target = parent.join(path.file_name().ok_or_else(inaccessible)?);
            // Canonicalizing a dangling symlink also returns NotFound.
            match target.symlink_metadata() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(target),
                _ => Err(inaccessible()),
            }
        }
        Err(_) => Err(inaccessible()),
    }
}

pub(super) fn optional_u32(
    params: &Value,
    name: &str,
    minimum: u32,
) -> Result<Option<u32>, RpcError> {
    match &params[name] {
        Value::Null => Ok(None),
        value => value
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .filter(|value| *value >= minimum)
            .map(Some)
            .ok_or_else(RpcError::invalid_params),
    }
}
