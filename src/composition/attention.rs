use crate::adapter::inbound::kernel_protocol::{
    AttentionItem, delivery_wait_items, terminal_turn_item,
};
use crate::adapter::outbound::db::SqlitePlanningAuthorityAdapter;
use crate::domain::issue_automation::decision::StoredIssueDecision;
use crate::domain::kernel_event::RecordedKernelEvent;
use anyhow::Result;
use std::collections::HashSet;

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
    Ok(sources
        .turns
        .into_iter()
        .filter_map(terminal_turn_item)
        .chain(sources.waits.into_iter().flat_map(delivery_wait_items))
        .collect())
}
