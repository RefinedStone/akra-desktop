//! Akra 가 맡긴 일의 조건과 정해진 끝이다 (plan 65 C5, #4450).
use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::super::runtime_projection::load_runtime_projection_snapshot;
use super::super::store::load_task_authority_from_connection;
use super::super::{SqlitePlanningAuthorityAdapter, open_authority_connection};
use super::{ensure_work_order_tables, load_task_membership};
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityDistributorQueueRecord;
use crate::application::port::outbound::planning_work_order_repository_port::validate_work_order_id;
use crate::domain::handed_work::{
    HANDED_WORK_ORIGIN, HandedWork, HandedWorkDelivery, HandedWorkFailure, HandedWorkRecords,
    HandedWorkState, HandedWorkTerms,
};
use crate::domain::parallel_mode::ParallelModeSlotLeaseSnapshot;

fn connect(workspace: &str) -> Result<Connection> {
    let location =
        SqlitePlanningAuthorityAdapter::resolve_authority_location_from_workspace(workspace)?;
    let connection = open_authority_connection(&location)?;
    ensure_work_order_tables(&connection)?;
    Ok(connection)
}

/// 등록 전에 끊긴 맡기기는 조건만 남긴다. 그때는 다음 맡기기의 조건이 그것을 바꾼다.
pub(super) fn store_terms(
    workspace: &str,
    attempt_id: &str,
    terms: &HandedWorkTerms,
) -> Result<()> {
    validate_work_order_id(attempt_id)?;
    connect(workspace)?.execute(
        "INSERT INTO planning_work_order_handed_work (work_order_id, terms_json) VALUES (?1, ?2)
         ON CONFLICT(work_order_id) DO UPDATE SET terms_json=excluded.terms_json
         WHERE NOT EXISTS(SELECT 1 FROM planning_work_orders WHERE work_order_id=?1)",
        params![attempt_id, serde_json::to_string(terms)?],
    )?;
    Ok(())
}

pub(in super::super) fn load(workspace: &str, task_id: &str) -> Result<Option<HandedWork>> {
    let mut connection = connect(workspace)?;
    read(&connection.transaction()?, task_id)
}

