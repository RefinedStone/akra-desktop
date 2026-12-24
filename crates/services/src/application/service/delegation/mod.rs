//! One transition authority for the background poller and the standalone PR watcher.
//! The durable store's conditional update is the only permission to send.

mod claim;
mod interactive;
mod review;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::future::BoxFuture;

use crate::application::port::outbound::{
    agent_backend_port::{AgentBackendPort, Dispatch, Observation, TextDispatchProfile},
    delegation_store_port::{DelegationStorePort, Job},
    pr_review_port::PrReviewModelCall,
};
use crate::domain::delegation::{
    Delegation, Delivery, EndReason, Evidence, EvidenceSource, ISSUE_DRAFT_REVIEW_FEATURE,
    NextAction, Phase, State, can_fall_back, next_action,
    policy::{CHAT, CODEX, DOT_ROOM, OPENAI_TEXT, Route},
};

type DelegationStore = Arc<dyn DelegationStorePort>;
type SelectedAccount<'a> = BoxFuture<'a, Option<(String, [u8; 32])>>;

#[derive(Clone, Copy)]
pub struct InteractiveBackends<'a> {
    pub chat: &'a dyn AgentBackendPort,
    pub codex: &'a dyn AgentBackendPort,
    /// dot 메시지 방 백엔드이다 (plan 43). dots 클라우드가 꺼졌으면 없다.
    pub dot: Option<&'a dyn AgentBackendPort>,
    pub workspace: &'a str,
    pub issue_review_profile: TextDispatchProfile,
}

impl<'a> InteractiveBackends<'a> {
    /// 시도의 종류에 맞는 백엔드이다. 그 종류의 백엔드가 없으면 없다.
    fn for_kind(&self, kind: &str) -> Option<&'a dyn AgentBackendPort> {
        match kind {
            CODEX => Some(self.codex),
            DOT_ROOM => self.dot,
            _ => Some(self.chat),
        }
    }
}

pub struct DelegationCoordinator {
    now: Box<dyn Fn() -> i64 + Send + Sync>,
}

enum Source<'a> {
    Poll(InteractiveBackends<'a>, SelectedAccount<'a>),
    Watcher(&'a dyn PrReviewModelCall),
    Sweep,
}

impl DelegationCoordinator {
    pub fn new(now: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        Self { now: Box::new(now) }
    }

