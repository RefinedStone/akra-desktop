use crate::adapter::inbound::kernel_protocol::{
    AttentionItem, delivery_wait_items, dot_usage_hold_item, terminal_turn_item,
};
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::domain::issue_automation::decision::StoredIssueDecision;
use crate::domain::kernel_event::RecordedKernelEvent;
use anyhow::Result;
use std::collections::HashSet;
use std::path::PathBuf;

pub(crate) struct LiveAttentionSources {
    pub decisions: Vec<StoredIssueDecision>,
    pub recent_turns: Vec<RecordedKernelEvent>,
}

pub(crate) fn project(
    workspace: &str,
    view: &super::kernel_host::KernelHostView,
    live: LiveAttentionSources,
) -> Result<Vec<AttentionItem>> {
    use crate::adapter::inbound::kernel_protocol::{issue_decision_attention, snapshot_attention};
    let mut items = snapshot_attention(
        &view.snapshot.planning_parallel.planning_runtime,
        &view.thread_activity,
        view.parallel
            .supervisor
            .as_ref()
            .and_then(|s| s.pr_validation.as_ref()),
    );
    items.extend(live.decisions.iter().filter_map(issue_decision_attention));
    items.extend(stored_items(workspace, live.recent_turns)?);
    Ok(items)
}

pub(crate) fn stored_items(
    workspace: &str,
    recent_turns: Vec<RecordedKernelEvent>,
) -> Result<Vec<AttentionItem>> {
    let mut sources = SqlitePlanningAuthorityAdapter::attention_sources(workspace)?;
    // Independent writers can persist a later event before a published turn event.
    // Compare lifecycle events per thread; a global stored sequence is not an ack.
    sources.turns.extend(recent_turns);
    sources.turns.sort_by_key(|record| record.sequence);
    let mut seen = HashSet::new();
    sources.turns.reverse();
    sources
        .turns
        .retain(|r| seen.insert(r.event.thread_id().to_owned()));
    sources.turns.reverse();
    let mut items: Vec<AttentionItem> = sources
        .turns
        .into_iter()
        .filter_map(terminal_turn_item)
        .chain(sources.waits.into_iter().flat_map(delivery_wait_items))
        .collect();
    // 제안 저장소와 위임 장부를 읽지 못해도 다른 항목은 보인다. 저장소 자리는 한 번만 찾는다 (git 을 부른다).
    match SqlitePlanningAuthorityAdapter::resolve_authority_location_for_read(workspace) {
        Ok(Some(location)) => {
            let runtime = PathBuf::from(location.runtime_dir);
            match super::pr_creation_offer::attention_items(runtime.clone()) {
                Ok(offers) => items.extend(offers),
                Err(error) => {
                    tracing::debug!(error = %error, "PR creation offers could not be read")
                }
            }
            match dot_usage_hold(runtime, chrono::Utc::now().timestamp_millis()) {
                Ok(hold) => items.extend(hold),
                Err(error) => {
                    tracing::debug!(error = %error, "the delegation ledger could not be read")
                }
            }
        }
        Ok(None) => {}
        Err(error) => tracing::debug!(error = %error, "the runtime directory could not be found"),
    }
    Ok(items)
}

/// 사용량 상한으로 연 `dot_room` 회로가 아직 열려 있으면 그 항목이다 (plan 43 §5.5). 위임 장부가 없으면 없다.
fn dot_usage_hold(runtime: PathBuf, now: i64) -> Result<Option<AttentionItem>> {
    let Some(store) = super::production::delegation_store(runtime, true) else {
        return Ok(None);
    };
    Ok(store
        .dot_usage_hold_until()?
        .filter(|until| *until > now)
        .map(dot_usage_hold_item))
}

/*
 * Gateway 가 본 클라이언트 턴의 끝을 이미 도는 저장소 커널에 넘긴다 (#2818). 저장소 신원을 찾는 일은 파일을 읽으므로
 * 중계 고리 밖의 worker 하나에서 한다. 하나의 FIFO 이므로 같은 thread 의 결과가 본 순서대로 기록된다. 커널이 없거나
 * 내려가는 중이면 버린다: 관찰은 중계와 커널 제출을 막지 않는다.
 */
type ObservedTurnEnd = (
    String,
    String,
    String,
    crate::domain::kernel_event::TurnEndOutcome,
);

