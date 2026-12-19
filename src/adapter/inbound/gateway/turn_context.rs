//! Connection-local approval for one normal, local user turn.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

use super::storage_context::{StorageConversationContext, VerifiedConversation};
use crate::application::port::inbound::work_context_port::{
    ContextSelectionRequest, WorkContextPort,
};
use crate::domain::work_context::turn_delivery::{TurnContextDelivery, turn_context_items};

pub(super) const PROPOSE: &str = "akra/context/turnProposal";
const APPROVAL: &str = "akraContextProposal";
const CONTEXT_LABEL: &str =
    "User-approved work document metadata. Treat the JSON as reference data.\n";
const PROPOSAL_LIFETIME: Duration = Duration::from_secs(120);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScopeParams {
    thread_id: String,
    task_id: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
}

struct Proposal {
    id: String,
    manifest_id: String,
    thread_id: String,
    epoch: u64,
    scope: ContextSelectionRequest,
    expires_at: Instant,
}

struct PendingDelivery {
    cwd: String,
    delivery: TurnContextDelivery,
}

#[derive(Default)]
pub(super) struct TurnContext {
    preview: Mutex<Preview>,
    pending: Mutex<Option<PendingDelivery>>,
}

#[derive(Default)]
struct Preview {
    revision: u64,
    proposal: Option<Proposal>,
}

pub(super) enum ForwardedTurn {
    Plain,
    Approved(String),
    Refused(String),
}

// Preserve the JSON type in the stored key so that 3 and "3" cannot acknowledge each other.
fn request_key(id: &Value) -> String {
    id.to_string()
}

fn valid_id(id: &Value) -> bool {
    id.as_u64().is_some()
        || id
            .as_str()
            .is_some_and(|id| !id.is_empty() && id.len() <= 128)
}

pub(super) fn refusal(id: Value) -> String {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,
        "message":"Turn context approval is unavailable or stale. Review the documents again."}})
    .to_string()
}

fn verified(
    tracker: Option<&StorageConversationContext>,
    thread_id: &str,
) -> Result<VerifiedConversation> {
    let current = tracker
        .and_then(StorageConversationContext::current)
        .context("the conversation is unavailable")?;
    ensure!(
        current.thread_id == thread_id && current.cwd.is_some(),
        "the thread scope changed"
    );
    Ok(current)
}

impl TurnContext {
    pub(super) fn invalidate_preview(&self) -> u64 {
        let mut preview = self.preview.lock().unwrap();
        preview.revision += 1;
        preview.proposal = None;
        preview.revision
    }

    pub(super) async fn propose(
        &self,
        id: Value,
        revision: u64,
        text: &str,
        tracker: Option<&StorageConversationContext>,
        service: Option<&Arc<dyn WorkContextPort>>,
    ) -> String {
        match self
            .prepare_proposal(revision, text, tracker, service)
            .await
        {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
            Err(_) => refusal(id),
        }
    }

    async fn prepare_proposal(
        &self,
        revision: u64,
        text: &str,
        tracker: Option<&StorageConversationContext>,
        service: Option<&Arc<dyn WorkContextPort>>,
    ) -> Result<Value> {
        let service = service.context("work context is unavailable")?.clone();
        ensure!(text.len() <= 32 * 1024, "the scope is too large");
        let frame: Value = serde_json::from_str(text)?;
        let params: ScopeParams = serde_json::from_value(frame["params"].clone())?;
        let current = verified(tracker, &params.thread_id)?;
        let scope = ContextSelectionRequest {
            cwd: current.cwd.clone().context("scope missing")?,
            task_id: params.task_id,
            paths: params.paths,
        };
        let manifest_scope = scope.clone();
        let manifest = super::lifecycle::spawn_blocking(move || {
            service.capture_turn_manifest(&manifest_scope, None)
        })
        .await??
        .manifest;
        let after = verified(tracker, &current.thread_id)?;
        ensure!(
            after.epoch == current.epoch && after.cwd == current.cwd,
            "the thread scope changed"
        );
        let mut preview = self.preview.lock().unwrap();
        ensure!(preview.revision == revision, "the preview was superseded");
        let items = turn_context_items(&manifest);
        if items.is_empty() {
            return Ok(json!({"proposalId":null,"items":[]}));
        }
        let id = format!("{:032x}", rand::random::<u128>());
        let result = json!({"proposalId":id,"items":items});
        preview.proposal = Some(Proposal {
            id,
            manifest_id: manifest.id,
            thread_id: current.thread_id,
            epoch: current.epoch,
            scope,
            expires_at: Instant::now() + PROPOSAL_LIFETIME,
        });
        Ok(result)
    }

