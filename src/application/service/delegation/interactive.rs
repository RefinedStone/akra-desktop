//! Interpret an interactive observation without granting a PR watcher access to a driver.

use super::*;
use crate::domain::delegation::Recovery;

pub(super) struct Sample {
    pub observed: Result<Observation>,
    pub submitting: bool,
    pub rpc_id: String,
    pub now: i64,
}

impl DelegationCoordinator {
    pub(super) async fn settle_interactive(
        &self,
        store: &DelegationStore,
        old: Delegation,
        route: &Route,
        ports: InteractiveBackends<'_>,
        sample: Sample,
    ) -> Result<()> {
        let Sample {
            observed,
            submitting,
            rpc_id,
            now,
        } = sample;
        let codex = old
            .attempts
            .last()
            .is_some_and(|attempt| attempt.backend_kind == CODEX);
        let mut next = old.clone();
        let mut result = None;
        let mut end = None;
        let mut retry_at = None;
        let mut restart = false;
        let (mut recovery, mut resumes) = (None, None);
        if let Ok(observation) = observed {
            if codex
                && observation.delivery == Delivery::Uncertain
                && observation.phase == Phase::Working
            {
                return Ok(());
            }
            restart = codex
                && observation.reason.as_deref() == Some("codex_restart")
                && observation.delivery == Delivery::Uncertain;
            // Desktop owns this job once it queues the send. Its page has no delivery
            // evidence yet. Retain the attempt and observe it, including after restart.
            let desktop_queued = !codex
                && observation.delivery == Delivery::NotSent
                && observation.phase == Phase::Unknown
                && observation.reason.is_none();
            let observed_delivery = if desktop_queued {
                Delivery::Accepted
            } else if restart && old.delivery == Delivery::Observed {
                Delivery::Observed
            } else {
                observation.delivery
            };
            recovery = observation.recovery.or(observation
                .recovery_exhausted
                .then_some(Recovery::Exhausted));
            resumes = observation.resumes.filter(|count| *count <= 2);
            let recovery_exhausted =
                recovery == Some(Recovery::Exhausted) || observation.phase == Phase::Stopped;
            if (submitting || codex || observation.phase == Phase::Blocked)
                && observed_delivery == Delivery::NotSent
                && !matches!(old.delivery, Delivery::Accepted | Delivery::Observed)
            {
                next.delivery = Delivery::NotSent;
                next.outcome_unknown = false;
                next.phase = observation.phase;
            }
            next.apply_observation(observed_delivery, observation.phase);
            if next.phase == Phase::Failed && !recovery_exhausted && !next.outcome_unknown {
                next.state = State::Interrupted;
            }
            next.reason = observation.reason;
            retry_at = observation.retry_at;
            if next.reason.as_deref() == Some("chat_job_missing") {
                next.state = State::AwaitingHuman;
                next.delivery = Delivery::Uncertain;
                next.outcome_unknown = true;
            }
            if let Some(url) = observation
                .conversation_url
                .filter(|url| safe_chat_url(url))
            {
                next.conversation_url = Some(url);
            }
            if next.phase == Phase::Complete
                && matches!(next.delivery, Delivery::Accepted | Delivery::Observed)
            {
                let collected = if codex {
                    ports.codex.collect(&rpc_id).await
                } else {
                    ports.chat.collect(&rpc_id).await
                };
                if let Ok(text) = collected
                    && !text.trim().is_empty()
                    && text.len() <= 1_048_576
                {
                    next.state = State::Succeeded;
                    next.reason = None;
                    result = Some(text);
                } else {
                    next.reason = Some("result_unavailable".to_owned());
                }
            }
            if next.phase == Phase::Working && !next.outcome_unknown {
                next.last_progress_at = Some(now);
            }
            if next.outcome_unknown {
                next.state = State::AwaitingHuman;
                end = Some(if restart {
                    EndReason::Interrupted
                } else {
                    EndReason::Unknown
                });
            } else if !codex
                && next.phase == Phase::Failed
                && next.reason.as_deref() == Some("rate_limited")
                && matches!(next.delivery, Delivery::Accepted | Delivery::Observed)
            {
                // The page already received the request. Record quota and end this
                // attempt without re-sending it or switching to a fallback backend.
                next.state = State::Failed;
                end = Some(EndReason::Quota);
            } else if !codex && next.phase == Phase::Blocked {
                next.state = State::AwaitingHuman;
                end = Some(EndReason::NeedsHuman);
            } else if next.state != State::Succeeded
                && (next.delivery == Delivery::NotSent
                    || recovery_exhausted
                    || next.phase == Phase::Blocked)
            {
                let reason = classify_reason(next.reason.as_deref(), next.phase);
                end = Some(reason);
                if reason != EndReason::Unknown
                    && recovery != Some(Recovery::InProgress)
                    && (old.session.selected_url().is_none() || next.delivery == Delivery::NotSent)
                    && route.fall_back_on.contains(&reason)
                    && can_fall_back(
                        route.effect,
                        next.delivery,
                        recovery_exhausted,
                        next.phase == Phase::Stopped,
                    )
                {
                    next.state = State::Queued;
                } else if next.delivery == Delivery::NotSent
                    || (codex && reason != EndReason::NeedsHuman)
                {
                    next.state = State::Failed;
                } else if recovery_exhausted
                    && (route.effect == crate::domain::delegation::Effect::SideEffecting
                        || old.session.selected_url().is_some())
                {
                    next.state = State::AwaitingHuman;
                    if next.reason.is_none() {
                        next.reason = Some("chat_recovery_exhausted".into());
                    }
                }
            }
        } else {
            next.phase = Phase::Unreachable;
            next.state = if next.outcome_unknown {
                State::AwaitingHuman
            } else {
                State::Interrupted
            };
            next.reason = Some("desktop_unreachable".to_owned());
            if next.outcome_unknown {
                end = Some(EndReason::Unknown);
            }
        }
        let delivery = next.delivery;
        let phase = next.phase;
        if let Some(attempt) = next.attempts.last_mut() {
            attempt.reason = end;
            attempt.retry_at = retry_at;
            if recovery.is_some() {
                attempt.recovery = recovery;
            }
            if resumes.is_some() {
                attempt.resumes = resumes;
            }
            attempt.record(Evidence {
                source: if codex {
                    if delivery == Delivery::Observed && !restart {
                        EvidenceSource::Stream
                    } else {
                        EvidenceSource::Coordinator
                    }
                } else {
                    EvidenceSource::Browser
                },
                at: now,
                delivery,
                phase,
            });
        }
        if next.state == State::Queued {
            next.delivery = Delivery::NotSent;
            next.phase = Phase::Unknown;
            next.conversation_url = None;
            next.last_progress_at = None;
        }
        if matches!(next_action(&old, false, (self.now)()), NextAction::Expire) {
            next.state = State::Expired;
            next.reason = Some("deadline_exceeded".into());
            let stop = delivery != Delivery::NotSent;
            db(store.clone(), move |store| {
                store.update(&old, &mut next, None, stop)
            })
            .await?;
            return Ok(());
        }
        let forget_codex = codex && (end.is_some() || result.is_some());
        if save(store, old, next, result).await? && forget_codex {
            ports.codex.forget(&rpc_id);
        }
        Ok(())
    }
}

fn safe_chat_url(url: &str) -> bool {
    url.strip_prefix("https://chatgpt.com/c/")
        .is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