pub(crate) struct ObservedTurnRecorder {
    ends: std::sync::Mutex<std::sync::mpsc::Sender<ObservedTurnEnd>>,
    context_turns: std::sync::mpsc::SyncSender<(String, String, String)>,
}

impl ObservedTurnRecorder {
    pub(crate) fn new(
        kernels: std::sync::Arc<super::repository_kernel::RepositoryKernelRegistry>,
        context: std::sync::Arc<
            dyn crate::application::port::inbound::work_context_port::WorkContextPort,
        >,
    ) -> Self {
        let (ends, received) = std::sync::mpsc::channel::<ObservedTurnEnd>();
        // 핸들은 버린다. 보내는 쪽이 사라지면 worker 도 끝난다.
        drop(super::core_effect_worker::spawn_worker_with_panic_fallback(
            move || {
                for (folder, thread_id, turn_id, outcome) in received {
                    if let Err(error) =
                        kernels.record_observed_turn_end(&folder, thread_id, turn_id, outcome)
                    {
                        tracing::debug!(error = %error, "observed turn end was not recorded");
                    }
                }
            },
            || tracing::warn!("observed turn end recording stopped after a panic"),
        ));
        let (context_turns, context_turns_received) =
            std::sync::mpsc::sync_channel::<(String, String, String)>(32);
        drop(super::core_effect_worker::spawn_worker_with_panic_fallback(
            move || {
                for (folder, thread_id, turn_id) in context_turns_received {
                    if context
                        .observe_completed_turn(&folder, &thread_id, &turn_id)
                        .is_err()
                    {
                        tracing::debug!("completed turn context paths could not be recorded");
                    }
                }
            },
            || tracing::warn!("context path observation stopped after a panic"),
        ));
        Self {
            ends: std::sync::Mutex::new(ends),
            context_turns,
        }
    }
}

impl crate::application::port::outbound::observed_turn_port::ObservedTurnPort
    for ObservedTurnRecorder
{
    fn turn_ended(
        &self,
        folder: &str,
        thread_id: &str,
        turn_id: &str,
        outcome: crate::domain::kernel_event::TurnEndOutcome,
    ) {
        let end = (
            folder.to_owned(),
            thread_id.to_owned(),
            turn_id.to_owned(),
            outcome,
        );
        let sent = self
            .ends
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .send(end);
        if sent.is_err() {
            tracing::warn!("observed turn end was not recorded: the worker stopped");
        }
    }

    fn context_turn_completed(&self, folder: &str, thread_id: &str, turn_id: &str) {
        if self
            .context_turns
            .try_send((folder.to_owned(), thread_id.to_owned(), turn_id.to_owned()))
            .is_err()
        {
            tracing::debug!("context path observation queue was unavailable");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::inbound::kernel_protocol::AttentionCause;
    use crate::domain::delegation::usage::{
        DOT_USAGE_CEILING_PERCENT, DOT_USAGE_HOLD_MS, UsageChange,
    };

    #[test]
    fn an_open_dot_usage_circuit_is_one_repository_item_until_it_ends() {
        let runtime = crate::test_utils::platform_safe_temp_dir()
            .join(format!("dot-usage-hold-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&runtime).unwrap();
        // 장부가 없으면 만들지 않고 항목도 없다.
        assert!(dot_usage_hold(runtime.clone(), 0).unwrap().is_none());
        assert!(!runtime.join("delegations.sqlite3").exists());
        let store = super::super::production::delegation_store(runtime.clone(), false).unwrap();
        let over = UsageChange::Points(DOT_USAGE_CEILING_PERCENT + 1);
        store.record_dot_usage("a", "dot_room", over, 1).unwrap();
        assert!(dot_usage_hold(runtime.clone(), 2).unwrap().is_none());
        store.record_dot_usage("b", "dot_room", over, 2).unwrap();
        let until = 2 + DOT_USAGE_HOLD_MS;
        let item = dot_usage_hold(runtime.clone(), 3).unwrap().unwrap();
        assert_eq!(item.cause, AttentionCause::DotUsageCeiling);
        assert_eq!(item.id, format!("repository:dot_room:{until}"));
        assert!(item.expires_at.is_some());
        assert!(dot_usage_hold(runtime.clone(), until).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&runtime);
    }
}