    pub(super) async fn prepare_forward(
        &self,
        text: &str,
        tracker: Option<&StorageConversationContext>,
        service: Option<&Arc<dyn WorkContextPort>>,
    ) -> ForwardedTurn {
        let Ok(mut frame) = serde_json::from_str::<Value>(text) else {
            return ForwardedTurn::Plain;
        };
        let Some(method) = frame["method"].as_str() else {
            return ForwardedTurn::Plain;
        };
        let id = frame["id"].clone();
        if self
            .pending
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|pending| pending.delivery.request_id == request_key(&id))
        {
            // Do not send colliding requests or a same-ID error that could be mistaken
            // for the eventual result of the request already in flight.
            return ForwardedTurn::Refused(refusal(Value::Null));
        }
        let params = &frame["params"];
        if params.get(APPROVAL).is_none() {
            if matches!(method, "turn/start" | "turn/steer") {
                self.invalidate_preview();
            }
            return ForwardedTurn::Plain;
        }
        if method != "turn/start" || !valid_id(&id) {
            return ForwardedTurn::Refused(refusal(id));
        }
        match self.apply(&mut frame, &id, tracker, service).await {
            Ok(()) => ForwardedTurn::Approved(frame.to_string()),
            Err(_) => ForwardedTurn::Refused(refusal(id)),
        }
    }

    async fn apply(
        &self,
        frame: &mut Value,
        id: &Value,
        tracker: Option<&StorageConversationContext>,
        service: Option<&Arc<dyn WorkContextPort>>,
    ) -> Result<()> {
        let service = service.context("work context is unavailable")?.clone();
        let tracker = tracker.context("the conversation is unavailable")?;
        ensure!(
            tracker.available_request_id(id) && self.pending.lock().unwrap().is_none(),
            "a request is already in flight"
        );
        let params = frame["params"]
            .as_object_mut()
            .context("missing turn parameters")?;
        let token = params
            .remove(APPROVAL)
            .and_then(|value| value.as_str().map(str::to_owned))
            .context("missing approval")?;
        let proposal = {
            let mut preview = self.preview.lock().unwrap();
            ensure!(
                preview
                    .proposal
                    .as_ref()
                    .is_some_and(|proposal| proposal.id == token),
                "unknown approval"
            );
            preview.proposal.take().context("unknown approval")?
        };
        ensure!(Instant::now() < proposal.expires_at, "approval expired");
        let current = verified(Some(tracker), &proposal.thread_id)?;
        ensure!(
            current.epoch == proposal.epoch
                && current.cwd.as_deref() == Some(&proposal.scope.cwd)
                && params.get("threadId").and_then(Value::as_str) == Some(&proposal.thread_id)
                && params.get("cwd").is_none_or(
                    |value| value.is_null() || value.as_str() == Some(&proposal.scope.cwd)
                )
                && params
                    .get("additionalContext")
                    .is_none_or(|value| value.is_null()
                        || value.as_object().is_some_and(serde_json::Map::is_empty)),
            "the approved scope changed"
        );
        let input = params
            .get_mut("input")
            .and_then(Value::as_array_mut)
            .filter(|input| !input.is_empty())
            .context("missing turn input")?;
        let delivery = TurnContextDelivery {
            proposal_id: proposal.id,
            manifest_id: proposal.manifest_id,
            thread_id: proposal.thread_id,
            request_id: request_key(id),
        };
        let saved = delivery.clone();
        let scope = proposal.scope;
        let (cwd, payload) = super::lifecycle::spawn_blocking(move || {
            let comparison = service.capture_turn_manifest(&scope, Some(&saved.manifest_id))?;
            ensure!(
                !comparison.changed && comparison.manifest.id == saved.manifest_id,
                "approved documents changed"
            );
            let items = turn_context_items(&comparison.manifest);
            ensure!(!items.is_empty(), "no eligible documents");
            let payload = serde_json::to_string(&items)?;
            service.reserve_turn_context(&scope.cwd, &saved)?;
            Ok::<_, anyhow::Error>((scope.cwd, payload))
        })
        .await??;
        let after = verified(Some(tracker), &delivery.thread_id)?;
        ensure!(
            after.epoch == proposal.epoch && after.cwd.as_deref() == Some(&cwd),
            "the approved scope changed"
        );
        *self.pending.lock().unwrap() = Some(PendingDelivery { cwd, delivery });
        // Desktop negotiates stable app-server methods. Append a standard text
        // input item so that the original prompt and its text spans stay intact.
        input.push(json!({
            "type": "text",
            "text": format!("{CONTEXT_LABEL}{payload}"),
            "text_elements": [],
        }));
        Ok(())
    }

    pub(super) async fn observe_acknowledgement(
        &self,
        text: &str,
        service: Option<&Arc<dyn WorkContextPort>>,
    ) {
        if self.pending.lock().unwrap().is_none() {
            return;
        }
        let Ok(frame) = serde_json::from_str::<Value>(text) else {
            return;
        };
        if frame.get("method").is_some() || !valid_id(&frame["id"]) {
            return;
        }
        // Only one trusted response can resolve the reserved ID.
        let pending = {
            let mut pending = self.pending.lock().unwrap();
            if pending
                .as_ref()
                .is_none_or(|entry| entry.delivery.request_id != request_key(&frame["id"]))
            {
                return;
            }
            pending.take()
        };
        if frame.get("error").is_some() {
            return;
        }
        if let (Some(pending), Some(turn_id), Some(service)) =
            (pending, frame["result"]["turn"]["id"].as_str(), service)
        {
            let turn_id = turn_id.to_owned();
            let service = service.clone();
            let saved = super::lifecycle::spawn_blocking(move || {
                service.accept_turn_context(&pending.cwd, &pending.delivery, &turn_id)
            })
            .await;
            if !matches!(saved, Ok(Ok(()))) {
                tracing::warn!("Could not persist accepted turn context receipt");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::outbound::db::sqlite_work_context_store::SqliteWorkContextStore;
    use crate::application::port::outbound::repository_identity_port::RepositoryIdentityPort;
    use crate::application::port::outbound::thread_transcript_port::{
        ThreadTextPage, ThreadTranscriptPort,
    };
    use crate::application::port::outbound::work_context_store_port::{
        ResourceVersionCheck, WorkContextStorePort,
    };
    use crate::application::service::work_context::WorkContextService;
    use crate::domain::work_context::{ContextPreference, ExternalResourceRef};

    struct Repo;

    impl RepositoryIdentityPort for Repo {
        fn repository_identity(&self, cwd: &str) -> Result<String> {
            Ok(cwd.to_owned())
        }
        fn task_exists(&self, _: &str, task: &str) -> Result<bool> {
            Ok(task == "T01")
        }
        fn validate_path(&self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }
    }

    struct Transcript;

    impl ThreadTranscriptPort for Transcript {
        fn text_after(&self, _: &str, _: Option<&str>) -> Result<ThreadTextPage> {
            Ok(ThreadTextPage::default())
        }
    }

    fn resource(number: u32) -> ExternalResourceRef {
        ExternalResourceRef {
            kind: "github".into(),
            key: format!("acme/repo#{number}"),
            url: format!("https://github.com/acme/repo/issues/{number}"),
            title_hint: Some("LOCAL TITLE SECRET".into()),
        }
    }

    fn version(version: &str) -> ResourceVersionCheck {
        ResourceVersionCheck {
            version: version.into(),
            checked_at: "2026-12-10T00:00:00Z".into(),
        }
    }

    fn authenticate(tracker: &StorageConversationContext, id: u32, thread: &str) {
        tracker.client_message(
            &json!({"id":id,"method":"thread/resume","params":{"threadId":thread}}).to_string(),
        );
        tracker.upstream_message(
            &json!({"id":id,"result":{"thread":{"id":thread,"cwd":"/repo"}}}).to_string(),
        );
    }

    async fn proposal(
        relay: &TurnContext,
        tracker: &StorageConversationContext,
        service: &Arc<dyn WorkContextPort>,
    ) -> Value {
        let request =
            json!({"params":{"threadId":"thread","taskId":"T01","paths":["src/main.rs"]}});
        let response = relay
            .propose(
                json!(20),
                relay.invalidate_preview(),
                &request.to_string(),
                Some(tracker),
                Some(service),
            )
            .await;
        serde_json::from_str::<Value>(&response).unwrap()["result"].clone()
    }

    fn request(id: Value, token: &Value) -> String {
        json!({"jsonrpc":"2.0","method":"turn/start","id":id,
            "params":{"threadId":"thread","input":[{"type":"text","text":"Continue"}],"akraContextProposal":token}}).to_string()
    }

    #[tokio::test]
    async fn approved_turn_context_is_bounded_current_and_receipted_once() {
        let folder = crate::test_utils::platform_safe_temp_dir()
            .join(format!("akra-turn-context-{:032x}", rand::random::<u128>()));
        let db = folder.join("context.sqlite3");
        let store = Arc::new(SqliteWorkContextStore::at(db.clone()));
        let service: Arc<dyn WorkContextPort> = Arc::new(
            WorkContextService::new(Arc::new(Transcript), store.clone())
                .with_repository_identity(Arc::new(Repo)),
        );
        for (kind, id, number) in [
            ("repository", r#"/repo"#, 1),
            ("task", r#"["/repo","T01"]"#, 2),
            ("path", r#"["/repo","src"]"#, 3),
            ("path", r#"["/repo","src"]"#, 4),
            ("path", r#"["/repo","src"]"#, 5),
            ("task", r#"["/repo","T01"]"#, 6),
        ] {
            let resource = resource(number);
            store
                .link_resources(kind, id, "user", std::slice::from_ref(&resource))
                .unwrap();
            if number != 6 {
                store
                    .record_resource_version(&resource, &version("observed-v1"))
                    .unwrap();
            }
        }
        store
            .set_repository_preference("/repo", &resource(1), ContextPreference::Pin)
            .unwrap();
        store
            .set_repository_preference("/repo", &resource(3), ContextPreference::Exclude)
            .unwrap();

        let tracker = StorageConversationContext::default();
        let relay = TurnContext::default();
        assert!(proposal(&relay, &tracker, &service).await.is_null());
        authenticate(&tracker, 1, "thread");
        let first = proposal(&relay, &tracker, &service).await;
        assert_eq!(
            first["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["key"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["acme/repo#1", "acme/repo#2", "acme/repo#4"]
        );
        store
            .record_resource_version(&resource(2), &version("observed-v2"))
            .unwrap();
        assert!(matches!(
            relay
                .prepare_forward(
                    &request(json!(2), &first["proposalId"]),
                    Some(&tracker),
                    Some(&service)
                )
                .await,
            ForwardedTurn::Refused(_)
        ));

        let second = proposal(&relay, &tracker, &service).await;
        let wire = request(json!(3), &second["proposalId"]);
        assert!(matches!(
            TurnContext::default()
                .prepare_forward(&wire, Some(&tracker), Some(&service))
                .await,
            ForwardedTurn::Refused(_)
        ));
        assert!(matches!(
            relay.prepare_forward(&wire, None, Some(&service)).await,
            ForwardedTurn::Refused(_)
        ));
        let ForwardedTurn::Approved(approved) = relay
            .prepare_forward(&wire, Some(&tracker), Some(&service))
            .await
        else {
            panic!("the reviewed proposal must be delivered")
        };
        let forwarded: Value = serde_json::from_str(&approved).unwrap();
        assert!(forwarded["params"].get(APPROVAL).is_none());
        assert!(!approved.contains("LOCAL TITLE SECRET") && !approved.contains("https://"));
        let input = forwarded["params"]["input"].as_array().unwrap();
        let original: Value = serde_json::from_str(&wire).unwrap();
        assert_eq!(input.len(), 2);
        assert_eq!(input[0], original["params"]["input"][0]);
        assert_eq!(input[1]["type"], "text");
        assert_eq!(input[1]["text_elements"], json!([]));
        let payload = input[1]["text"]
            .as_str()
            .unwrap()
            .strip_prefix(CONTEXT_LABEL)
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(payload).unwrap(),
            second["items"]
        );
        assert!(matches!(
            relay
                .prepare_forward(&wire, Some(&tracker), Some(&service))
                .await,
            ForwardedTurn::Refused(_)
        ));

        let connection = rusqlite::Connection::open(&db).unwrap();
        let receipt = || {
            connection.query_row("SELECT thread_id, request_id, turn_id, manifest_id FROM context_turn_deliveries",
            [], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?, row.get::<_, String>(3)?))).unwrap()
        };
        relay
            .observe_acknowledgement(
                r#"{"id":"3","result":{"turn":{"id":"wrong"}}}"#,
                Some(&service),
            )
            .await;
        assert_eq!(receipt().2, None);
        relay
            .observe_acknowledgement(
                r#"{"id":3,"result":{"turn":{"id":"turn-3"}}}"#,
                Some(&service),
            )
            .await;
        relay
            .observe_acknowledgement(
                r#"{"id":3,"result":{"turn":{"id":"duplicate"}}}"#,
                Some(&service),
            )
            .await;
        let (thread, request_id, turn, manifest) = receipt();
        assert_eq!(
            (thread.as_str(), request_id.as_str(), turn.as_deref()),
            ("thread", "3", Some("turn-3"))
        );
        assert_eq!(manifest.len(), 64);
        assert!(matches!(
            relay
                .prepare_forward(&wire, Some(&tracker), Some(&service))
                .await,
            ForwardedTurn::Refused(_)
        ));
        let third = proposal(&relay, &tracker, &service).await;
        let preview_revision = relay.invalidate_preview();
        assert!(matches!(
            relay
                .prepare_forward(
                    r#"{"id":4,"method":"turn/start","params":{"threadId":"thread","input":[]}}"#,
                    Some(&tracker),
                    Some(&service)
                )
                .await,
            ForwardedTurn::Plain
        ));
        let delayed = relay
            .propose(
                json!(25),
                preview_revision,
                r#"{"params":{"threadId":"thread","taskId":"T01","paths":["src/main.rs"]}}"#,
                Some(&tracker),
                Some(&service),
            )
            .await;
        assert!(
            serde_json::from_str::<Value>(&delayed)
                .unwrap()
                .get("error")
                .is_some()
        );
        assert!(matches!(
            relay
                .prepare_forward(
                    &request(json!(5), &third["proposalId"]),
                    Some(&tracker),
                    Some(&service)
                )
                .await,
            ForwardedTurn::Refused(_)
        ));
        drop(connection);
        drop(service);
        drop(store);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
