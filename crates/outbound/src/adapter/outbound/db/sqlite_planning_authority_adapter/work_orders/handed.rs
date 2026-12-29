//! Akra 가 맡긴 일의 조건과 정해진 끝이다 (plan 65 C5, #4450).
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use super::super::{SqlitePlanningAuthorityAdapter, open_authority_connection};
use super::{ensure_work_order_tables, load_task_membership};
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityDistributorQueueRecord;
use crate::application::port::outbound::planning_work_order_repository_port::validate_work_order_id;
use crate::domain::handed_work::{
    HANDED_WORK_ORIGIN, HandedWork, HandedWorkFailure, HandedWorkState, HandedWorkTerms,
};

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
    let transaction = connection.transaction()?;
    let Some(attempt_id) = handed_attempt(&transaction, task_id)? else {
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

/// 시도 하나는 한 번만 돈다. 시작한 뒤에는 slot 을 쥔 동안만 허가한다. 그래서 kernel 이 죽었다 살아나도 끝난 시도가
/// 다시 돌지 않는다.
pub(super) fn may_run(connection: &Connection, attempt_id: &str, task_id: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM planning_work_order_handed_work
                WHERE work_order_id=?1 AND json_extract(outcome,'$.state')='failed')
            AND (NOT EXISTS(SELECT 1 FROM planning_work_order_started_tasks
                    WHERE work_order_id=?1 AND task_id=?2)
                OR EXISTS(SELECT 1 FROM runtime_slot_leases
                    WHERE json_extract(content,'$.task_id')=?2))",
        params![attempt_id, task_id],
        |row| row.get(0),
    )?)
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
