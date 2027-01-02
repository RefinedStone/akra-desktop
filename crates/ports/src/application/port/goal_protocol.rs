//! A fixed, owner-local subset of the ADE host protocol, not a general JSON-RPC relay.
use serde_json::Value;

pub const VERSION: u64 = 1;

#[derive(Debug)]
pub enum Request {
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
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Control(p) if p["action"] == "plan" => p["requestId"].as_str(),
            Self::Control(p) | Self::CreateThread(p) => p["requestKey"].as_str(),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct CapacityChange {
    pub token: String,
    pub host_revision: u64,
    pub operation: CapacityOperation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapacityOperation {
    Stop,
    Resume,
    Reset,
    Limits { room: u64, managed: u64, total: u64 },
}
