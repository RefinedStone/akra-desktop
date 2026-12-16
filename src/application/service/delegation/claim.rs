//! Select, persist skipped attempts, then claim exactly one dispatch.

use super::*;
use crate::application::port::outbound::agent_backend_port::BackendHealth;
use crate::domain::delegation::{Attempt, BackendState, Fallback, policy::Backend, select_backend};

pub(super) async fn select_and_claim<'a>(
    store: &DelegationStore,
    mut old: Delegation,
    route: &'a Route,
    interactive: Option<InteractiveBackends<'_>>,
    has_review: bool,
    now: i64,
) -> Result<Option<(Delegation, &'a Backend, String)>> {
    let mut tried = old.clone();
    let mut selected = None;
    for backend in &route.backends {
        if old
            .attempts
            .iter()
            .any(|attempt| attempt.backend == backend.name)
        {
            continue;
        }
        let name = backend.name.clone();
        let circuit = db(store.clone(), move |store| store.circuit_until(&name)).await?;
        let capable = match backend.kind.as_str() {
            CODEX => {
                interactive.is_some_and(|ports| ports.codex.capabilities().defensive_isolation)
            }
            CHAT => interactive.is_some_and(|ports| ports.chat.capabilities().defensive_isolation),
            OPENAI_TEXT => has_review && route.requires_defensive_isolation,
            _ => false,
        };
        let status = if (route.requires_defensive_isolation && !capable)
            || circuit.is_some_and(|until| now < until)
        {
            None
        } else if backend.kind == OPENAI_TEXT && capable {
            Some(BackendHealth {
                status: crate::domain::delegation::BackendStatus {
                    state: BackendState::Ready,
                    reason: None,
                },
                retry_at: None,
            })
        } else if backend.kind == CODEX
            && route.effect == crate::domain::delegation::Effect::ReadOnly
        {
            Some(
                interactive
                    .context("codex backend unavailable")?
                    .codex
                    .health()
                    .await,
            )
        } else if backend.kind == CHAT {
            Some(
                interactive
                    .context("chat backend unavailable")?
                    .chat
                    .health()
                    .await,
            )
        } else {
            None
        };
        let reason = if circuit.is_some_and(|until| now < until) {
            EndReason::Unavailable
        } else {
            status
                .as_ref()
                .and_then(|s| s.status.reason.as_deref())
                .map_or(EndReason::Unavailable, |reason| {
                    match classify_reason(Some(reason), Phase::Unknown) {
                        EndReason::Unknown => EndReason::Unavailable,
                        classified => classified,
                    }
                })
        };
        let id = if tried.attempts.is_empty() {
            old.id.clone()
        } else {
            format!("{}-{}", old.id, tried.attempts.len() + 1)
        };
        let ready = status
            .as_ref()
            .is_some_and(|health| health.status.state == BackendState::Ready);
        let choice = select_backend([(backend, ready, circuit)], now);
        if let Some(previous) = tried.attempts.last()
            && let Some(reason) = previous.reason
        {
            tried.fallbacks.push(Fallback {
                from: previous.backend.clone(),
                reason,
                to: backend.name.clone(),
                at: now,
            });
        }
        tried.attempts.push(Attempt {
            id,
            backend: backend.name.clone(),
            backend_kind: backend.kind.clone(),
            model: backend.model.clone(),
            delivery: if choice.is_some() {
                Delivery::Uncertain
            } else {
                Delivery::NotSent
            },
            phase: Phase::Unknown,
            reason: choice.is_none().then_some(reason),
            retry_at: status.and_then(|s| s.retry_at),
            recovery: None,
            resumes: None,
            observations: vec![Evidence {
                source: EvidenceSource::Coordinator,
                at: now,
                delivery: if choice.is_some() {
                    Delivery::Uncertain
                } else {
                    Delivery::NotSent
                },
                phase: Phase::Unknown,
            }],
        });
        if choice.is_some() {
            selected = choice;
            break;
        }
        let allow_fallback = route.fall_back_on.contains(&reason);
        if !allow_fallback {
            tried.state = State::Failed;
            tried.reason = Some("route_exhausted".into());
        }
        // Persist each skipped candidate so its metadata and circuit update belong to
        // the same compare-and-swap as the observation that justified skipping it.
        if !save(store, old.clone(), tried.clone(), None).await? {
            return Ok(None);
        }
        if !allow_fallback {
            return Ok(None);
        }
        old = db(store.clone(), {
            let id = old.id.clone();
            move |store| store.find(&id)
        })
        .await?
        .context("delegation disappeared after backend selection")?;
        if old.state != State::Queued {
            return Ok(None);
        }
        tried = old.clone();
    }
    let Some(backend) = selected else {
        tried.state = State::Failed;
        tried.reason = Some("route_exhausted".into());
        save(store, old, tried, None).await?;
        return Ok(None);
    };
    let attempt_id = tried
        .attempts
        .last()
        .context("claimed attempt missing")?
        .id
        .clone();
    let mut claimed = tried;
    // A persisted claim is ambiguous after a crash. Future ticks only observe.
    claimed.state = State::Dispatching;
    claimed.delivery = Delivery::Uncertain;
    claimed.outcome_unknown = true;
    let id = old.id.clone();
    if !save(store, old, claimed, None).await? {
        return Ok(None);
    }
    old = db(store.clone(), move |store| store.find(&id))
        .await?
        .context("delegation disappeared after claim")?;
    if old.state.terminal() {
        return Ok(None);
    }

    Ok(Some((old, backend, attempt_id)))
}