    pub async fn reconcile<'a>(
        &'a self,
        store: &'a DelegationStore,
        job: Job,
        backends: InteractiveBackends<'a>,
        account: SelectedAccount<'a>,
    ) -> Result<()> {
        self.advance(store, job, Source::Poll(backends, account))
            .await
    }

    async fn advance(&self, store: &DelegationStore, job: Job, source: Source<'_>) -> Result<()> {
        let (interactive, account, review) = match source {
            Source::Poll(backends, account) => (Some(backends), Some(account), None),
            Source::Watcher(call) => (None, None, Some(call)),
            Source::Sweep => (None, None, None),
        };
        let now = (self.now)();
        let mut old = job.view;
        let action = next_action(&old, job.stop_pending, now);
        let account_id = if action == NextAction::Select && old.session.selected_url().is_some() {
            let current = match account {
                Some(account) => account.await,
                None => None,
            };
            if current
                .as_ref()
                .is_none_or(|(_, digest)| job.account_digest.as_deref() != Some(digest.as_slice()))
            {
                let mut next = old.clone();
                next.state = State::AwaitingHuman;
                next.phase = Phase::Blocked;
                next.reason = Some(
                    if current.is_some() {
                        "chat_account_mismatch"
                    } else {
                        "chat_account_unknown"
                    }
                    .into(),
                );
                save(store, old, next, None).await?;
                return Ok(());
            }

            current.map(|(id, _)| id)
        } else {
            None
        };
        if action == NextAction::Observe
            && old.state == State::AwaitingHuman
            && old.attempts.is_empty()
            && old.session.selected_url().is_some()
        {
            return Ok(());
        }
        // Only the repository watcher holds fresh PR data. Background reconciliation
        // may expire or release these jobs, but must never dispatch or resend them.
        if watcher_route(&job.route)
            && review.is_none()
            && !matches!(action, NextAction::Expire | NextAction::Stop)
        {
            return Ok(());
        }
        let mut rpc_id = old
            .attempts
            .last()
            .map_or_else(|| old.id.clone(), |a| a.id.clone());
        match action {
            NextAction::Stop => {
                let id = old.id;
                if old
                    .attempts
                    .last()
                    .is_some_and(|a| a.backend_kind == OPENAI_TEXT)
                {
                    // The process owning the POST releases capacity when it drops the
                    // request. A restarted process can release an orphan at the deadline.
                    if old.deadline.is_some_and(|deadline| now >= deadline) {
                        store.take_stop(&id)?;
                    }
                    return Ok(());
                }
                // A review sweep has no driver. Only the owner of an interactive
                // backend may consume a pending stop for that backend.
                if let Some(ports) = interactive
                    && db(store.clone(), move |store| store.take_stop(&id)).await?
                {
                    let kind = old
                        .attempts
                        .last()
                        .map_or(CHAT, |attempt| attempt.backend_kind.as_str());
                    if kind == CODEX {
                        ports.codex.stop(&rpc_id).await?;
                    } else if let Some(port) = ports.for_kind(kind) {
                        let _ = port.stop(&rpc_id).await;
                        if kind == DOT_ROOM {
                            // dot 은 멈춤을 보내지 않는다. 끝난 작업의 기록만 버린다.
                            port.forget(&rpc_id);
                        }
                    }
                }
                return Ok(());
            }
            // dot 이 받은 일은 마감 때 방을 한 번 더 읽는다. 다시 보내지 않는다 (plan 43 §5.2.1). 끝났으면 결과를 받고,
            // 아니면 관찰 끝에서 마감한다.
            NextAction::Expire
                if interactive.is_some_and(|ports| ports.dot.is_some())
                    && matches!(old.delivery, Delivery::Accepted | Delivery::Observed)
                    && old
                        .attempts
                        .last()
                        .is_some_and(|a| a.backend_kind == DOT_ROOM) => {}
            NextAction::Expire => {
                let mut next = old.clone();
                next.state = State::Expired;
                next.reason = Some("deadline_exceeded".into());
                let stop = old.state != State::Queued
                    && old.delivery != Delivery::NotSent
                    && old
                        .attempts
                        .last()
                        .is_none_or(|a| a.backend_kind != OPENAI_TEXT);
                db(store.clone(), move |store| {
                    store.update(&old, &mut next, None, stop)
                })
                .await?;
                return Ok(());
            }
            NextAction::None => return Ok(()),
            _ => {}
        }
        let submitting = action == NextAction::Select;
        if !submitting
            && old
                .attempts
                .last()
                .is_some_and(|a| a.backend_kind == OPENAI_TEXT)
        {
            // A second watcher or restart must never replay an ambiguous HTTP POST.
            return Ok(());
        }
        if !submitting
            && old.delivery == Delivery::NotSent
            && old
                .attempts
                .last()
                .is_some_and(|a| a.backend_kind == DOT_ROOM)
        {
            // 보내기 전 검사가 막은 dot 시도이다. 방에는 찾을 것이 없다. 사람이 취소하거나 다시 낸다.
            return Ok(());
        }
        let observed: Result<Observation> = if submitting {
            let Some((claimed, backend, attempt_id)) =
                claim::select_and_claim(store, old, &job.route, interactive, review.is_some(), now)
                    .await?
            else {
                return Ok(());
            };
            old = claimed;
            rpc_id = attempt_id;
            let timeout = Duration::from_millis(
                old.deadline
                    .unwrap_or(now)
                    .saturating_sub((self.now)())
                    .max(0) as u64,
            );
            if backend.kind == OPENAI_TEXT {
                return self
                    .complete_review(
                        store,
                        old,
                        &job.route,
                        review.context("review input unavailable")?,
                        backend.model.as_deref().context("review model missing")?,
                        timeout,
                    )
                    .await;
            }
            let ports = interactive.context("interactive backend unavailable")?;
            let mut request = Dispatch {
                attempt_id: &rpc_id,
                job_id: &old.id,
                instruction: &job.instruction,
                max_resumes: if backend.kind == CHAT {
                    Some(backend.max_resumes.unwrap_or(2).min(2))
                } else {
                    backend.max_resumes
                },
                chat_session: account_id.as_deref().map(|id| (&old.session, id)),
                callback_token: "",
                callback_workspace: ports.workspace,
                model: backend.model.as_deref(),
                profile: (old.caller == ISSUE_DRAFT_REVIEW_FEATURE)
                    .then_some(ports.issue_review_profile),
                timeout,
                dot: backend.dot.as_ref(),
                dot_settings: old.dot_settings.as_ref(),
            };
            if backend.kind == CODEX {
                ports.codex.dispatch(request).await
            } else if backend.kind == DOT_ROOM {
                match ports.dot {
                    Some(dot) => dot.dispatch(request).await,
                    None => Err(anyhow::anyhow!("dot backend unavailable")),
                }
            } else {
                let id = old.id.clone();
                let Some(token) = db(store.clone(), move |store| {
                    store.issue_callback_capability(&id)
                })
                .await?
                else {
                    return Ok(());
                };
                request.callback_token = &token;
                ports.chat.dispatch(request).await
            }
        } else {
            let ports = interactive.context("interactive backend unavailable")?;
            let kind = old
                .attempts
                .last()
                .map_or(CHAT, |a| a.backend_kind.as_str());
            let bound = old
                .attempts
                .last()
                .and_then(|a| job.route.backends.iter().find(|b| b.name == a.backend))
                .and_then(|backend| backend.dot.as_ref());
            match ports.for_kind(kind) {
                Some(port) => port.observe_bound(&rpc_id, bound).await,
                None => Err(anyhow::anyhow!("{kind} backend unavailable")),
            }
        };
        let ports = interactive.context("interactive backend unavailable")?;
        self.settle_interactive(
            store,
            old,
            &job.route,
            ports,
            interactive::Sample {
                observed,
                submitting,
                rpc_id,
                now,
            },
        )
        .await
    }
}

