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
        let kind = old
            .attempts
            .last()
            .map_or(CHAT, |attempt| attempt.backend_kind.as_str())
            .to_owned();
        let codex = kind == CODEX;
        let dot = kind == DOT_ROOM;
        let mut next = old.clone();
        let mut result = None;
        let mut end = None;
        let mut retry_at = None;
        let mut restart = false;
        let (mut recovery, mut resumes) = (None, None);
        if let Ok(observation) = observed {
            // 보냈는지 아직 모른다. 고른 때의 기록(`outcome_unknown`)을 그대로 두고 다음 관찰을 기다린다. 마감이 지났으면
            // 기다리지 않고 아래에서 마감한다.
            if (codex || dot)
                && observation.delivery == Delivery::Uncertain
                && observation.phase == Phase::Working
                && !matches!(next_action(&old, false, (self.now)()), NextAction::Expire)
            {
                return Ok(());
            }
            restart = codex
                && observation.reason.as_deref() == Some("codex_restart")
                && observation.delivery == Delivery::Uncertain;
            // Desktop owns this job once it queues the send. Its page has no delivery
            // evidence yet. Retain the attempt and observe it, including after restart.
            let desktop_queued = !codex
                && !dot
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
                let collected = match ports.for_kind(&kind) {
                    Some(port) => port.collect(&rpc_id).await,
                    None => Err(anyhow::anyhow!("{kind} backend unavailable")),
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
                // dot 이 받은 일은 클라우드에서 효과를 냈을 수 있다. 끝나도 다른 경로로 다시 보내지 않는다.
                let dot_accepted =
                    dot && matches!(next.delivery, Delivery::Accepted | Delivery::Observed);
                if reason != EndReason::Unknown
                    && !dot_accepted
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
                } else if dot {
                    EvidenceSource::Coordinator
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
        // 마감 때 읽은 dot 의 결과는 받는다. 그 밖에는 마감이 이긴다.
        if !(dot && result.is_some())
            && matches!(next_action(&old, false, (self.now)()), NextAction::Expire)
        {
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
        // dot 은 사람이 보는 동안에도 방을 계속 읽는다. 작업이 끝났을 때만 기록을 버린다.
        let forget_dot = dot && next.state.terminal();
        // 받아들인 dot 결과 바로 뒤에 계정 사용량의 변화를 잰다 (plan 43 §5.5). 기록을 버리기 전에 읽는다.
        let metered = (dot && next.state == State::Succeeded)
            .then(|| next.attempts.last().map(|attempt| attempt.backend.clone()))
            .flatten()
            .zip(ports.dot);
        let id = next.id.clone();
        if save(store, old, next, result).await? {
            let usage = match metered {
                Some((backend, port)) => Some((backend, port.usage_change(&rpc_id).await)),
                None => None,
            };
            if forget_codex {
                ports.codex.forget(&rpc_id);
            } else if forget_dot && let Some(port) = ports.dot {
                port.forget(&rpc_id);
            }
            // 기록을 버린 뒤에 적는다: 장부 쓰기가 실패해도 adapter 의 기록이 남지 않는다.
            if let Some((backend, change)) = usage {
                let at = (self.now)();
                db(store.clone(), move |store| {
                    store.record_dot_usage(&id, &backend, change, at)
                })
                .await?;
            }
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
