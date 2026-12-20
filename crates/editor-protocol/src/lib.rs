//! Versioned editor messages. No engine types or window handles cross this boundary.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const VERSION: u32 = 1;
pub const MAX_REQUEST: usize = 1024 * 1024;
pub const MAX_REPLY: usize = 32 * 1024 * 1024;
pub const MAX_OPS: usize = 128;

mod commands;
mod edits;
mod tests_ui;
pub use commands::*;
pub use edits::*;
pub use tests_ui::*;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub session_id: String,
    pub version: u32,
    pub project: std::path::PathBuf,
    pub asset_root: std::path::PathBuf,
    pub pid: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub session: Session,
    pub client_id: String,
    pub request_id: Option<String>,
    pub command: Command,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reply {
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub data: Value,
    pub effects: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Problem>,
    /// A single PNG encoded by the renderer. The bridge emits it as MCP image content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Accepted,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Partial,
}

impl Status {
    pub fn pending(self) -> bool {
        matches!(self, Self::Accepted | Self::Running)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

impl Reply {
    pub fn ok(data: Value) -> Self {
        Self {
            status: Status::Succeeded,
            request_id: None,
            data,
            effects: json!({"written_files":[]}),
            error: None,
            png: None,
        }
    }
    pub fn failed(code: &str, message: impl ToString) -> Self {
        Self {
            status: Status::Failed,
            error: Some(Problem {
                code: code.into(),
                message: message.to_string(),
            }),
            ..Self::ok(json!({}))
        }
    }
    pub fn with_id(mut self, id: &str) -> Self {
        self.request_id = Some(id.into());
        self
    }
    pub fn pending(status: Status, id: &str, stage: &str) -> Self {
        Self {
            status,
            ..Self::ok(json!({"stage":stage})).with_id(id)
        }
    }
}

pub fn valid_id(value: &str) -> bool {
    (1..=96).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
}
