//! Initial settings for a new, empty CLI thread. No turns or existing-thread edits.
use std::collections::BTreeSet;

use anyhow::{Result, anyhow, bail, ensure};
use serde_json::Value;

use super::connection::AppServerConnection;
use super::protocol::{ThreadRecord, ThreadStartResponse};
use super::same_cli_thread_workspace;

#[derive(Debug)]
pub(crate) struct InitialThreadSettings {
    pub(crate) model: String,
    pub(crate) effort: String,
}

impl InitialThreadSettings {
    pub(crate) fn new(model: String, effort: String) -> Result<Self> {
        // Values are server-advertised identifiers, not config fragments or a fixed effort enum.
        for id in [&model, &effort] {
            ensure!(
                (1..=256).contains(&id.len())
                    && !id.starts_with('-')
                    && !id.chars().any(|c| c.is_control() || c.is_whitespace()),
                "invalid initial model or effort"
            );
        }
        Ok(Self { model, effort })
    }

    pub(super) fn check_catalog(&self, connection: &mut AppServerConnection) -> Result<()> {
        // As in ADE, use the visible catalog on this connection, not the planning worker's hidden models.
        let mut seen = BTreeSet::new();
        let mut cursor = None;
        let mut found = false;
        for _ in 0..10 {
            let page = connection
                .list_models(cursor.as_deref(), false)
                .map_err(|_| anyhow!("could not verify the visible model catalog"))?;
            for entry in page
                .data
                .into_iter()
                .filter(|entry| entry.model == self.model)
            {
                ensure!(
                    !found
                        && entry.hidden == Some(false)
                        && entry
                            .supported_reasoning_efforts
                            .iter()
                            .any(|e| e.reasoning_effort == self.effort),
                    "initial model and effort are not an unambiguous visible choice"
                );
                found = true;
            }
            let Some(next) = page.next_cursor else {
                ensure!(found, "initial model is not available");
                return Ok(());
            };
            ensure!(
                !next.trim().is_empty() && seen.insert(next.clone()),
                "invalid model catalog cursor"
            );
            cursor = Some(next);
        }
        bail!("model catalog exceeded the page limit")
    }

    pub(super) fn matches_thread(&self, thread: &ThreadRecord) -> bool {
        // Codex serializes ThreadId as a lower-case, hyphenated UUID. Keep that
        // identity verbatim: never trim, normalize or issue a read for a malformed ID.
        is_canonical_thread_id(&thread.id)
            && thread.status.status_type == "idle"
            && thread.turns.is_empty()
            && thread.model.as_ref().is_none_or(|m| m == &self.model)
            && thread
                .reasoning_effort
                .as_ref()
                .is_none_or(|e| e == &self.effort)
    }

    pub(super) fn verify_start(&self, response: &ThreadStartResponse, cwd: &str) -> Result<()> {
        let get = |key: &str| {
            response
                .runtime_envelope_fields
                .get(key)
                .and_then(Value::as_str)
        };
        ensure!(
            get("model") == Some(self.model.as_str())
                && get("reasoningEffort") == Some(self.effort.as_str())
                && get("cwd").is_some_and(|p| same_cli_thread_workspace(p, cwd))
                && !response.thread.model_provider.trim().is_empty()
                && get("modelProvider") == Some(response.thread.model_provider.as_str())
                && self.matches_thread(&response.thread),
            "could not verify initial thread settings"
        );
        Ok(())
    }
}

fn is_canonical_thread_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => matches!(b, b'0'..=b'9' | b'a'..=b'f'),
        })
}
