//! A fixed, owner-local subset of the ADE host protocol, not a general JSON-RPC relay.
use serde_json::Value;

pub(crate) const VERSION: u64 = 1;

#[derive(Debug)]
pub(crate) enum Request {
    Models,
    ToolHosts,
    Threads,
    Thread(String),
    CreateThread(Value),
    Readiness(String),
    List,
    Status(String),
    Decisions(String),
    Control(Value),
}

impl Request {
    pub(crate) fn key(&self) -> Option<&str> {
        match self {
            Self::Control(p) if p["action"] == "plan" => p["requestId"].as_str(),
            Self::Control(p) | Self::CreateThread(p) => p["requestKey"].as_str(),
            _ => None,
        }
    }
}