/// PR 의 검사를 고치는 작업처럼 뒤에 더한 작업도 그 일의 것이다.
pub(in super::super) fn task_ids(workspace: &str) -> Result<BTreeSet<String>> {
    connect(workspace)?
        .prepare(
            "SELECT task_id FROM planning_work_order_tasks
             JOIN planning_work_orders USING (work_order_id) WHERE origin=?1",
        )?
        .query_map([HANDED_WORK_ORIGIN], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()
        .context("failed to read the handed tasks")
}

fn read(transaction: &Transaction<'_>, task_id: &str) -> Result<Option<HandedWork>> {
    let Some(attempt_id) = handed_attempt(transaction, task_id)? else {
        return Ok(None);
    };
    let (terms, outcome, started): (String, Option<String>, bool) = transaction
        .query_row(
            "SELECT terms_json, outcome, EXISTS(SELECT 1 FROM planning_work_order_started_tasks
                WHERE work_order_id=?1 AND task_id=?2)
             FROM planning_work_order_handed_work WHERE work_order_id=?1",
            params![attempt_id, task_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .context("handed work has no stored terms")?;
    Ok(Some(HandedWork {
        terms: serde_json::from_str(&terms)?,
        outcome: outcome
            .map(|value| serde_json::from_str(&value))
            .transpose()?,
        started,
    }))
}

pub(in super::super) fn fail(
    workspace: &str,
    task_id: &str,
    reason: HandedWorkFailure,
) -> Result<()> {
    let mut connection = connect(workspace)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if handed_attempt(&transaction, task_id)?.is_none() {
        bail!("only handed work can record this failure");
    }
    settle(&transaction, task_id, &HandedWorkState::Failed { reason })?;
    transaction.commit()?;
    Ok(())
}

/// 병렬 모드를 다시 켜면 slot, 실행, 배달의 줄이 지워질 수 있다. 그래서 끝은 그 줄을 쓰는 거래 안에서 여기에도 적는다.
/// 맡긴 일이 아니면 아무 일도 하지 않는다. 열린 PR 은 실패보다 앞선다.
pub(in super::super) fn settle(
    transaction: &Transaction<'_>,
    task_id: &str,
    outcome: &HandedWorkState,
) -> Result<()> {
    ensure_work_order_tables(transaction)?;
    transaction.execute(
        "UPDATE planning_work_order_handed_work SET outcome=?2
         WHERE work_order_id=(SELECT work_order_id FROM planning_work_order_tasks WHERE task_id=?1)
           AND (outcome IS NULL OR ?3)",
        params![
            task_id,
            serde_json::to_string(outcome)?,
            matches!(outcome, HandedWorkState::Pull { .. })
        ],
    )?;
    Ok(())
}

pub(in super::super) fn settle_pull(
    transaction: &Transaction<'_>,
    record: &PlanningAuthorityDistributorQueueRecord,
) -> Result<()> {
    let Some(number) = record.pull_request_number else {
        return Ok(());
    };
    let head_sha = record.effective_source_commit_sha();
    settle(
        transaction,
        &record.task_id,
        &HandedWorkState::Pull { number, head_sha },
    )
}

/// 실행과 배달의 줄을 지우기 전에, 그 줄로만 알 수 있는 실패를 적는다. 그래야 지운 뒤에도 까닭이 같다. 줄이 사라진
/// slot 의 lease 를 지운 다음에 부른다. 지우는 배달은 다시 시도되지 않으므로 기다리는 것으로 보지 않는다.
pub(in super::super) fn settle_removed(
    transaction: &Transaction<'_>,
    removes: impl Fn(&str) -> bool,
) -> Result<()> {
    ensure_work_order_tables(transaction)?;
    let open = transaction
        .prepare(
            "SELECT task_id FROM planning_work_order_tasks
             JOIN planning_work_order_handed_work USING (work_order_id) WHERE outcome IS NULL",
        )?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if open.is_empty() {
        return Ok(());
    }
    let runtime = load_runtime_projection_snapshot(transaction)?;
    let tasks = load_task_authority_from_connection(transaction)?
        .context("planning task authority is unavailable")?
        .tasks;
    for task_id in &open {
        let session = runtime.latest_session(task_id);
        let delivery = runtime.latest_delivery(task_id);
        let row = delivery
            .map(|record| &record.queue_item_id)
            .or(session.map(|session| &session.session_key));
        if !row.is_some_and(|key| removes(key)) {
            continue;
        }
        let Some(work) = read(transaction, task_id)? else {
            continue;
        };
        let state = HandedWorkState::from_records(HandedWorkRecords {
            work: &work,
            task: tasks
                .iter()
                .find(|task| &task.id == task_id)
                .map(|task| task.status),
            leased: runtime.has_lease(task_id),
            session,
            delivery: delivery.map(|record| HandedWorkDelivery {
                state: record.queue_state,
                waits: false,
            }),
        });
        if matches!(state, HandedWorkState::Failed { .. }) {
            settle(transaction, task_id, &state)?;
        }
    }
    Ok(())
}

/// 시도 하나는 한 번만 돈다. 시작한 뒤에는 slot 을 쥔 동안만 허가한다. 그래서 kernel 이 죽었다 살아나도 끝난 시도가
/// 다시 돌지 않고, PR 검증이 같은 시도에 더한 작업도 돌지 않는다.
pub(super) fn may_run(connection: &Connection, attempt_id: &str, task_id: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM planning_work_order_handed_work
                WHERE work_order_id=?1 AND json_extract(outcome,'$.state')='failed')
            AND (NOT EXISTS(SELECT 1 FROM planning_work_order_started_tasks
                    WHERE work_order_id=?1)
                OR EXISTS(SELECT 1 FROM runtime_slot_leases
                    WHERE json_extract(content,'$.task_id')=?2))",
        params![attempt_id, task_id],
        |row| row.get(0),
    )?)
}

/// 조건을 본 뒤 slot 을 잡는 사이에 통합 브랜치의 설정이 바뀔 수 있다. 그래서 lease 를 적는 거래에서 굳힌 대상을 본다.
pub(in super::super) fn require_frozen_base(
    transaction: &Transaction<'_>,
    lease: &ParallelModeSlotLeaseSnapshot,
) -> Result<()> {
    ensure_work_order_tables(transaction)?;
    let Some(work) = read(transaction, &lease.task_id)? else {
        return Ok(());
    };
    let frozen = lease
        .delivery_target
        .as_ref()
        .map(|target| target.integration_branch.as_str());
    if frozen != Some(work.terms.base_branch.as_str()) {
        bail!(
            "handed work was refused: the slot delivers to {frozen:?}, not to `{}`",
            work.terms.base_branch
        );
    }
    Ok(())
}

fn handed_attempt(connection: &Connection, task_id: &str) -> Result<Option<String>> {
    let Some(work_order_id) = load_task_membership(connection, task_id)? else {
        return Ok(None);
    };
    Ok(connection
        .query_row(
            "SELECT work_order_id FROM planning_work_orders WHERE work_order_id=?1 AND origin=?2",
            params![work_order_id, HANDED_WORK_ORIGIN],
            |row| row.get(0),
        )
        .optional()?)
}