/// The poller must not dispatch or observe this job. Only its deadline or a stop moves it here.
pub(super) fn moves_only_at_deadline(job: &Job) -> bool {
    watcher_route(&job.route) && !job.stop_pending
}

fn watcher_route(route: &Route) -> bool {
    route.requires_defensive_isolation && route.backends.iter().any(|b| b.kind == OPENAI_TEXT)
}

fn classify_reason(reason: Option<&str>, phase: Phase) -> EndReason {
    match (reason, phase) {
        (Some("quota" | "rate_limited" | "usage_limit_exceeded"), _) => EndReason::Quota,
        (Some("transient" | "chat_queue_full" | "chat_host_busy"), _) => EndReason::Transient,
        (Some("rejected"), _) => EndReason::Rejected,
        (Some("result_invalid"), _) => EndReason::ResultInvalid,
        (Some("desktop_unavailable" | "codex_unavailable" | "unavailable"), _) => {
            EndReason::Unavailable
        }
        (Some("unknown"), _) => EndReason::Unknown,
        (Some("codex_interrupted" | "codex_restart"), _) => EndReason::Interrupted,
        (_, Phase::Blocked) => EndReason::NeedsHuman,
        (_, Phase::Failed | Phase::Stopped | Phase::Disconnected) => EndReason::Interrupted,
        _ => EndReason::Unknown,
    }
}

// This is the independent worker's ledger access, not a listener request. The
// poller retains its per-job activity guard while waiting for these operations.
async fn db<T: Send + 'static>(
    store: DelegationStore,
    operation: impl FnOnce(DelegationStore) -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || operation(store)).await?
}

async fn save(
    store: &DelegationStore,
    old: Delegation,
    mut next: Delegation,
    result: Option<String>,
) -> Result<bool> {
    db(store.clone(), move |store| {
        store.update(&old, &mut next, result.as_deref(), false)
    })
    .await
}
