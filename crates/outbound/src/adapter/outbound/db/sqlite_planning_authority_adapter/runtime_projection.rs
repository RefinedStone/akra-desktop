// 런타임 투영은 DB에 저장된 여러 행을 메모리 스냅샷으로 다시 조립하므로,
// 중복 제거와 정렬된 출력을 동시에 제공하는 BTree 계열 컬렉션을 사용한다.
use std::collections::{BTreeMap, BTreeSet};

// 이 모듈의 public helper들은 모두 outbound adapter 경계에서 실패할 수 있으므로
// `anyhow::Result`로 오류를 올리고, `Context`로 SQLite 단계 이름을 붙인다.
use anyhow::{Context, Result, anyhow};
// 클레임 만료와 큐 처리 시각은 DB 행에 문자열로 남기기 때문에,
// UTC 기준 RFC3339 타임스탬프를 만드는 `Utc`가 이 파일의 공통 시간 원천이다.
use chrono::{DateTime, Utc};
// `Connection`은 helper 함수들이 트랜잭션 밖 조회를 수행할 때 필요하고,
// `OptionalExtension`은 "행 없음"을 오류가 아닌 Option으로 바꿔 클레임 부재를 표현한다.
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::domain::planning::PlanningMutationRefusal;

// application port의 record/status/snapshot 타입을 그대로 반환해,
// SQLite 세부 구조가 application layer로 새지 않도록 어댑터 내부에서 매핑을 끝낸다.
use crate::application::port::outbound::parallel_mode_runtime_event_log_port::ParallelModeRuntimeEventLogRequest;
use crate::application::port::outbound::planning_authority_port::{
    PlanningAuthorityDistributorQueueRecord, PlanningAuthorityOfficialRefreshClaimStatus,
    PlanningAuthorityOfficialRefreshRecoveryStatus, PlanningAuthorityRuntimeEventRecord,
    PlanningAuthorityRuntimeProjectionSnapshot, PrValidationAuthorityAdminAction,
    PrValidationAuthorityAdminCommandOutcome, PrValidationAuthorityAdminCommandRejection,
    PrValidationAuthorityAdminCommandRequest, PrValidationAuthorityAdminCommandState,
    PrValidationAuthorityBoardSummary, PrValidationAuthorityPage,
    PrValidationAuthorityPagePosition, PrValidationAuthorityPageRequest,
    PrValidationAuthorityRecordSnapshot, PrValidationPollLeaseClaim,
    PrValidationPollLeaseClaimRequest, PrValidationPollLeaseRenewalRequest,
    PrValidationPollSettlement,
};
// parallel mode의 slot lease와 agent session은 domain 타입이므로,
// 여기서는 DB row를 도메인이 이해하는 스냅샷 값으로 복원하는 역할만 맡는다.
use crate::domain::handed_work::{HandedWorkFailure, HandedWorkState};
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeDispatchCommandSnapshot,
    ParallelModeDispatchCommandState, ParallelModePoolResetReport, ParallelModeRuntimeEventEntry,
    ParallelModeRuntimeEventSeverity, ParallelModeRuntimeEventsSnapshot,
    ParallelModeSlotLeaseSnapshot, ParallelModeTaskDispatchBlockSnapshot, PrValidationPhase,
    PrValidationPollErrorClass, PrValidationRecord, PrValidationRecordKey,
};

// metadata upsert helper는 store 모듈의 스키마 관리와 같은 규칙을 공유한다.
// 런타임 클레임도 권위 DB가 갱신되었다는 흔적을 남겨 다른 프로세스가 변화를 감지하게 한다.
use super::store::{upsert_authority_metadata, upsert_metadata};
// adapter 본체의 위치 해석/DB 열기 함수와 클레임 상수들을 가져온다.
// 이 파일은 `runtime_claims`, distributor queue, snapshot projection만 분리한 impl 조각이다.
use super::{
    ADMIN_AUTHORITY_MUTATION_CLAIM_KIND, ADMIN_AUTHORITY_MUTATION_SCOPE_KEY,
    ADMIN_TASK_MUTATION_CLAIM_KIND, CLAIM_STALE_AFTER_SECS, DISTRIBUTOR_QUEUE_CLAIM_KIND,
    OFFICIAL_REFRESH_CLAIM_KIND, OFFICIAL_REFRESH_SCOPE_KEY, SqlitePlanningAuthorityAdapter,
    open_authority_connection, read_metadata_i64, read_metadata_i64_connection,
};

const RUNTIME_EVENT_FEED_LIMIT: i64 = 8;
// Readers page at most 200 events (feed: 8), so 10_000 keeps 50 full pages of history.
const RETAINED_RUNTIME_EVENT_COUNT: i64 = 10_000;

pub(super) fn retire_task_runtime_projections(
    transaction: &Transaction<'_>,
    task_ids: &[String],
) -> Result<()> {
    let task_ids = task_ids
        .iter()
        .map(|task_id| task_id.trim())
        .filter(|task_id| !task_id.is_empty())
        .collect::<BTreeSet<_>>();
    if task_ids.is_empty() {
        return Ok(());
    }

    let snapshot = load_runtime_projection_snapshot(transaction)?;
    if let Some(lease) = snapshot
        .slot_leases
        .values()
        .find(|lease| task_ids.contains(lease.task_id.trim()))
    {
        anyhow::bail!(
            "planning task `{}` cannot be deleted while slot `{}` is {}",
            lease.task_id,
            lease.slot_id,
            lease.state.label()
        );
    }
    if let Some(record) = snapshot
        .distributor_queue_records
        .iter()
        .find(|record| task_ids.contains(record.task_id.trim()) && record.queue_state.is_active())
    {
        anyhow::bail!(
            "planning task `{}` cannot be deleted while distributor item `{}` is {}",
            record.task_id,
            record.queue_item_id,
            record.queue_state.label()
        );
    }
    if let Some(detail) = snapshot.session_details.iter().find(|detail| {
        task_ids.contains(detail.task_id.trim())
            && !matches!(
                detail.completion_state_label.trim(),
                "cleaned" | "failed" | "aborted"
            )
    }) {
        anyhow::bail!(
            "planning task `{}` cannot be deleted while session `{}` is {}",
            detail.task_id,
            detail.session_key,
            detail.completion_state_label
        );
    }
    if let Some(command) = snapshot
        .dispatch_commands
        .iter()
        .find(|command| !command.is_terminal())
    {
        // Dispatch commands select from the live queue when claimed. They do not
        // retain a stable task id, so any non-terminal command can still select
        // a task being deleted and must conservatively block the edit.
        anyhow::bail!(
            "planning tasks cannot be deleted while dispatch command `{}` is {}",
            command.command_id,
            command.state.label()
        );
    }

    for task_id in task_ids {
        let queue_item_ids = runtime_queue_item_ids_for_task(transaction, task_id)?;
        transaction
            .execute(
                "DELETE FROM runtime_session_details
                 WHERE json_extract(content, '$.task_id') = ?1",
                params![task_id],
            )
            .with_context(|| format!("failed to retire session details for `{task_id}`"))?;
        transaction
            .execute(
                "DELETE FROM runtime_task_dispatch_blocks WHERE task_id = ?1",
                params![task_id],
            )
            .with_context(|| format!("failed to retire dispatch block for `{task_id}`"))?;
        transaction
            .execute(
                "DELETE FROM runtime_distributor_queue
                 WHERE json_extract(content, '$.task_id') = ?1",
                params![task_id],
            )
            .with_context(|| format!("failed to retire distributor rows for `{task_id}`"))?;
        for queue_item_id in queue_item_ids {
            transaction
                .execute(
                    "DELETE FROM runtime_claims
                     WHERE claim_kind = ?1 AND scope_key = ?2",
                    params![DISTRIBUTOR_QUEUE_CLAIM_KIND, queue_item_id],
                )
                .with_context(|| format!("failed to retire distributor claim `{queue_item_id}`"))?;
        }
        transaction
            .execute(
                "INSERT INTO retired_planning_tasks (task_id, retired_at, reason)
                 VALUES (?1, ?2, 'admin authority deletion')
                 ON CONFLICT(task_id) DO UPDATE
                 SET retired_at = excluded.retired_at,
                     reason = excluded.reason",
                params![task_id, Utc::now().to_rfc3339()],
            )
            .with_context(|| format!("failed to retire planning task `{task_id}`"))?;
    }
    Ok(())
}

pub(super) fn ensure_task_not_retired(
    transaction: &Transaction<'_>,
    task_id: &str,
    projection_kind: &str,
) -> Result<()> {
    let retired = transaction
        .query_row(
            "SELECT 1 FROM retired_planning_tasks WHERE task_id = ?1",
            params![task_id.trim()],
            |_| Ok(()),
        )
        .optional()
        .with_context(|| format!("failed to inspect retired task `{task_id}`"))?
        .is_some();
    if retired {
        anyhow::bail!(
            "refusing to persist {projection_kind} for retired planning task `{}`",
            task_id.trim()
        );
    }
    clear_stale_runtime_claim(transaction, ADMIN_TASK_MUTATION_CLAIM_KIND, task_id.trim())?;
    let guarded = transaction
        .query_row(
            "SELECT owner_token FROM runtime_claims
             WHERE claim_kind = ?1 AND scope_key = ?2",
            params![ADMIN_TASK_MUTATION_CLAIM_KIND, task_id.trim()],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .with_context(|| format!("failed to inspect admin mutation guard for `{task_id}`"))?;
    if let Some(owner) = guarded {
        anyhow::bail!(
            "refusing to persist {projection_kind} for planning task `{}` while admin mutation guard `{owner}` is active",
            task_id.trim()
        );
    }
    ensure_no_admin_authority_mutation_guard(transaction, projection_kind, None)?;
    Ok(())
}

pub(super) fn ensure_no_admin_authority_mutation_guard(
    transaction: &Transaction<'_>,
    projection_kind: &str,
    permitted_owner_token: Option<&str>,
) -> Result<()> {
    clear_stale_runtime_claim(
        transaction,
        ADMIN_AUTHORITY_MUTATION_CLAIM_KIND,
        ADMIN_AUTHORITY_MUTATION_SCOPE_KEY,
    )?;
    let authority_mutation_owner = transaction
        .query_row(
            "SELECT owner_token FROM runtime_claims
             WHERE claim_kind = ?1 AND scope_key = ?2",
            params![
                ADMIN_AUTHORITY_MUTATION_CLAIM_KIND,
                ADMIN_AUTHORITY_MUTATION_SCOPE_KEY
            ],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .context("failed to inspect admin authority mutation guard")?;
    if let Some(owner) = authority_mutation_owner
        && permitted_owner_token != Some(owner.as_str())
    {
        return Err(PlanningMutationRefusal::locked(format!(
            "refusing to persist {projection_kind} while admin authority mutation guard `{owner}` is active"
        ))
        .into());
    }
    Ok(())
}

fn active_runtime_claim_for_kinds(
    transaction: &Transaction<'_>,
    claim_kinds: &[&str],
) -> Result<Option<(String, String, String)>> {
    let load_matching_claims =
        |transaction: &Transaction<'_>| -> Result<Vec<(String, String, String)>> {
            let mut statement = transaction
                .prepare(
                    "SELECT claim_kind, scope_key, owner_token
                 FROM runtime_claims
                 ORDER BY claim_kind, scope_key",
                )
                .context("failed to inspect runtime claims before admin authority mutation")?;
            let rows = statement
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .context("failed to iterate runtime claims before admin authority mutation")?;
            let mut claims = Vec::new();
            for row in rows {
                let claim = row.context("failed to decode runtime claim")?;
                if claim_kinds.contains(&claim.0.as_str()) {
                    claims.push(claim);
                }
            }
            Ok(claims)
        };

    for (claim_kind, scope_key, _) in load_matching_claims(transaction)? {
        clear_stale_runtime_claim(transaction, &claim_kind, &scope_key)?;
    }
    Ok(load_matching_claims(transaction)?.into_iter().next())
}

fn load_claimable_distributor_record(
    transaction: &Transaction<'_>,
    queue_item_id: &str,
) -> Result<Option<PlanningAuthorityDistributorQueueRecord>> {
    let payload = transaction
        .query_row(
            "SELECT content FROM runtime_distributor_queue WHERE queue_item_id = ?1",
            params![queue_item_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .with_context(|| format!("failed to load distributor item `{queue_item_id}` for claim"))?;
    let Some(payload) = payload else {
        return Ok(None);
    };
    let record = serde_json::from_str::<PlanningAuthorityDistributorQueueRecord>(&payload)
        .with_context(|| format!("failed to deserialize distributor item `{queue_item_id}`"))?;
    Ok(record.queue_state.is_active().then_some(record))
}

// 이 impl 블록은 `SqlitePlanningAuthorityAdapter`의 런타임 상태 책임을 담는다.
// 영구 planning authority 문서가 아니라, 여러 실행 주체가 동시에 움직일 때 필요한
// 순번, 임시 소유권, 큐 상태, agent session 투영을 SQLite에 기록하고 다시 읽는다.
impl SqlitePlanningAuthorityAdapter {
    pub(crate) fn acquire_admin_task_mutation_guard(
        workspace_dir: &str,
        task_ids: &[String],
        owner_token: &str,
    ) -> Result<()> {
        let task_ids = task_ids
            .iter()
            .map(|task_id| task_id.trim())
            .filter(|task_id| !task_id.is_empty())
            .collect::<BTreeSet<_>>();
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open admin task mutation guard transaction")?;
        ensure_no_admin_authority_mutation_guard(&transaction, "admin task mutation guard", None)?;
        let snapshot = load_runtime_projection_snapshot(&transaction)?;
        if let Some(lease) = snapshot
            .slot_leases
            .values()
            .find(|lease| task_ids.contains(lease.task_id.trim()))
        {
            return Err(PlanningMutationRefusal::locked(format!(
                "planning task `{}` cannot be edited while slot `{}` is {}",
                lease.task_id,
                lease.slot_id,
                lease.state.label()
            ))
            .into());
        }
        if let Some(record) = snapshot.distributor_queue_records.iter().find(|record| {
            task_ids.contains(record.task_id.trim()) && record.queue_state.is_active()
        }) {
            return Err(PlanningMutationRefusal::locked(format!(
                "planning task `{}` cannot be edited while distributor item `{}` is {}",
                record.task_id,
                record.queue_item_id,
                record.queue_state.label()
            ))
            .into());
        }
        if let Some(detail) = snapshot.session_details.iter().find(|detail| {
            task_ids.contains(detail.task_id.trim())
                && !matches!(
                    detail.completion_state_label.trim(),
                    "cleaned" | "failed" | "aborted"
                )
        }) {
            return Err(PlanningMutationRefusal::locked(format!(
                "planning task `{}` cannot be edited while session `{}` is {}",
                detail.task_id, detail.session_key, detail.completion_state_label
            ))
            .into());
        }
        if let Some((claim_kind, scope_key, claim_owner)) =
            active_runtime_claim_for_kinds(&transaction, &[OFFICIAL_REFRESH_CLAIM_KIND])?
        {
            return Err(PlanningMutationRefusal::locked(format!(
                "planning task edit is blocked while runtime claim {claim_kind}:{scope_key} is owned by `{claim_owner}`"
            ))
            .into());
        }
        for task_id in &task_ids {
            clear_stale_runtime_claim(&transaction, ADMIN_TASK_MUTATION_CLAIM_KIND, task_id)?;
            let inserted = transaction
                .execute(
                    "INSERT OR IGNORE INTO runtime_claims
                     (claim_kind, scope_key, owner_token, claim_value, claimed_at)
                     VALUES (?1, ?2, ?3, 'operator edit', ?4)",
                    params![
                        ADMIN_TASK_MUTATION_CLAIM_KIND,
                        task_id,
                        owner_token,
                        Utc::now().to_rfc3339()
                    ],
                )
                .with_context(|| format!("failed to guard admin edit for `{task_id}`"))?;
            if inserted == 0 {
                return Err(PlanningMutationRefusal::locked(format!(
                    "planning task `{task_id}` is already being edited"
                ))
                .into());
            }
        }
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        transaction
            .commit()
            .context("failed to commit admin task mutation guard")
    }

    pub(crate) fn release_admin_task_mutation_guard(
        workspace_dir: &str,
        task_ids: &[String],
        owner_token: &str,
    ) -> Result<()> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open admin task mutation guard release transaction")?;
        for task_id in task_ids
            .iter()
            .map(|task_id| task_id.trim())
            .filter(|task_id| !task_id.is_empty())
        {
            transaction
                .execute(
                    "DELETE FROM runtime_claims
                     WHERE claim_kind = ?1 AND scope_key = ?2 AND owner_token = ?3",
                    params![ADMIN_TASK_MUTATION_CLAIM_KIND, task_id, owner_token],
                )
                .with_context(|| format!("failed to release admin edit guard for `{task_id}`"))?;
        }
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        transaction
            .commit()
            .context("failed to commit admin task mutation guard release")
    }

    pub(crate) fn acquire_admin_authority_mutation_guard(
        workspace_dir: &str,
        owner_token: &str,
        action: &str,
    ) -> Result<()> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open admin authority mutation guard transaction")?;
        let snapshot = load_runtime_projection_snapshot(&transaction)?;
        if let Some(lease) = snapshot.slot_leases.values().next() {
            return Err(PlanningMutationRefusal::locked(format!(
                "{action} is blocked while parallel work is active: slot {} is {} for task {}",
                lease.slot_id,
                lease.state.label(),
                lease.task_id
            ))
            .into());
        }
        if let Some(record) = snapshot
            .distributor_queue_records
            .iter()
            .find(|record| record.queue_state.is_active())
        {
            return Err(PlanningMutationRefusal::locked(format!(
                "{action} is blocked while parallel work is active: distributor item {} is {} for task {}",
                record.queue_item_id,
                record.queue_state.label(),
                record.task_id
            ))
            .into());
        }
        if let Some(detail) = snapshot.session_details.iter().find(|detail| {
            !matches!(
                detail.completion_state_label.trim(),
                "cleaned" | "failed" | "aborted"
            )
        }) {
            return Err(PlanningMutationRefusal::locked(format!(
                "{action} is blocked while parallel work is active: session {} is {} for task {}",
                detail.session_key, detail.completion_state_label, detail.task_id
            ))
            .into());
        }
        if let Some(command) = snapshot
            .dispatch_commands
            .iter()
            .find(|command| !command.is_terminal())
        {
            return Err(PlanningMutationRefusal::locked(format!(
                "{action} is blocked while parallel work is active: dispatch command {} is {}",
                command.command_id,
                command.state.label()
            ))
            .into());
        }
        if let Some((claim_kind, scope_key, claim_owner)) = active_runtime_claim_for_kinds(
            &transaction,
            &[
                ADMIN_TASK_MUTATION_CLAIM_KIND,
                DISTRIBUTOR_QUEUE_CLAIM_KIND,
                OFFICIAL_REFRESH_SCOPE_KEY,
            ],
        )? {
            return Err(PlanningMutationRefusal::locked(format!(
                "{action} is blocked while runtime claim {claim_kind}:{scope_key} is owned by `{claim_owner}`"
            ))
            .into());
        }
        clear_stale_runtime_claim(
            &transaction,
            ADMIN_AUTHORITY_MUTATION_CLAIM_KIND,
            ADMIN_AUTHORITY_MUTATION_SCOPE_KEY,
        )?;
        let inserted = transaction
            .execute(
                "INSERT OR IGNORE INTO runtime_claims
                 (claim_kind, scope_key, owner_token, claim_value, claimed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    ADMIN_AUTHORITY_MUTATION_CLAIM_KIND,
                    ADMIN_AUTHORITY_MUTATION_SCOPE_KEY,
                    owner_token,
                    action,
                    Utc::now().to_rfc3339()
                ],
            )
            .context("failed to acquire admin authority mutation guard")?;
        if inserted == 0 {
            return Err(PlanningMutationRefusal::locked(
                "an admin authority mutation is already in progress",
            )
            .into());
        }
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        transaction
            .commit()
            .context("failed to commit admin authority mutation guard")
    }

    pub(crate) fn release_admin_authority_mutation_guard(
        workspace_dir: &str,
        owner_token: &str,
    ) -> Result<()> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open admin authority mutation guard release transaction")?;
        transaction
            .execute(
                "DELETE FROM runtime_claims
                 WHERE claim_kind = ?1 AND scope_key = ?2 AND owner_token = ?3",
                params![
                    ADMIN_AUTHORITY_MUTATION_CLAIM_KIND,
                    ADMIN_AUTHORITY_MUTATION_SCOPE_KEY,
                    owner_token
                ],
            )
            .context("failed to release admin authority mutation guard")?;
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        transaction
            .commit()
            .context("failed to commit admin authority mutation guard release")
    }

    // 공식 refresh는 여러 worker가 동시에 시작할 수 있으므로 먼저 단조 증가 순번을 예약한다.
    // `next_official_refresh_order`는 "발급할 번호"이고, 아래에서 발급 직후 +1로 저장해 다음 호출과 충돌하지 않게 한다.
    pub fn reserve_next_official_refresh_order(workspace_dir: &str) -> Result<u64> {
        // workspace 경로만 받은 application layer 요청을 실제 authority DB 위치로 변환한다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // 순번 예약은 read-modify-write라서 한 커넥션의 트랜잭션 안에서 처리해야 한다.
        let mut connection = open_authority_connection(&location)?;
        // 트랜잭션은 두 metadata 행 갱신을 한 단위로 묶는다.
        // 중간에 실패하면 순번만 증가하거나 갱신 시각만 바뀌는 반쪽 상태가 남지 않는다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open official refresh order transaction")?;
        // `last_claim_updated_at`은 클레임/큐 계열 런타임 상태가 바뀌었다는 저렴한 변경 신호이다.
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        // 새 DB에는 metadata가 없을 수 있으므로 1을 기본 순번으로 삼는다.
        // 반환값은 현재 호출자가 처리할 refresh 번호이고, 저장값은 다음 호출자를 위한 번호이다.
        let next_refresh_order =
            read_metadata_i64(&transaction, "next_official_refresh_order")?.unwrap_or(1);
        upsert_metadata(
            &transaction,
            "next_official_refresh_order",
            &(next_refresh_order + 1).to_string(),
        )?;
        // commit이 성공해야만 예약된 순번이 다른 프로세스에 보인다.
        transaction
            .commit()
            .context("failed to commit official refresh order transaction")?;
        // application layer는 이 순번을 다시 `acquire_official_refresh_claim`에 넘겨
        // 자기 차례가 되었는지 확인하고 실제 refresh 작업을 시작한다.
        Ok(next_refresh_order as u64)
    }

    // 예약된 refresh 순번이 실행 가능한 차례인지 확인하고, 가능하면 단일 owner 클레임을 잡는다.
    // 반환 status는 caller가 "이미 끝남/아직 기다림/내가 실행함"을 구분해 busy loop 없이 조율하게 해준다.
    pub fn acquire_official_refresh_claim(
        // workspace는 authority DB를 찾기 위한 application-level 식별자이다.
        workspace_dir: &str,
        // `reserve_next_official_refresh_order`에서 받은 번호이다.
        // 이 값이 `next_executable_refresh_order`와 같을 때만 실행권을 시도할 수 있다.
        refresh_order: u64,
        // 같은 프로세스/작업이 재진입했을 때 자기 클레임을 알아보기 위한 소유자 토큰이다.
        owner_token: &str,
    ) -> Result<PlanningAuthorityOfficialRefreshClaimStatus> {
        // 모든 판정은 동일한 authority DB에서 이루어져야 하므로 먼저 위치를 고정한다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // 클레임 확인, stale 정리, 삽입은 경합 구간이므로 한 트랜잭션에 넣는다.
        let mut connection = open_authority_connection(&location)?;
        // 트랜잭션 경계가 이 함수의 분산 락 단위이다.
        // commit하기 전까지 다른 실행자는 이 함수의 삽입/삭제 결과를 관찰하지 못한다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open official refresh claim transaction")?;
        // 시도 자체도 런타임 클레임 영역의 활동이므로 heartbeat metadata를 갱신한다.
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        // `next_executable_refresh_order`는 완료된 refresh 다음 번호를 가리킨다.
        // 기본값 1은 아직 어떤 공식 refresh도 완료되지 않았다는 뜻이다.
        let next_executable =
            read_metadata_i64(&transaction, "next_executable_refresh_order")?.unwrap_or(1);
        // 요청 순번이 실행 포인터보다 작으면 이미 누군가 완료 처리한 작업이다.
        // DB를 바꿀 필요가 없으므로 rollback으로 읽기 트랜잭션을 닫고 상태만 알려준다.
        if (refresh_order as i64) < next_executable {
            transaction
                .rollback()
                .context("failed to roll back completed official refresh claim transaction")?;
            return Ok(PlanningAuthorityOfficialRefreshClaimStatus::AlreadyCompleted);
        }
        // 요청 순번이 실행 포인터보다 크면 앞선 refresh가 아직 끝나지 않았다.
        // 순서를 강제하기 위해 현재 caller는 클레임을 만들지 않고 대기 상태를 받는다.
        if (refresh_order as i64) > next_executable {
            transaction
                .rollback()
                .context("failed to roll back waiting official refresh claim transaction")?;
            return Ok(PlanningAuthorityOfficialRefreshClaimStatus::Waiting);
        }

        ensure_no_admin_authority_mutation_guard(&transaction, "official refresh claim", None)?;
        if active_runtime_claim_for_kinds(&transaction, &[ADMIN_TASK_MUTATION_CLAIM_KIND])?
            .is_some()
        {
            transaction
                .rollback()
                .context("failed to roll back admin-contended official refresh claim")?;
            return Ok(PlanningAuthorityOfficialRefreshClaimStatus::Waiting);
        }

        // 실행 가능한 순번이라도 이전 owner가 죽고 클레임만 남았을 수 있다.
        // stale이면 제거한 뒤 metadata를 다시 만져 polling 쪽이 "상태 변화"를 볼 수 있게 한다.
        if clear_stale_runtime_claim(
            &transaction,
            OFFICIAL_REFRESH_CLAIM_KIND,
            OFFICIAL_REFRESH_SCOPE_KEY,
        )? {
            upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        }
        // 공식 refresh는 scope key가 하나뿐인 전역 클레임이다.
        // 이미 row가 있으면 owner_token만 비교해 재진입인지 경합인지 판단한다.
        let existing_owner = load_runtime_claim(
            &transaction,
            OFFICIAL_REFRESH_CLAIM_KIND,
            OFFICIAL_REFRESH_SCOPE_KEY,
        )?
        .map(|claim| claim.owner_token);
        // 같은 owner가 이미 잡은 클레임이면 멱등 성공으로 처리한다.
        // 이 덕분에 caller가 네트워크/프로세스 경계에서 같은 시도를 반복해도 중복 실행으로 번지지 않는다.
        if let Some(existing_owner) = existing_owner {
            if existing_owner == owner_token {
                transaction
                    .commit()
                    .context("failed to commit existing official refresh claim transaction")?;
                return Ok(PlanningAuthorityOfficialRefreshClaimStatus::Acquired);
            }
            // 다른 owner가 살아있는 클레임을 잡고 있으면 현재 caller는 순서를 양보한다.
            // rollback을 사용해 방금 갱신하려던 heartbeat도 남기지 않으므로 실제 소유권 상태를 흐리지 않는다.
            transaction
                .rollback()
                .context("failed to roll back contended official refresh claim transaction")?;
            return Ok(PlanningAuthorityOfficialRefreshClaimStatus::Waiting);
        }

        // 클레임이 없을 때만 새 row를 삽입한다.
        // `claim_value`에 refresh_order를 문자열로 저장해 release 단계에서 "내가 잡은 그 순번"만 지우게 한다.
        transaction
            .execute(
                "INSERT INTO runtime_claims (claim_kind, scope_key, owner_token, claim_value, claimed_at)
                 VALUES ('official-refresh', ?1, ?2, ?3, ?4)",
                params![
                    OFFICIAL_REFRESH_SCOPE_KEY,
                    owner_token,
                    refresh_order.to_string(),
                    // stale 판정은 `claimed_at`과 현재 UTC 시각의 차이로 계산된다.
                    Utc::now().to_rfc3339()
                ],
            )
            .context("failed to acquire official refresh claim")?;
        // 삽입 commit이 성공하면 caller는 official refresh 작업을 수행할 권한을 얻은 것이다.
        transaction
            .commit()
            .context("failed to commit official refresh claim transaction")?;
        Ok(PlanningAuthorityOfficialRefreshClaimStatus::Acquired)
    }

    pub(crate) fn renew_official_refresh_claim(
        workspace_dir: &str,
        refresh_order: u64,
        owner_token: &str,
    ) -> Result<bool> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open official refresh renewal transaction")?;
        let updated = transaction
            .execute(
                "UPDATE runtime_claims
                 SET claimed_at = ?1
                 WHERE claim_kind = ?2 AND scope_key = ?3
                   AND owner_token = ?4 AND claim_value = ?5",
                params![
                    Utc::now().to_rfc3339(),
                    OFFICIAL_REFRESH_CLAIM_KIND,
                    OFFICIAL_REFRESH_SCOPE_KEY,
                    owner_token,
                    refresh_order.to_string()
                ],
            )
            .context("failed to renew official refresh claim")?;
        if updated > 0 {
            upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        }
        transaction
            .commit()
            .context("failed to commit official refresh renewal")?;
        Ok(updated > 0)
    }

    // refresh worker가 작업을 끝낸 뒤 자기 클레임을 지우고 실행 포인터를 다음 순번으로 넘긴다.
    // 삭제 조건에 owner와 순번을 모두 넣어, 늦게 도착한 release가 남의 새 클레임을 지우지 못하게 막는다.
    pub(crate) fn release_official_refresh_claim(
        // 어떤 authority DB에서 release할지 결정하는 workspace 경로이다.
        workspace_dir: &str,
        // 완료 처리할 refresh 순번이다. 실행 포인터는 최소 이 값 다음으로만 이동한다.
        refresh_order: u64,
        // acquire 때 저장한 owner token이다. 다른 owner의 클레임은 이 함수가 건드리지 않는다.
        owner_token: &str,
    ) -> Result<()> {
        // release도 acquire와 같은 DB 위치 규칙을 사용해야 순번 포인터가 한곳에서 움직인다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // 클레임 삭제와 metadata 포인터 갱신을 원자적으로 묶기 위해 mutable connection을 연다.
        let mut connection = open_authority_connection(&location)?;
        // 이 트랜잭션이 성공해야 "클레임 해제"와 "다음 refresh 실행 허용"이 함께 보인다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open official refresh release transaction")?;
        // release는 대기 중인 worker에게 중요한 변화이므로 authority metadata를 갱신한다.
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        // row가 삭제되었다면 현재 caller가 실제 소유자였다는 뜻이다.
        // 삭제 수가 0이면 이미 stale 정리되었거나 다른 owner/순번이므로 포인터를 움직이면 안 된다.
        let deleted_rows = transaction
            .execute(
                "DELETE FROM runtime_claims
                 WHERE claim_kind = ?1 AND scope_key = ?2 AND owner_token = ?3 AND claim_value = ?4",
                params![
                    OFFICIAL_REFRESH_CLAIM_KIND,
                    OFFICIAL_REFRESH_SCOPE_KEY,
                    owner_token,
                    refresh_order.to_string()
                ],
            )
            .context("failed to release official refresh claim")?;
        // 실제로 삭제한 owner만 실행 포인터를 전진시킨다.
        // 이 조건이 없으면 실패한 release 재시도가 앞선 refresh를 건너뛰는 버그가 된다.
        if deleted_rows > 0 {
            // 이미 더 큰 순번까지 완료 처리된 경우에는 과거 release가 포인터를 되돌리지 않도록 현재값을 먼저 읽는다.
            let next_executable =
                read_metadata_i64(&transaction, "next_executable_refresh_order")?.unwrap_or(1);
            // 현재 포인터가 이 refresh 이하일 때만 다음 순번으로 올린다.
            // 큰 값이면 다른 경로가 이미 더 앞까지 진행한 상태라 그대로 둔다.
            if next_executable <= refresh_order as i64 {
                upsert_metadata(
                    &transaction,
                    "next_executable_refresh_order",
                    &(refresh_order + 1).to_string(),
                )?;
            }
        }
        // commit 후에야 다음 순번 worker가 acquire에서 `Acquired`를 받을 수 있다.
        transaction
            .commit()
            .context("failed to commit official refresh release transaction")?;
        Ok(())
    }

    // Abort an unfinished refresh without consuming its order. Matching both owner and order makes
    // cancellation safe when a stale worker returns after another owner has acquired the same head.
    pub(crate) fn cancel_official_refresh_claim(
        workspace_dir: &str,
        refresh_order: u64,
        owner_token: &str,
    ) -> Result<()> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open official refresh cancellation transaction")?;
        let deleted_rows = transaction
            .execute(
                "DELETE FROM runtime_claims
                 WHERE claim_kind = ?1 AND scope_key = ?2 AND owner_token = ?3 AND claim_value = ?4",
                params![
                    OFFICIAL_REFRESH_CLAIM_KIND,
                    OFFICIAL_REFRESH_SCOPE_KEY,
                    owner_token,
                    refresh_order.to_string()
                ],
            )
            .context("failed to cancel official refresh claim")?;
        if deleted_rows > 0 {
            upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        }
        transaction
            .commit()
            .context("failed to commit official refresh cancellation transaction")?;
        Ok(())
    }

    // abandoned official refresh order를 회수해 뒤 refresh가 영구 대기하지 않게 한다.
    pub(crate) fn abandon_next_official_refresh_order(
        workspace_dir: &str,
        reason: &str,
    ) -> Result<PlanningAuthorityOfficialRefreshRecoveryStatus> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open official refresh recovery transaction")?;
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;

        let next_executable =
            read_metadata_i64(&transaction, "next_executable_refresh_order")?.unwrap_or(1);
        let next_official =
            read_metadata_i64(&transaction, "next_official_refresh_order")?.unwrap_or(1);
        if next_executable >= next_official {
            transaction
                .rollback()
                .context("failed to roll back idle official refresh recovery")?;
            return Ok(PlanningAuthorityOfficialRefreshRecoveryStatus::NoPendingOrder);
        }

        let stale_claim_cleared = clear_stale_runtime_claim(
            &transaction,
            OFFICIAL_REFRESH_CLAIM_KIND,
            OFFICIAL_REFRESH_SCOPE_KEY,
        )?;
        if !stale_claim_cleared
            && load_runtime_claim(
                &transaction,
                OFFICIAL_REFRESH_CLAIM_KIND,
                OFFICIAL_REFRESH_SCOPE_KEY,
            )?
            .is_some()
        {
            transaction
                .rollback()
                .context("failed to roll back active official refresh recovery")?;
            return Ok(PlanningAuthorityOfficialRefreshRecoveryStatus::WaitingForActiveClaim);
        }

        let refresh_order = next_executable as u64;
        upsert_metadata(
            &transaction,
            "next_executable_refresh_order",
            &(refresh_order + 1).to_string(),
        )?;
        append_runtime_event(
            &transaction,
            "official_refresh_abandoned",
            "official_refresh",
            &refresh_order.to_string(),
            &format!("official refresh order {refresh_order} abandoned during recovery: {reason}"),
            &serde_json::json!({
                "refresh_order": refresh_order,
                "reason": reason,
            })
            .to_string(),
        )?;
        transaction
            .commit()
            .context("failed to commit official refresh recovery transaction")?;
        Ok(PlanningAuthorityOfficialRefreshRecoveryStatus::Recovered { refresh_order })
    }

    // distributor queue의 특정 item을 처리할 권한을 시도한다.
    // 공식 refresh처럼 전역 순번을 따르지 않고, queue_item_id 하나가 하나의 scope key가 되어 병렬 처리를 허용한다.
    pub(crate) fn try_acquire_distributor_queue_claim(
        // queue 상태를 담은 authority DB를 workspace 기준으로 찾는다.
        workspace_dir: &str,
        // 처리할 distributor queue row의 식별자이다.
        // 같은 id에 대해서만 서로 경합하고, 다른 id들은 독립적으로 클레임될 수 있다.
        queue_item_id: &str,
        // 현재 worker를 나타내는 토큰이다. release 때 같은 토큰이어야 row를 지울 수 있다.
        owner_token: &str,
    ) -> Result<bool> {
        // 모든 queue claim은 해당 workspace의 authority DB 안에서만 의미가 있다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // stale 정리와 새 클레임 삽입을 한 경합 구간으로 묶기 위해 트랜잭션을 연다.
        let mut connection = open_authority_connection(&location)?;
        // 이 트랜잭션 안에서만 "기존 클레임이 사라졌으니 내가 삽입한다"는 판단이 안전한다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open distributor queue claim transaction")?;
        let Some(record) = load_claimable_distributor_record(&transaction, queue_item_id)? else {
            transaction
                .execute(
                    "DELETE FROM runtime_claims WHERE claim_kind = ?1 AND scope_key = ?2",
                    params![DISTRIBUTOR_QUEUE_CLAIM_KIND, queue_item_id],
                )
                .context("failed to clear orphan distributor queue claim")?;
            transaction
                .commit()
                .context("failed to commit rejected distributor queue claim")?;
            return Ok(false);
        };
        ensure_task_not_retired(&transaction, &record.task_id, "distributor queue claim")?;
        // queue claim 시도도 runtime projection의 관찰 가능한 변화이므로 metadata heartbeat를 갱신한다.
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        // 이전 worker가 죽어 같은 queue item의 클레임이 오래 남았으면 먼저 삭제한다.
        // 삭제가 있었다면 곧바로 재시도할 수 있는 상태 변화이므로 metadata를 한 번 더 갱신한다.
        if clear_stale_runtime_claim(&transaction, DISTRIBUTOR_QUEUE_CLAIM_KIND, queue_item_id)? {
            upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        }
        // `INSERT OR IGNORE`는 runtime_claims의 고유키를 경합 제어로 사용한다.
        // 이미 같은 queue item 클레임이 있으면 0행 삽입이 되어 false를 반환하고, 새로 잡으면 true가 된다.
        let inserted_rows = transaction
            .execute(
                "INSERT OR IGNORE INTO runtime_claims
                 (claim_kind, scope_key, owner_token, claim_value, claimed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    DISTRIBUTOR_QUEUE_CLAIM_KIND,
                    queue_item_id,
                    owner_token,
                    // queue claim에서는 scope와 값이 모두 queue item id이다.
                    // scope는 중복 소유권 방지에 쓰이고, value는 snapshot/debug 출력에서 어떤 item인지 보여준다.
                    queue_item_id,
                    // stale claim 청소는 이 시각과 현재 UTC 시각의 차이를 기준으로 한다.
                    Utc::now().to_rfc3339()
                ],
            )
            .context("failed to acquire distributor queue claim")?;
        // commit 전까지는 다른 worker가 방금 잡은 queue item을 볼 수 없다.
        transaction
            .commit()
            .context("failed to commit distributor queue claim transaction")?;
        // bool 반환은 caller가 "내가 처리해야 함"과 "다른 worker가 이미 처리 중"을 즉시 구분하게 한다.
        Ok(inserted_rows > 0)
    }

    // 현재 owner가 계속 처리 중임을 표시하도록 queue claim의 stale 기준 시각을 갱신한다.
    // kind/scope/owner를 모두 WHERE 조건에 둔 단일 UPDATE 결과가 곧 소유권 유지 여부이다.
    pub(crate) fn renew_distributor_queue_claim(
        // claim row가 저장된 authority DB를 찾기 위한 workspace 경로이다.
        workspace_dir: &str,
        // 갱신할 queue item scope이다.
        queue_item_id: &str,
        // acquire 때 저장한 owner token이다.
        owner_token: &str,
    ) -> Result<bool> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open distributor queue claim renewal transaction")?;
        let Some(record) = load_claimable_distributor_record(&transaction, queue_item_id)? else {
            transaction
                .execute(
                    "DELETE FROM runtime_claims WHERE claim_kind = ?1 AND scope_key = ?2",
                    params![DISTRIBUTOR_QUEUE_CLAIM_KIND, queue_item_id],
                )
                .context("failed to clear orphan distributor queue claim during renewal")?;
            transaction
                .commit()
                .context("failed to commit rejected distributor queue claim renewal")?;
            return Ok(false);
        };
        ensure_task_not_retired(
            &transaction,
            &record.task_id,
            "distributor queue claim renewal",
        )?;
        let renewed_rows = transaction
            .execute(
                "UPDATE runtime_claims
                 SET claimed_at = ?4
                 WHERE claim_kind = ?1 AND scope_key = ?2 AND owner_token = ?3",
                params![
                    DISTRIBUTOR_QUEUE_CLAIM_KIND,
                    queue_item_id,
                    owner_token,
                    Utc::now().to_rfc3339()
                ],
            )
            .context("failed to renew distributor queue claim")?;
        if renewed_rows > 0 {
            upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        }
        transaction
            .commit()
            .context("failed to commit distributor queue claim renewal transaction")?;
        Ok(renewed_rows > 0)
    }

    // queue item 처리가 끝났거나 포기할 때 현재 owner의 클레임만 해제한다.
    // owner_token 조건을 둬서 늦은 release가 다른 worker가 새로 잡은 같은 item을 지우지 못하게 한다.
    pub(crate) fn release_distributor_queue_claim(
        // claim row가 저장된 authority DB를 찾기 위한 workspace 경로이다.
        workspace_dir: &str,
        // 해제할 queue item scope이다.
        queue_item_id: &str,
        // acquire 때 저장한 소유자 토큰이다. 일치하지 않으면 삭제 조건에 걸리지 않는다.
        owner_token: &str,
    ) -> Result<()> {
        // release는 acquire와 같은 위치 해석을 사용해야 같은 runtime_claims 테이블을 수정한다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // 삭제와 heartbeat 갱신을 하나의 DB 작업 단위로 묶는다.
        let mut connection = open_authority_connection(&location)?;
        // 트랜잭션이 성공해야 대기 worker가 "클레임이 풀렸다"는 상태를 일관되게 관찰한다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open distributor queue release transaction")?;
        // 삭제 결과가 0행이어도 release 시도 자체는 상태 확인자가 다시 볼 수 있는 시점이다.
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        // kind, scope, owner를 모두 맞춰 지운다.
        // 공식 refresh와 달리 별도 순번 포인터가 없으므로 삭제만으로 queue item 소유권이 풀린다.
        transaction
            .execute(
                "DELETE FROM runtime_claims
                 WHERE claim_kind = ?1 AND scope_key = ?2 AND owner_token = ?3",
                params![DISTRIBUTOR_QUEUE_CLAIM_KIND, queue_item_id, owner_token],
            )
            .context("failed to release distributor queue claim")?;
        // commit 후 다음 worker의 `INSERT OR IGNORE`가 같은 item을 다시 잡을 수 있다.
        transaction
            .commit()
            .context("failed to commit distributor queue release transaction")?;
        Ok(())
    }

    pub(crate) fn enqueue_runtime_dispatch_command(
        workspace_dir: &str,
        command: &ParallelModeDispatchCommandSnapshot,
    ) -> Result<bool> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let payload_json = serde_json::to_string(command)
            .context("failed to serialize runtime dispatch command")?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime dispatch command enqueue transaction")?;
        if !command.is_terminal() {
            ensure_no_admin_authority_mutation_guard(
                &transaction,
                "dispatch command enqueue",
                None,
            )?;
        }
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        let mut changed_rows = transaction
            .execute(
                "INSERT OR IGNORE INTO runtime_dispatch_commands
                 (command_id, command_kind, trigger, command_state, queue_head_signature,
                  epoch_id, created_at, updated_at, owner_token, content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    &command.command_id,
                    command.kind.label(),
                    command.trigger.label(),
                    command.state.label(),
                    command.queue_head_signature.as_deref(),
                    command.epoch_id.map(|value| value as i64),
                    &command.created_at,
                    &command.updated_at,
                    command.owner_token.as_deref(),
                    &payload_json
                ],
            )
            .with_context(|| {
                format!(
                    "failed to enqueue runtime dispatch command `{}`",
                    command.command_id
                )
            })?;
        if changed_rows == 0 {
            let existing_payload = transaction
                .query_row(
                    "SELECT content
                     FROM runtime_dispatch_commands
                     WHERE command_id = ?1",
                    params![&command.command_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()
                .with_context(|| {
                    format!(
                        "failed to load existing runtime dispatch command `{}` for duplicate enqueue",
                        command.command_id
                    )
                })?;
            if let Some(existing_payload) = existing_payload {
                let existing_command =
                    serde_json::from_str::<ParallelModeDispatchCommandSnapshot>(&existing_payload)
                        .with_context(|| {
                            format!(
                                "failed to deserialize existing runtime dispatch command `{}` for duplicate enqueue",
                                command.command_id
                            )
                        })?;
                if existing_command.state == ParallelModeDispatchCommandState::Pending
                    && existing_command.epoch_id != command.epoch_id
                {
                    changed_rows = transaction
                        .execute(
                            "UPDATE runtime_dispatch_commands
                             SET command_kind = ?1,
                                 trigger = ?2,
                                 command_state = ?3,
                                 queue_head_signature = ?4,
                                 epoch_id = ?5,
                                 created_at = ?6,
                                 updated_at = ?7,
                                 owner_token = NULL,
                                 content = ?8
                             WHERE command_id = ?9
                               AND command_state = ?10",
                            params![
                                command.kind.label(),
                                command.trigger.label(),
                                command.state.label(),
                                command.queue_head_signature.as_deref(),
                                command.epoch_id.map(|value| value as i64),
                                &command.created_at,
                                &command.updated_at,
                                &payload_json,
                                &command.command_id,
                                ParallelModeDispatchCommandState::Pending.label(),
                            ],
                        )
                        .with_context(|| {
                            format!(
                                "failed to replace stale-epoch runtime dispatch command `{}`",
                                command.command_id
                            )
                        })?;
                }
            }
        }
        if changed_rows == 0 {
            changed_rows = transaction
                .execute(
                    "UPDATE runtime_dispatch_commands
                     SET command_kind = ?1,
                         trigger = ?2,
                         command_state = ?3,
                         queue_head_signature = ?4,
                         epoch_id = ?5,
                         updated_at = ?6,
                         owner_token = NULL,
                         content = ?7
                     WHERE command_id = ?8
                       AND command_state IN (?9, ?10, ?11)",
                    params![
                        command.kind.label(),
                        command.trigger.label(),
                        command.state.label(),
                        command.queue_head_signature.as_deref(),
                        command.epoch_id.map(|value| value as i64),
                        &command.updated_at,
                        &payload_json,
                        &command.command_id,
                        ParallelModeDispatchCommandState::Completed.label(),
                        ParallelModeDispatchCommandState::Blocked.label(),
                        ParallelModeDispatchCommandState::Canceled.label()
                    ],
                )
                .with_context(|| {
                    format!(
                        "failed to revive terminal runtime dispatch command `{}`",
                        command.command_id
                    )
                })?;
        }
        if changed_rows == 0 && !command.is_terminal() {
            // A wake that lands while the command runs must survive: its outcome write re-queues it.
            transaction
                .execute(
                    "UPDATE runtime_dispatch_commands
                     SET rerun_requested = 1
                     WHERE command_id = ?1 AND command_state = ?2",
                    params![
                        &command.command_id,
                        ParallelModeDispatchCommandState::Running.label()
                    ],
                )
                .with_context(|| {
                    format!(
                        "failed to request rerun of running runtime dispatch command `{}`",
                        command.command_id
                    )
                })?;
        }
        if changed_rows > 0 {
            append_runtime_event(
                &transaction,
                "dispatch_command_enqueued",
                "dispatch_command",
                &command.command_id,
                &format!(
                    "runtime dispatch command enqueued / trigger: {}",
                    command.trigger.label()
                ),
                &serde_json::to_string(command)
                    .context("failed to serialize dispatch command event payload")?,
            )?;
        }
        transaction
            .commit()
            .context("failed to commit runtime dispatch command enqueue transaction")?;
        Ok(changed_rows > 0)
    }

    pub(crate) fn try_claim_next_runtime_dispatch_command(
        workspace_dir: &str,
        owner_token: &str,
    ) -> Result<Option<ParallelModeDispatchCommandSnapshot>> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime dispatch command claim transaction")?;
        ensure_no_admin_authority_mutation_guard(&transaction, "dispatch command claim", None)?;
        upsert_authority_metadata(&transaction, &location, "last_claim_updated_at")?;
        let pending_row = transaction
            .query_row(
                "SELECT command_id, content
                 FROM runtime_dispatch_commands
                 WHERE command_state = ?1
                 ORDER BY created_at ASC, command_id ASC
                 LIMIT 1",
                params![ParallelModeDispatchCommandState::Pending.label()],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .context("failed to read pending runtime dispatch command")?;
        let (command_id, content, expected_state, claim_event_kind, claim_event_summary) =
            if let Some((command_id, content)) = pending_row {
                (
                    command_id,
                    content,
                    ParallelModeDispatchCommandState::Pending,
                    "dispatch_command_claimed",
                    "runtime dispatch command claimed",
                )
            } else {
                let running_row = transaction
                    .query_row(
                        "SELECT command_id, content
                         FROM runtime_dispatch_commands
                         WHERE command_state = ?1
                         ORDER BY updated_at ASC, command_id ASC
                         LIMIT 1",
                        params![ParallelModeDispatchCommandState::Running.label()],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                    )
                    .optional()
                    .context("failed to read running runtime dispatch command")?;
                let Some((command_id, content)) = running_row else {
                    transaction
                        .commit()
                        .context("failed to commit empty dispatch command claim transaction")?;
                    return Ok(None);
                };
                let command = serde_json::from_str::<ParallelModeDispatchCommandSnapshot>(&content)
                    .with_context(|| {
                        format!("failed to deserialize runtime dispatch command `{command_id}`")
                    })?;
                if !dispatch_command_is_stale(&command.updated_at) {
                    transaction
                        .commit()
                        .context("failed to commit non-stale dispatch command claim transaction")?;
                    return Ok(None);
                }
                (
                    command_id,
                    content,
                    ParallelModeDispatchCommandState::Running,
                    "dispatch_command_reclaimed",
                    "stale runtime dispatch command reclaimed",
                )
            };
        let mut command = serde_json::from_str::<ParallelModeDispatchCommandSnapshot>(&content)
            .with_context(|| {
                format!("failed to deserialize runtime dispatch command `{command_id}`")
            })?;
        command.mark_running(owner_token, Utc::now().to_rfc3339());
        let payload_json = serde_json::to_string(&command)
            .context("failed to serialize claimed runtime dispatch command")?;
        let claimed_rows = transaction
            .execute(
                "UPDATE runtime_dispatch_commands
                 SET command_state = ?1,
                     updated_at = ?2,
                     owner_token = ?3,
                     content = ?4
                 WHERE command_id = ?5 AND command_state = ?6",
                params![
                    command.state.label(),
                    &command.updated_at,
                    command.owner_token.as_deref(),
                    payload_json,
                    &command.command_id,
                    expected_state.label()
                ],
            )
            .with_context(|| {
                format!(
                    "failed to claim runtime dispatch command `{}`",
                    command.command_id
                )
            })?;
        if claimed_rows == 0 {
            transaction
                .commit()
                .context("failed to commit lost dispatch command claim transaction")?;
            return Ok(None);
        }
        append_runtime_event(
            &transaction,
            claim_event_kind,
            "dispatch_command",
            &command.command_id,
            &format!(
                "{claim_event_summary} / trigger: {}",
                command.trigger.label()
            ),
            &serde_json::to_string(&command)
                .context("failed to serialize claimed dispatch command event payload")?,
        )?;
        transaction
            .commit()
            .context("failed to commit runtime dispatch command claim transaction")?;
        Ok(Some(command))
    }

    pub(crate) fn update_runtime_dispatch_command(
        workspace_dir: &str,
        command: &ParallelModeDispatchCommandSnapshot,
    ) -> Result<()> {
        Self::store_runtime_dispatch_command(workspace_dir, command, None)
    }

    // Stores a dispatch outcome only while `expected_owner_token` still runs the command.
    // A rerun requested during the run turns the outcome back into Pending.
    pub(crate) fn finish_runtime_dispatch_command(
        workspace_dir: &str,
        command: &ParallelModeDispatchCommandSnapshot,
        expected_owner_token: &str,
    ) -> Result<()> {
        Self::store_runtime_dispatch_command(workspace_dir, command, Some(expected_owner_token))
    }

    fn store_runtime_dispatch_command(
        workspace_dir: &str,
        command: &ParallelModeDispatchCommandSnapshot,
        expected_owner_token: Option<&str>,
    ) -> Result<()> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime dispatch command update transaction")?;
        if !command.is_terminal() {
            ensure_no_admin_authority_mutation_guard(
                &transaction,
                "dispatch command update",
                None,
            )?;
        }
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        let mut command = command.clone();
        if let Some(expected_owner_token) = expected_owner_token {
            let rerun_requested = transaction
                .query_row(
                    "SELECT rerun_requested
                     FROM runtime_dispatch_commands
                     WHERE command_id = ?1 AND command_state = ?2 AND owner_token = ?3",
                    params![
                        &command.command_id,
                        ParallelModeDispatchCommandState::Running.label(),
                        expected_owner_token
                    ],
                    |row| row.get::<_, bool>(0),
                )
                .optional()
                .with_context(|| {
                    format!(
                        "failed to read runtime dispatch command `{}` owner",
                        command.command_id
                    )
                })?
                .ok_or_else(|| {
                    anyhow!(
                        "runtime dispatch command `{}` is no longer running for owner `{expected_owner_token}`; outcome discarded",
                        command.command_id
                    )
                })?;
            if rerun_requested {
                command.state = ParallelModeDispatchCommandState::Pending;
                command.owner_token = None;
            }
        }
        let payload_json = serde_json::to_string(&command)
            .context("failed to serialize runtime dispatch command update")?;
        transaction
            .execute(
                "UPDATE runtime_dispatch_commands
                 SET command_kind = ?1,
                     trigger = ?2,
                     command_state = ?3,
                     queue_head_signature = ?4,
                     epoch_id = ?5,
                     updated_at = ?6,
                     owner_token = ?7,
                     content = ?8,
                     rerun_requested = 0
                 WHERE command_id = ?9
                   AND (?10 IS NULL OR owner_token = ?10)",
                params![
                    command.kind.label(),
                    command.trigger.label(),
                    command.state.label(),
                    command.queue_head_signature.as_deref(),
                    command.epoch_id.map(|value| value as i64),
                    &command.updated_at,
                    command.owner_token.as_deref(),
                    payload_json,
                    &command.command_id,
                    expected_owner_token
                ],
            )
            .with_context(|| {
                format!(
                    "failed to update runtime dispatch command `{}`",
                    command.command_id
                )
            })?;
        append_runtime_event(
            &transaction,
            "dispatch_command_updated",
            "dispatch_command",
            &command.command_id,
            &format!(
                "runtime dispatch command stored / state: {}",
                command.state.label()
            ),
            &serde_json::to_string(&command)
                .context("failed to serialize dispatch command update event payload")?,
        )?;
        transaction
            .commit()
            .context("failed to commit runtime dispatch command update transaction")?;
        Ok(())
    }

    pub(crate) fn cancel_runtime_dispatch_commands(
        workspace_dir: &str,
        reason: &str,
    ) -> Result<usize> {
        let mut snapshot = Self::load_runtime_projections(workspace_dir)?;
        let mut canceled = 0;
        for command in &mut snapshot.dispatch_commands {
            if command.is_terminal() {
                continue;
            }
            command.mark_canceled(reason, Utc::now().to_rfc3339());
            Self::update_runtime_dispatch_command(workspace_dir, command)?;
            canceled += 1;
        }
        Ok(canceled)
    }

    // runtime projection 전체를 application port snapshot으로 읽는 얇은 진입점이다.
    // DB row를 도메인/application 타입으로 조립하는 실제 작업은 아래 free function에 위임한다.
    pub fn load_runtime_projections(
        // 읽을 authority DB를 고르는 workspace 경로이다.
        workspace_dir: &str,
    ) -> Result<PlanningAuthorityRuntimeProjectionSnapshot> {
        // adapter 경계에서는 workspace만 알고 있으므로 먼저 DB 위치로 변환한다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // snapshot 로드는 읽기 전용이므로 트랜잭션 없이 열린 connection을 helper에 전달한다.
        let connection = open_authority_connection(&location)?;
        load_runtime_projection_snapshot(&connection)
    }

    // runtime_events audit feed를 bounded read model로 읽는다.
    // current projection snapshot과 달리 이 경로는 시간순 변경 이력을 보여 주기 때문에 request limit/filter를 받는다.
    pub(crate) fn load_runtime_event_log(
        // 읽을 authority DB를 고르는 workspace 경로이다.
        workspace_dir: &str,
        // UI나 진단 경로가 요청한 limit/projection filter이다.
        request: ParallelModeRuntimeEventLogRequest,
    ) -> Result<ParallelModeRuntimeEventsSnapshot> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        let transaction = connection
            .unchecked_transaction()
            .context("failed to open runtime event read snapshot")?;
        let snapshot = load_runtime_event_log_snapshot(&transaction, &request)?;
        transaction
            .commit()
            .context("failed to close runtime event read snapshot")?;
        Ok(snapshot)
    }

    pub fn load_runtime_pr_validation_records(
        workspace_dir: &str,
    ) -> Result<Vec<PrValidationRecord>> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        let mut statement = connection
            .prepare("SELECT content FROM runtime_pr_validation_records ORDER BY record_key")
            .context("failed to prepare runtime PR validation polling lookup")?;
        let contents = statement
            .query_map([], |row| row.get::<_, String>(0))
            .context("failed to query runtime PR validation polling records")?;
        contents
            .map(|content| {
                serde_json::from_str::<PrValidationRecord>(&content?)
                    .context("failed to deserialize runtime PR validation polling record")
            })
            .collect()
    }

    pub(crate) fn load_runtime_pr_validation_page(
        workspace_dir: &str,
        request: &PrValidationAuthorityPageRequest,
    ) -> Result<PrValidationAuthorityPage> {
        if request.limit == 0 || request.limit > 50 {
            anyhow::bail!("PR validation board limit must be between 1 and 50");
        }
        DateTime::parse_from_rfc3339(&request.terminal_since)
            .context("PR validation terminal cutoff must be RFC3339")?;
        if let Some(after) = request.after.as_ref() {
            if after.terminal_rank > 1 || after.record_key.trim().is_empty() {
                anyhow::bail!("PR validation board cursor position is invalid");
            }
            DateTime::parse_from_rfc3339(&after.updated_at)
                .context("PR validation board cursor timestamp must be RFC3339")?;
        }

        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        let transaction = connection
            .unchecked_transaction()
            .context("failed to open PR validation board read snapshot")?;
        let revision = read_runtime_pr_validation_revision(&transaction)?;
        let cursor_reset_required = request
            .expected_revision
            .is_some_and(|expected| expected != revision);
        let after = (!cursor_reset_required)
            .then_some(request.after.as_ref())
            .flatten();

        let summary = transaction
            .query_row(
                "SELECT
                    SUM(CASE WHEN validation_phase NOT IN ('Settled', 'Blocked', 'Failed') THEN 1 ELSE 0 END),
                    SUM(CASE WHEN integration_evidence_sha IS NOT NULL THEN 1 ELSE 0 END),
                    SUM(CASE WHEN validation_phase = 'PostMergeObservation' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN validation_phase IN ('RemediationQueued', 'RemediationRunning') THEN 1 ELSE 0 END),
                    SUM(CASE WHEN validation_phase = 'RemediationQueued' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN validation_phase = 'Settled' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN validation_phase = 'Blocked' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN validation_phase = 'Failed' THEN 1 ELSE 0 END),
                    SUM(CASE
                        WHEN validation_phase IN (
                                 'Registered', 'PreMergeObservation', 'PostMergeObservation'
                             )
                         AND operator_paused = 0
                         AND COALESCE(last_polled_at, updated_at) < ?2
                         AND (last_error_class IS NOT NULL
                              OR next_poll_at IS NULL OR next_poll_at <= ?2)
                        THEN 1 ELSE 0 END)
                 FROM runtime_pr_validation_records
                 WHERE validation_phase NOT IN ('Settled', 'Blocked', 'Failed')
                    OR updated_at >= ?1",
                params![request.terminal_since, request.stale_before],
                |row| {
                    Ok(PrValidationAuthorityBoardSummary {
                        active: sqlite_count(row.get::<_, Option<i64>>(0)?)?,
                        integrated: sqlite_count(row.get::<_, Option<i64>>(1)?)?,
                        verifying: sqlite_count(row.get::<_, Option<i64>>(2)?)?,
                        remediation: sqlite_count(row.get::<_, Option<i64>>(3)?)?,
                        remediation_queued: sqlite_count(row.get::<_, Option<i64>>(4)?)?,
                        verified: sqlite_count(row.get::<_, Option<i64>>(5)?)?,
                        blocked: sqlite_count(row.get::<_, Option<i64>>(6)?)?,
                        failed: sqlite_count(row.get::<_, Option<i64>>(7)?)?,
                        stale: sqlite_count(row.get::<_, Option<i64>>(8)?)?,
                    })
                },
            )
            .context("failed to summarize PR validation board")?;

        let after_rank = after.map(|position| i64::from(position.terminal_rank));
        let after_updated_at = after.map(|position| position.updated_at.as_str());
        let after_record_key = after.map(|position| position.record_key.as_str());
        let query_limit = i64::try_from(request.limit + 1).unwrap_or(51);
        let mut statement = transaction
            .prepare(
                "WITH ranked AS (
                    SELECT record_key, updated_at, content, last_polled_at, next_poll_at,
                           poll_attempt, consecutive_error_count, last_error_class,
                           rate_limit_remaining, rate_limit_reset_at,
                           CASE WHEN validation_phase IN ('Settled', 'Blocked', 'Failed')
                                THEN 1 ELSE 0 END AS terminal_rank,
                           operator_paused, operator_acknowledged_at,
                           last_operator_command_id
                    FROM runtime_pr_validation_records
                    WHERE validation_phase NOT IN ('Settled', 'Blocked', 'Failed')
                       OR updated_at >= ?1
                 )
                 SELECT record_key, updated_at, content, last_polled_at, next_poll_at,
                        poll_attempt, consecutive_error_count, last_error_class,
                        rate_limit_remaining, rate_limit_reset_at, terminal_rank,
                        operator_paused, operator_acknowledged_at,
                        last_operator_command_id
                 FROM ranked
                 WHERE ?2 IS NULL
                    OR terminal_rank > ?2
                    OR (terminal_rank = ?2 AND updated_at < ?3)
                    OR (terminal_rank = ?2 AND updated_at = ?3 AND record_key > ?4)
                 ORDER BY terminal_rank ASC, updated_at DESC, record_key ASC
                 LIMIT ?5",
            )
            .context("failed to prepare PR validation board page")?;
        let rows = statement
            .query_map(
                params![
                    request.terminal_since,
                    after_rank,
                    after_updated_at,
                    after_record_key,
                    query_limit,
                ],
                decode_pr_validation_authority_row,
            )
            .context("failed to query PR validation board page")?;
        let mut records = rows
            .map(|row| row.context("failed to decode PR validation board row"))
            .collect::<Result<Vec<_>>>()?;
        let has_more = records.len() > request.limit;
        if has_more {
            records.pop();
        }
        let next_position = has_more
            .then(|| records.last().map(pr_validation_page_position))
            .flatten();
        drop(statement);
        transaction
            .commit()
            .context("failed to close PR validation board read snapshot")?;
        Ok(PrValidationAuthorityPage {
            revision,
            summary,
            records,
            next_position,
            cursor_reset_required,
        })
    }

    pub(crate) fn load_runtime_pr_validation_revision(workspace_dir: &str) -> Result<i64> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        read_runtime_pr_validation_revision(&connection)
    }

    pub(crate) fn load_runtime_pr_validation_record_snapshot(
        workspace_dir: &str,
        record_key: &PrValidationRecordKey,
    ) -> Result<Option<PrValidationAuthorityRecordSnapshot>> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        connection
            .query_row(
                "SELECT record_key, updated_at, content, last_polled_at, next_poll_at,
                        poll_attempt, consecutive_error_count, last_error_class,
                        rate_limit_remaining, rate_limit_reset_at,
                        CASE WHEN validation_phase IN ('Settled', 'Blocked', 'Failed')
                             THEN 1 ELSE 0 END AS terminal_rank,
                        operator_paused, operator_acknowledged_at,
                        last_operator_command_id
                 FROM runtime_pr_validation_records
                 WHERE record_key = ?1",
                params![record_key.as_str()],
                decode_pr_validation_authority_row,
            )
            .optional()
            .context("failed to load PR validation detail snapshot")
    }

    pub(crate) fn execute_runtime_pr_validation_admin_command(
        workspace_dir: &str,
        request: PrValidationAuthorityAdminCommandRequest<'_>,
    ) -> Result<PrValidationAuthorityAdminCommandOutcome> {
        if request.command_id.trim().is_empty() || request.command_id.len() > 160 {
            anyhow::bail!("PR validation Admin command id must contain 1 to 160 bytes");
        }
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open PR validation Admin command transaction")?;

        let prior_command = transaction
            .query_row(
                "SELECT record_key, command_action, expected_observation_revision, content
                 FROM runtime_pr_validation_admin_commands
                 WHERE command_id = ?1",
                params![request.command_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .context("failed to inspect PR validation Admin command idempotency record")?;
        if let Some((record_key, action, expected_revision, content)) = prior_command {
            let exact_replay = record_key == request.record_key.as_str()
                && action == request.action.label()
                && u64::try_from(expected_revision).ok()
                    == Some(request.expected_observation_revision);
            if exact_replay {
                let mut outcome =
                    serde_json::from_str::<PrValidationAuthorityAdminCommandOutcome>(&content)
                        .context("failed to decode PR validation Admin command replay")?;
                outcome.duplicate = true;
                transaction
                    .commit()
                    .context("failed to close duplicate PR validation Admin command")?;
                return Ok(outcome);
            }
            let outcome = PrValidationAuthorityAdminCommandOutcome {
                command_id: request.command_id.to_string(),
                record_key: request.record_key.as_str().to_string(),
                action: request.action,
                state: PrValidationAuthorityAdminCommandState::Rejected,
                rejection: Some(PrValidationAuthorityAdminCommandRejection::IdempotencyConflict),
                duplicate: true,
                expected_observation_revision: request.expected_observation_revision,
                observed_revision: None,
                board_revision: read_runtime_pr_validation_revision(&transaction)?,
                message: "command id is already bound to a different request".to_string(),
                applied_at: request.requested_at.to_rfc3339(),
                remediation_finding_key: None,
            };
            transaction
                .commit()
                .context("failed to close conflicting PR validation Admin command")?;
            return Ok(outcome);
        }

        let record_row = transaction
            .query_row(
                "SELECT content, validation_phase, operator_paused,
                        operator_acknowledged_at, rate_limit_remaining,
                        rate_limit_reset_at
                 FROM runtime_pr_validation_records
                 WHERE record_key = ?1",
                params![request.record_key.as_str()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)? != 0,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()
            .context("failed to load PR validation Admin command target")?;

        let (observed_revision, rejection, message, remediation_finding_key) = match record_row
            .as_ref()
        {
            None => (
                None,
                Some(PrValidationAuthorityAdminCommandRejection::NotFound),
                "validation record was not found".to_string(),
                None,
            ),
            Some((content, phase, paused, acknowledged_at, rate_remaining, rate_reset_at)) => {
                let record = serde_json::from_str::<PrValidationRecord>(content)
                    .context("failed to decode PR validation Admin command target")?;
                let observed_revision = record.observation_revision();
                let terminal = matches!(phase.as_str(), "Settled" | "Blocked" | "Failed");
                let terminal_failure = matches!(phase.as_str(), "Blocked" | "Failed");
                let rate_limit_active = *rate_remaining == Some(0)
                    && rate_reset_at.as_deref().is_some_and(|value| {
                        DateTime::parse_from_rfc3339(value)
                            .map(|reset| reset.with_timezone(&Utc) > request.requested_at)
                            .unwrap_or(true)
                    });
                let rejection = if observed_revision != request.expected_observation_revision {
                    Some(PrValidationAuthorityAdminCommandRejection::StaleRevision)
                } else {
                    match request.action {
                        PrValidationAuthorityAdminAction::RetryNow if *paused || terminal => {
                            Some(PrValidationAuthorityAdminCommandRejection::InvalidState)
                        }
                        PrValidationAuthorityAdminAction::RetryNow if rate_limit_active => {
                            Some(PrValidationAuthorityAdminCommandRejection::RateLimitActive)
                        }
                        PrValidationAuthorityAdminAction::Pause if *paused || terminal => {
                            Some(PrValidationAuthorityAdminCommandRejection::InvalidState)
                        }
                        PrValidationAuthorityAdminAction::Resume if !*paused || terminal => {
                            Some(PrValidationAuthorityAdminCommandRejection::InvalidState)
                        }
                        PrValidationAuthorityAdminAction::QueueRemediation
                            if !request.remediation_admission_allowed =>
                        {
                            Some(PrValidationAuthorityAdminCommandRejection::ObserveModeAdmission)
                        }
                        PrValidationAuthorityAdminAction::QueueRemediation
                            if *paused
                                || terminal
                                || matches!(
                                    phase.as_str(),
                                    "RemediationQueued" | "RemediationRunning"
                                ) =>
                        {
                            Some(PrValidationAuthorityAdminCommandRejection::InvalidState)
                        }
                        PrValidationAuthorityAdminAction::QueueRemediation
                            if !record.has_unremediated_findings() =>
                        {
                            Some(PrValidationAuthorityAdminCommandRejection::NoActionableFinding)
                        }
                        PrValidationAuthorityAdminAction::Acknowledge
                            if acknowledged_at.is_some() =>
                        {
                            Some(PrValidationAuthorityAdminCommandRejection::InvalidState)
                        }
                        PrValidationAuthorityAdminAction::Acknowledge
                            if !terminal_failure
                                && record.operator_summary().finding_count == 0 =>
                        {
                            Some(PrValidationAuthorityAdminCommandRejection::NoActionableFinding)
                        }
                        _ => None,
                    }
                };
                let message = match rejection {
                    Some(PrValidationAuthorityAdminCommandRejection::StaleRevision) => {
                        "record changed; refresh before retrying the command"
                    }
                    Some(PrValidationAuthorityAdminCommandRejection::ObserveModeAdmission) => {
                        "observe mode blocks remediation Queue admission"
                    }
                    Some(PrValidationAuthorityAdminCommandRejection::RateLimitActive) => {
                        "provider rate-limit reset must be observed before RetryNow"
                    }
                    Some(PrValidationAuthorityAdminCommandRejection::NoActionableFinding)
                        if request.action == PrValidationAuthorityAdminAction::Acknowledge =>
                    {
                        "no failure or finding is available to acknowledge"
                    }
                    Some(PrValidationAuthorityAdminCommandRejection::NoActionableFinding) => {
                        "no uncorrelated actionable finding is available"
                    }
                    Some(PrValidationAuthorityAdminCommandRejection::InvalidState) => {
                        "command is unavailable for the current validation state"
                    }
                    Some(_) => "validation command was rejected",
                    None => match request.action {
                        PrValidationAuthorityAdminAction::RetryNow => {
                            "validation poll scheduled now"
                        }
                        PrValidationAuthorityAdminAction::Pause => {
                            "validation polling paused after any live claim settles"
                        }
                        PrValidationAuthorityAdminAction::Resume => "validation polling resumed",
                        PrValidationAuthorityAdminAction::QueueRemediation => {
                            "remediation admission accepted for the normal Planning Queue"
                        }
                        PrValidationAuthorityAdminAction::Acknowledge => {
                            "validation finding acknowledged"
                        }
                    },
                }
                .to_string();
                let remediation_finding_key = (rejection.is_none()
                    && request.action == PrValidationAuthorityAdminAction::QueueRemediation)
                    .then(|| {
                        record
                            .first_unremediated_finding()
                            .expect("validated Queue remediation has an actionable finding")
                            .key()
                            .clone()
                    });
                (
                    Some(observed_revision),
                    rejection,
                    message,
                    remediation_finding_key,
                )
            }
        };

        let applied = rejection.is_none();
        if applied {
            let now = request.requested_at.to_rfc3339();
            let changed = match request.action {
                PrValidationAuthorityAdminAction::RetryNow => transaction.execute(
                    "UPDATE runtime_pr_validation_records
                     SET next_poll_at = ?2, last_operator_command_id = ?3
                     WHERE record_key = ?1",
                    params![request.record_key.as_str(), now, request.command_id],
                ),
                PrValidationAuthorityAdminAction::QueueRemediation => transaction.execute(
                    "UPDATE runtime_pr_validation_records
                     SET last_operator_command_id = ?2
                     WHERE record_key = ?1",
                    params![request.record_key.as_str(), request.command_id],
                ),
                PrValidationAuthorityAdminAction::Pause => transaction.execute(
                    "UPDATE runtime_pr_validation_records
                     SET operator_paused = 1, last_operator_command_id = ?2
                     WHERE record_key = ?1",
                    params![request.record_key.as_str(), request.command_id],
                ),
                PrValidationAuthorityAdminAction::Resume => transaction.execute(
                    "UPDATE runtime_pr_validation_records
                     SET operator_paused = 0, next_poll_at = ?2,
                         last_operator_command_id = ?3
                     WHERE record_key = ?1",
                    params![request.record_key.as_str(), now, request.command_id],
                ),
                PrValidationAuthorityAdminAction::Acknowledge => transaction.execute(
                    "UPDATE runtime_pr_validation_records
                     SET operator_acknowledged_at = ?2, last_operator_command_id = ?3
                     WHERE record_key = ?1",
                    params![request.record_key.as_str(), now, request.command_id],
                ),
            }
            .context("failed to apply PR validation Admin command mutation")?;
            if changed != 1 {
                anyhow::bail!("PR validation Admin command target disappeared during mutation");
            }
            append_runtime_event(
                &transaction,
                "pr_validation_admin_command",
                "pr_validation",
                request.record_key.as_str(),
                &format!(
                    "PR validation Admin command applied / key: {} / action: {}",
                    request.record_key.as_str(),
                    request.action.label()
                ),
                &serde_json::json!({
                    "schema_version": 1,
                    "record_key": request.record_key.as_str(),
                    "command_id": request.command_id,
                    "action": request.action,
                    "expected_observation_revision": request.expected_observation_revision,
                })
                .to_string(),
            )?;
            upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        }

        let board_revision = read_runtime_pr_validation_revision(&transaction)?;
        let outcome = PrValidationAuthorityAdminCommandOutcome {
            command_id: request.command_id.to_string(),
            record_key: request.record_key.as_str().to_string(),
            action: request.action,
            state: if applied {
                PrValidationAuthorityAdminCommandState::Applied
            } else {
                PrValidationAuthorityAdminCommandState::Rejected
            },
            rejection,
            duplicate: false,
            expected_observation_revision: request.expected_observation_revision,
            observed_revision,
            board_revision,
            message,
            applied_at: request.requested_at.to_rfc3339(),
            remediation_finding_key,
        };
        let expected_revision = i64::try_from(request.expected_observation_revision)
            .context("PR validation Admin expected revision exceeded SQLite range")?;
        transaction
            .execute(
                "INSERT INTO runtime_pr_validation_admin_commands(
                     command_id, record_key, command_action,
                     expected_observation_revision, command_state, created_at, content
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    request.command_id,
                    request.record_key.as_str(),
                    request.action.label(),
                    expected_revision,
                    if applied { "applied" } else { "rejected" },
                    request.requested_at.to_rfc3339(),
                    serde_json::to_string(&outcome)
                        .context("failed to encode PR validation Admin command outcome")?,
                ],
            )
            .context("failed to persist PR validation Admin command outcome")?;
        transaction
            .commit()
            .context("failed to commit PR validation Admin command")?;
        Ok(outcome)
    }

    pub(crate) fn load_due_runtime_pr_validation_record_keys(
        workspace_dir: &str,
        due_at: DateTime<Utc>,
        repository_cooldown_since: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<PrValidationRecordKey>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        if repository_cooldown_since > due_at {
            anyhow::bail!("PR validation repository cooldown cannot follow the due time");
        }
        let bounded_limit = i64::try_from(limit.min(32)).unwrap_or(32);
        let due_at = due_at.to_rfc3339();
        let repository_cooldown_since = repository_cooldown_since.to_rfc3339();
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        let mut statement = connection
            .prepare(
                "SELECT candidate.record_key
                 FROM runtime_pr_validation_records AS candidate
                 WHERE (
                     validation_phase IN (
                         'Registered', 'PreMergeObservation', 'PostMergeObservation'
                     )
                     OR (validation_phase = 'Settled' AND review_watch_active = 1)
                 )
                   AND next_poll_at IS NOT NULL
                   AND operator_paused = 0
                   AND next_poll_at <= ?1
                   AND (
                       poll_lease_expires_at IS NULL OR poll_lease_expires_at <= ?1
                   )
                   AND NOT EXISTS (
                       SELECT 1
                       FROM runtime_pr_validation_records AS held
                       WHERE held.record_key <> candidate.record_key
                         AND held.validation_repository = candidate.validation_repository
                         AND held.poll_lease_expires_at > ?1
                   )
                   AND NOT EXISTS (
                       SELECT 1
                       FROM runtime_pr_validation_records AS recently_polled
                       WHERE recently_polled.validation_repository =
                                 candidate.validation_repository
                         AND recently_polled.last_polled_at > ?2
                   )
                   AND NOT EXISTS (
                       SELECT 1
                       FROM runtime_pr_validation_records AS provider_hold
                       WHERE provider_hold.validation_repository =
                                 candidate.validation_repository
                         AND provider_hold.last_error_class IN (
                             'retryable_provider', 'authentication_blocked'
                         )
                         AND provider_hold.next_poll_at > ?1
                   )
                   AND NOT EXISTS (
                       SELECT 1
                       FROM runtime_pr_validation_records AS rate_limited
                       WHERE rate_limited.validation_repository =
                                 candidate.validation_repository
                         AND rate_limited.rate_limit_remaining = 0
                         AND rate_limited.rate_limit_reset_at > ?1
                   )
                 ORDER BY next_poll_at, record_key
                 LIMIT ?3",
            )
            .context("failed to prepare due PR validation lookup")?;
        let rows = statement
            .query_map(
                params![due_at, repository_cooldown_since, bounded_limit],
                |row| row.get::<_, String>(0),
            )
            .context("failed to query due PR validation records")?;
        rows.map(|row| {
            PrValidationRecordKey::new(row?).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    0,
                    rusqlite::types::Type::Text,
                    Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, error)),
                )
            })
        })
        .collect::<rusqlite::Result<Vec<_>>>()
        .context("failed to decode due PR validation keys")
    }

    pub(crate) fn try_claim_runtime_pr_validation_poll(
        workspace_dir: &str,
        request: PrValidationPollLeaseClaimRequest<'_>,
    ) -> Result<Option<PrValidationPollLeaseClaim>> {
        let PrValidationPollLeaseClaimRequest {
            record_key,
            owner,
            token,
            claimed_at,
            expires_at,
            repository_cooldown_since,
        } = request;
        if owner.trim().is_empty() || token.trim().is_empty() {
            anyhow::bail!("PR validation poll claim owner and token must be non-empty");
        }
        if expires_at <= claimed_at {
            anyhow::bail!("PR validation poll lease expiry must follow its claim time");
        }
        if repository_cooldown_since > claimed_at {
            anyhow::bail!("PR validation repository cooldown cannot follow its claim time");
        }
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open PR validation poll claim transaction")?;
        let claimed_at_text = claimed_at.to_rfc3339();
        let expires_at_text = expires_at.to_rfc3339();
        let changed = transaction
            .execute(
                "UPDATE runtime_pr_validation_records AS candidate
                 SET poll_lease_owner = ?2,
                     poll_lease_token = ?3,
                     poll_lease_expires_at = ?5,
                     poll_attempt = poll_attempt + 1
                 WHERE record_key = ?1
                   AND (
                       validation_phase IN (
                           'Registered', 'PreMergeObservation', 'PostMergeObservation'
                       )
                       OR (validation_phase = 'Settled' AND review_watch_active = 1)
                   )
                   AND next_poll_at IS NOT NULL
                   AND operator_paused = 0
                   AND next_poll_at <= ?4
                   AND (
                       poll_lease_expires_at IS NULL OR poll_lease_expires_at <= ?4
                   )
                   AND NOT EXISTS (
                       SELECT 1
                       FROM runtime_pr_validation_records AS held
                       WHERE held.record_key <> candidate.record_key
                         AND held.validation_repository = candidate.validation_repository
                         AND held.poll_lease_expires_at > ?4
                   )
                   AND NOT EXISTS (
                       SELECT 1
                       FROM runtime_pr_validation_records AS recently_polled
                       WHERE recently_polled.validation_repository =
                                 candidate.validation_repository
                         AND recently_polled.last_polled_at > ?6
                   )
                   AND NOT EXISTS (
                       SELECT 1
                       FROM runtime_pr_validation_records AS provider_hold
                       WHERE provider_hold.validation_repository =
                                 candidate.validation_repository
                         AND provider_hold.last_error_class IN (
                             'retryable_provider', 'authentication_blocked'
                         )
                         AND provider_hold.next_poll_at > ?4
                   )
                   AND NOT EXISTS (
                       SELECT 1
                       FROM runtime_pr_validation_records AS rate_limited
                       WHERE rate_limited.validation_repository =
                                 candidate.validation_repository
                         AND rate_limited.rate_limit_remaining = 0
                         AND rate_limited.rate_limit_reset_at > ?4
                   )",
                params![
                    record_key.as_str(),
                    owner,
                    token,
                    claimed_at_text,
                    expires_at_text,
                    repository_cooldown_since.to_rfc3339(),
                ],
            )
            .with_context(|| {
                format!(
                    "failed to claim PR validation poll `{}`",
                    record_key.as_str()
                )
            })?;
        if changed == 0 {
            transaction
                .commit()
                .context("failed to close unmatched PR validation poll claim")?;
            return Ok(None);
        }
        let row = transaction
            .query_row(
                "SELECT content, validation_repository, validation_phase,
                        poll_attempt, consecutive_error_count
                 FROM runtime_pr_validation_records
                 WHERE record_key = ?1
                   AND poll_lease_owner = ?2
                   AND poll_lease_token = ?3
                   AND poll_lease_expires_at = ?4",
                params![record_key.as_str(), owner, token, expires_at_text],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .context("claimed PR validation poll row disappeared")?;
        let record = serde_json::from_str::<PrValidationRecord>(&row.0)
            .context("failed to deserialize claimed PR validation record")?;
        if record.key() != record_key {
            anyhow::bail!(
                "claimed PR validation row `{}` contains record key `{}`",
                record_key.as_str(),
                record.key().as_str()
            );
        }
        if record.target().repository() != row.1 || record.phase().storage_label() != row.2 {
            anyhow::bail!(
                "claimed PR validation row `{}` has an inconsistent scheduler projection",
                record_key.as_str()
            );
        }
        transaction
            .commit()
            .context("failed to commit PR validation poll claim")?;
        Ok(Some(PrValidationPollLeaseClaim {
            record,
            repository: row.1,
            owner: owner.to_string(),
            token: token.to_string(),
            expires_at,
            poll_attempt: u64::try_from(row.3)
                .context("PR validation poll attempt was negative")?,
            consecutive_error_count: u32::try_from(row.4)
                .context("PR validation consecutive error count was invalid")?,
        }))
    }

    pub(crate) fn renew_runtime_pr_validation_poll_lease(
        workspace_dir: &str,
        request: PrValidationPollLeaseRenewalRequest<'_>,
    ) -> Result<bool> {
        let PrValidationPollLeaseRenewalRequest {
            record_key,
            owner,
            token,
            expected_expires_at,
            renewed_at,
            renewed_expires_at,
        } = request;
        if renewed_expires_at <= expected_expires_at || renewed_at >= expected_expires_at {
            return Ok(false);
        }
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        let changed = connection
            .execute(
                "UPDATE runtime_pr_validation_records
                 SET poll_lease_expires_at = ?5
                 WHERE record_key = ?1
                   AND poll_lease_owner = ?2
                   AND poll_lease_token = ?3
                   AND poll_lease_expires_at = ?4
                   AND poll_lease_expires_at > ?6",
                params![
                    record_key.as_str(),
                    owner,
                    token,
                    expected_expires_at.to_rfc3339(),
                    renewed_expires_at.to_rfc3339(),
                    renewed_at.to_rfc3339(),
                ],
            )
            .with_context(|| {
                format!(
                    "failed to renew PR validation poll lease `{}`",
                    record_key.as_str()
                )
            })?;
        Ok(changed == 1)
    }

    pub(crate) fn settle_runtime_pr_validation_poll(
        workspace_dir: &str,
        record_key: &PrValidationRecordKey,
        owner: &str,
        token: &str,
        expected_expires_at: DateTime<Utc>,
        settlement: &PrValidationPollSettlement,
    ) -> Result<bool> {
        if settlement.next_poll_at <= settlement.polled_at {
            anyhow::bail!("PR validation next poll must follow the completed poll time");
        }
        let rate_limit_remaining = settlement
            .rate_limit_remaining
            .map(i64::try_from)
            .transpose()
            .context("GitHub rate-limit remaining value exceeded SQLite range")?;
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open PR validation poll settlement transaction")?;
        let changed = transaction
            .execute(
                "UPDATE runtime_pr_validation_records
                 SET last_polled_at = ?5,
                     next_poll_at = ?6,
                     consecutive_error_count = ?7,
                     last_error_class = ?8,
                     rate_limit_remaining = ?9,
                     rate_limit_reset_at = ?10,
                     poll_lease_owner = NULL,
                     poll_lease_token = NULL,
                     poll_lease_expires_at = NULL
                 WHERE record_key = ?1
                   AND poll_lease_owner = ?2
                   AND poll_lease_token = ?3
                   AND poll_lease_expires_at = ?4
                   AND poll_lease_expires_at > ?5",
                params![
                    record_key.as_str(),
                    owner,
                    token,
                    expected_expires_at.to_rfc3339(),
                    settlement.polled_at.to_rfc3339(),
                    settlement.next_poll_at.to_rfc3339(),
                    i64::from(settlement.consecutive_error_count),
                    settlement.error_class.map(|class| class.label()),
                    rate_limit_remaining,
                    settlement
                        .rate_limit_reset_at
                        .map(|value| value.to_rfc3339()),
                ],
            )
            .with_context(|| {
                format!(
                    "failed to settle PR validation poll `{}`",
                    record_key.as_str()
                )
            })?;
        if changed == 1 {
            upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
            let (event_kind, summary) = if settlement.error_class.is_some() {
                (
                    "pr_validation_poll_deferred",
                    format!(
                        "PR validation poll deferred / key: {} / next: {} / error: {}",
                        record_key.as_str(),
                        settlement.next_poll_at.to_rfc3339(),
                        settlement
                            .error_class
                            .map(|class| class.label())
                            .unwrap_or("none")
                    ),
                )
            } else {
                (
                    "pr_validation_poll_scheduled",
                    format!(
                        "PR validation poll scheduled / key: {} / next: {}",
                        record_key.as_str(),
                        settlement.next_poll_at.to_rfc3339(),
                    ),
                )
            };
            append_runtime_event(
                &transaction,
                event_kind,
                "pr_validation",
                record_key.as_str(),
                &summary,
                &serde_json::json!({
                    "schema_version": 1,
                    "record_key": record_key.as_str(),
                    "next_poll_at": settlement.next_poll_at.to_rfc3339(),
                    "consecutive_error_count": settlement.consecutive_error_count,
                    "error_class": settlement.error_class,
                    "rate_limit_remaining": settlement.rate_limit_remaining,
                    "rate_limit_reset_at": settlement
                        .rate_limit_reset_at
                        .map(|value| value.to_rfc3339()),
                })
                .to_string(),
            )?;
        }
        transaction
            .commit()
            .context("failed to commit PR validation poll settlement")?;
        Ok(changed == 1)
    }

    pub fn load_runtime_pr_validation_record(
        workspace_dir: &str,
        record_key: &PrValidationRecordKey,
    ) -> Result<Option<PrValidationRecord>> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        let content = connection
            .query_row(
                "SELECT content FROM runtime_pr_validation_records WHERE record_key = ?1",
                params![record_key.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .with_context(|| {
                format!(
                    "failed to load runtime PR validation record `{}`",
                    record_key.as_str()
                )
            })?;
        let Some(content) = content else {
            return Ok(None);
        };
        let record = serde_json::from_str::<PrValidationRecord>(&content).with_context(|| {
            format!(
                "failed to deserialize runtime PR validation record `{}`",
                record_key.as_str()
            )
        })?;
        if record.key() != record_key {
            anyhow::bail!(
                "runtime PR validation row `{}` contains record key `{}`",
                record_key.as_str(),
                record.key().as_str()
            );
        }
        Ok(Some(record))
    }

    pub fn load_runtime_pr_validation_record_for_pr(
        workspace_dir: &str,
        pull_request_number: u64,
    ) -> Result<Option<PrValidationRecord>> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        let mut statement = connection
            .prepare(
                "SELECT validation.content FROM runtime_pr_validation_records AS validation
                 WHERE NOT EXISTS (
                    SELECT 1 FROM planning_work_order_validation_recoveries AS recovery
                    WHERE recovery.original_record_key=validation.record_key
                 ) ORDER BY validation.record_key",
            )
            .context("failed to prepare runtime PR validation operator lookup")?;
        let contents = statement
            .query_map([], |row| row.get::<_, String>(0))
            .context("failed to query runtime PR validation operator records")?;
        let mut matched = None;
        for content in contents {
            let record = serde_json::from_str::<PrValidationRecord>(&content?)
                .context("failed to deserialize runtime PR validation operator record")?;
            if record.target().pull_request_number() == pull_request_number {
                if matched.is_some() {
                    anyhow::bail!(
                        "pull request #{pull_request_number} is correlated to multiple PR validation records"
                    );
                }
                matched = Some(record);
            }
        }
        Ok(matched)
    }

    pub(crate) fn load_runtime_pr_validation_record_for_remediation(
        workspace_dir: &str,
        task_id: &str,
    ) -> Result<Option<PrValidationRecord>> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let connection = open_authority_connection(&location)?;
        let mut statement = connection
            .prepare(
                "SELECT validation.content FROM runtime_pr_validation_records AS validation
                 WHERE NOT EXISTS (
                    SELECT 1 FROM planning_work_order_validation_recoveries AS recovery
                    WHERE recovery.original_record_key=validation.record_key
                 ) ORDER BY validation.record_key",
            )
            .context("failed to prepare runtime PR validation remediation lookup")?;
        let contents = statement
            .query_map([], |row| row.get::<_, String>(0))
            .context("failed to query runtime PR validation remediation records")?;
        let mut matched = None;
        for content in contents {
            let record = serde_json::from_str::<PrValidationRecord>(&content?)
                .context("failed to deserialize runtime PR validation remediation record")?;
            if record.remediation_for_task(task_id).is_some() {
                if matched.is_some() {
                    anyhow::bail!(
                        "ordinary remediation task `{task_id}` is correlated to multiple PR validation records"
                    );
                }
                matched = Some(record);
            }
        }
        Ok(matched)
    }

    pub fn compare_and_swap_runtime_pr_validation_record(
        workspace_dir: &str,
        record_key: &PrValidationRecordKey,
        expected: Option<&PrValidationRecord>,
        replacement: Option<&PrValidationRecord>,
    ) -> Result<bool> {
        if expected.is_some_and(|record| record.key() != record_key)
            || replacement.is_some_and(|record| record.key() != record_key)
        {
            anyhow::bail!(
                "runtime PR validation compare-and-swap cannot change record identity `{}`",
                record_key.as_str()
            );
        }
        let expected_json = expected
            .map(serde_json::to_string)
            .transpose()
            .context("failed to serialize expected runtime PR validation record")?;
        let replacement_json = replacement
            .map(serde_json::to_string)
            .transpose()
            .context("failed to serialize replacement runtime PR validation record")?;
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime PR validation compare-and-swap transaction")?;
        let current_json = transaction
            .query_row(
                "SELECT content FROM runtime_pr_validation_records WHERE record_key = ?1",
                params![record_key.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .with_context(|| {
                format!(
                    "failed to inspect runtime PR validation record `{}`",
                    record_key.as_str()
                )
            })?;
        if current_json != expected_json {
            transaction
                .commit()
                .context("failed to close unmatched runtime PR validation transaction")?;
            return Ok(false);
        }

        ensure_no_admin_authority_mutation_guard(&transaction, "PR validation record", None)?;
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        match replacement_json.as_deref() {
            Some(content) => {
                let attestation = replacement.and_then(PrValidationRecord::integration_attestation);
                let remote_verified_at =
                    attestation.map(|value| value.remote_verified_at().to_rfc3339());
                transaction
                    .execute(
                        "INSERT INTO runtime_pr_validation_records (
                             record_key, updated_at, content, integration_method,
                             integration_source_sha, integration_evidence_sha,
                             integration_remote_verified_at, validation_repository,
                             validation_phase, review_watch_active, next_poll_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?2)
                         ON CONFLICT(record_key) DO UPDATE
                         SET updated_at = excluded.updated_at,
                             content = excluded.content,
                             integration_method = excluded.integration_method,
                             integration_source_sha = excluded.integration_source_sha,
                             integration_evidence_sha = excluded.integration_evidence_sha,
                             integration_remote_verified_at = excluded.integration_remote_verified_at,
                             validation_repository = excluded.validation_repository,
                             validation_phase = excluded.validation_phase,
                             review_watch_active = excluded.review_watch_active,
                             next_poll_at = MIN(
                                 COALESCE(
                                     runtime_pr_validation_records.next_poll_at,
                                     excluded.next_poll_at
                                 ),
                                 excluded.next_poll_at
                             )",
                        params![
                            record_key.as_str(),
                            Utc::now().to_rfc3339(),
                            content,
                            attestation.map(|value| value.method().label()),
                            attestation.map(|value| value.source_sha().as_str()),
                            attestation.map(|value| value.evidence_sha().as_str()),
                            remote_verified_at,
                            replacement
                                .expect("replacement exists in the upsert branch")
                                .target()
                                .repository(),
                            replacement
                                .expect("replacement exists in the upsert branch")
                                .phase()
                                .storage_label(),
                            i64::from(
                                replacement
                                    .expect("replacement exists in the upsert branch")
                                    .review_watch_active(),
                            ),
                        ],
                    )
                    .with_context(|| {
                        format!(
                            "failed to persist runtime PR validation record `{}`",
                            record_key.as_str()
                        )
                    })?;
            }
            None => {
                transaction
                    .execute(
                        "DELETE FROM runtime_pr_validation_records WHERE record_key = ?1",
                        params![record_key.as_str()],
                    )
                    .with_context(|| {
                        format!(
                            "failed to remove runtime PR validation record `{}`",
                            record_key.as_str()
                        )
                    })?;
            }
        }
        let previous_phase = expected.map(PrValidationRecord::phase);
        let next_phase = replacement.map(PrValidationRecord::phase);
        let event_kind = match (previous_phase, next_phase) {
            (_, Some(PrValidationPhase::Settled))
                if previous_phase != Some(PrValidationPhase::Settled) =>
            {
                "pr_validation_verified"
            }
            (_, Some(PrValidationPhase::RemediationQueued))
                if previous_phase != Some(PrValidationPhase::RemediationQueued) =>
            {
                "pr_validation_remediation_admitted"
            }
            (previous, Some(next)) if previous != Some(next) => "pr_validation_phase_changed",
            (_, Some(_)) => "pr_validation_observed",
            (_, None) => "pr_validation_record_removed",
        };
        let summary = match replacement {
            Some(record) => format!(
                "PR validation state stored / key: {} / phase: {}",
                record_key.as_str(),
                record.phase().storage_label()
            ),
            None => format!(
                "PR validation record removed / key: {}",
                record_key.as_str()
            ),
        };
        let event_payload = replacement
            .map(|record| {
                let operator = record.operator_summary();
                serde_json::json!({
                    "schema_version": 1,
                    "record_key": record_key.as_str(),
                    "previous_phase": previous_phase,
                    "phase": record.phase(),
                    "observation_revision": record.observation_revision(),
                    "post_merge_checkpoint_observed": record.has_post_merge_checkpoint(),
                    "integration_evidence_sha": record.evidence_sha().map(|sha| sha.as_str()),
                    "finding_count": operator.finding_count,
                    "remediation_count": operator.remediation_count,
                })
            })
            .unwrap_or_else(|| {
                serde_json::json!({
                    "schema_version": 1,
                    "record_key": record_key.as_str(),
                    "previous_phase": previous_phase,
                    "phase": serde_json::Value::Null,
                })
            })
            .to_string();
        append_runtime_event(
            &transaction,
            event_kind,
            "pr_validation",
            record_key.as_str(),
            &summary,
            &event_payload,
        )?;
        transaction
            .commit()
            .context("failed to commit runtime PR validation compare-and-swap transaction")?;
        Ok(true)
    }

    // parallel mode의 slot lease snapshot을 authority DB의 현재 런타임 투영으로 저장한다.
    // slot_id가 같은 row는 덮어써서 "지금 이 슬롯의 최신 상태"만 남기고, 변경 이력은 runtime_events에 따로 기록한다.
    pub fn upsert_runtime_slot_lease(
        // slot lease projection을 저장할 authority DB를 찾는 workspace 경로이다.
        workspace_dir: &str,
        // domain layer가 만든 slot lease 상태이다. 이 adapter는 내용을 해석하지 않고 JSON으로 보존한다.
        lease: &ParallelModeSlotLeaseSnapshot,
    ) -> Result<()> {
        if !lease.has_valid_lease_generation() {
            anyhow::bail!(
                "runtime slot lease `{}` has an invalid lease generation",
                lease.slot_id
            );
        }
        // 같은 workspace의 parallel runtime 상태는 같은 authority DB에 모이다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // upsert, invalid marker 삭제, event append를 원자적으로 묶기 위해 mutable connection을 연다.
        let mut connection = open_authority_connection(&location)?;

        // `runtime_slot_leases.content`는 원본 snapshot 전체를 JSON으로 저장한다.
        // 나중에 load 단계에서 같은 domain 타입으로 역직렬화해 adapter 밖에는 DB column 세부사항을 숨긴다.
        let payload_json = serde_json::to_string(lease)
            .context("failed to serialize runtime slot lease projection")?;
        // 이 트랜잭션이 성공해야 current row, invalid marker 정리, event log가 같은 상태를 가리킨다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime slot lease transaction")?;
        ensure_task_not_retired(&transaction, &lease.task_id, "slot lease")?;
        let previous_lease: Option<String> = transaction
            .query_row(
                "SELECT content FROM runtime_slot_leases WHERE slot_id = ?1",
                params![lease.slot_id],
                |row| row.get(0),
            )
            .optional()
            .context("failed to inspect existing slot generation before permit check")?;
        let same_generation = previous_lease
            .map(|json| serde_json::from_str::<ParallelModeSlotLeaseSnapshot>(&json))
            .transpose()
            .context("failed to decode existing slot generation before permit check")?
            .is_some_and(|previous| previous.same_generation_as(lease));
        // An intervention fences new claims, but does not interrupt an already running turn.
        if !same_generation {
            super::work_orders::require_handed_base(&transaction, lease)?;
            let decision = super::work_orders::check_work_order_permit_in_transaction(
                &transaction,
                &lease.task_id,
                crate::application::port::outbound::planning_work_order_repository_port::PlanningWorkPermitStage::Dispatch,
                Some(lease.delivery_target.as_ref().map(|target| target.integration_base_commit_sha.as_str()).unwrap_or("")),
            )?;
            if let Some(reason) = decision.blocked_reason() {
                append_runtime_event(
                    &transaction,
                    "work_order_permit_blocked",
                    "work_order_permit",
                    &lease.task_id,
                    reason,
                    &serde_json::json!({
                        "task_id": lease.task_id,
                        "stage": "dispatch",
                        "reason": reason,
                    })
                    .to_string(),
                )?;
                transaction
                    .commit()
                    .context("failed to record blocked slot permit")?;
                anyhow::bail!(
                    "{reason}: dispatch permission denied for task {}",
                    lease.task_id
                );
            }
        }
        // projection 쪽 변경 신호는 claim heartbeat와 별도로 `last_runtime_projection_at`에 남긴다.
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        // slot_id를 primary identity로 보고, 같은 slot의 lease가 오면 updated_at/content만 최신화한다.
        // 그래서 snapshot 조회자는 중복 row를 합칠 필요 없이 테이블 그대로 현재 슬롯 상태로 읽을 수 있다.
        transaction
            .execute(
                "INSERT INTO runtime_slot_leases (slot_id, updated_at, content)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(slot_id) DO UPDATE
                 SET updated_at = excluded.updated_at,
                     content = excluded.content",
                params![lease.slot_id, Utc::now().to_rfc3339(), payload_json],
            )
            .with_context(|| format!("failed to persist runtime slot lease `{}`", lease.slot_id))?;
        // 정상 lease가 들어왔다는 것은 같은 slot의 invalid marker가 더 이상 유효하지 않다는 뜻이다.
        // invalid 테이블을 같이 비워야 UI나 reducer가 오래된 "무효" 상태를 현재 lease 위에 덧씌우지 않는다.
        transaction
            .execute(
                "DELETE FROM runtime_invalid_slot_leases WHERE slot_id = ?1",
                params![lease.slot_id],
            )
            .with_context(|| {
                format!(
                    "failed to clear invalid runtime slot lease `{}`",
                    lease.slot_id
                )
            })?;
        // current row는 최신 상태만 보존하므로, 무엇이 저장되었는지 추적할 감사/디버그 이벤트를 별도로 남긴다.
        append_runtime_event(
            &transaction,
            "slot_lease_upsert",
            "slot_lease",
            &lease.slot_id,
            &format!(
                "runtime slot lease stored / slot: {} / state: {}",
                lease.slot_id,
                lease.state.label()
            ),
            &serde_json::to_string(lease)
                .context("failed to serialize runtime slot lease event payload")?,
        )?;
        // commit이 끝나야 snapshot loader가 lease row와 event log를 같은 시점의 결과로 볼 수 있다.
        transaction
            .commit()
            .context("failed to commit runtime slot lease transaction")?;

        Ok(())
    }

    // 더 이상 현재 상태로 보여주면 안 되는 slot lease를 runtime projection에서 제거한다.
    // 삭제 이벤트는 실제 row를 지웠을 때만 남겨, 없는 lease를 반복 삭제하는 호출이 이벤트 로그를 부풀리지 않게 한다.
    pub fn remove_runtime_slot_lease(workspace_dir: &str, slot_id: &str) -> Result<()> {
        // 제거할 slot lease가 저장된 authority DB 위치를 workspace에서 계산한다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // current row 삭제, invalid marker 정리, event append를 한 트랜잭션으로 처리한다.
        let mut connection = open_authority_connection(&location)?;

        // 트랜잭션을 사용해 snapshot 조회자가 삭제 전/후 상태가 섞인 중간 결과를 보지 않게 한다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime slot lease removal transaction")?;
        // projection 변경 시각을 갱신해 외부 관찰자가 snapshot을 다시 읽을 근거를 남긴다.
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        // 삭제된 행 수로 "실제로 현재 lease가 있었는지"를 판단한다.
        // 이 값은 아래에서 이벤트를 남길지 결정하는 신호이다.
        let deleted_rows = transaction
            .execute(
                "DELETE FROM runtime_slot_leases WHERE slot_id = ?1",
                params![slot_id],
            )
            .with_context(|| format!("failed to delete runtime slot lease `{slot_id}`"))?;
        // lease를 제거하면 같은 slot에 남아 있던 invalid marker도 더 이상 보여줄 현재 대상이 없다.
        // 두 테이블을 같이 정리해 snapshot 조립 단계의 상태 해석을 단순하게 유지한다.
        transaction
            .execute(
                "DELETE FROM runtime_invalid_slot_leases WHERE slot_id = ?1",
                params![slot_id],
            )
            .with_context(|| format!("failed to clear invalid runtime slot lease `{slot_id}`"))?;
        // 실제 row가 있었을 때만 제거 이벤트를 남긴다.
        // 호출자가 cleanup을 여러 번 반복해도 runtime_events는 의미 있는 전이만 담게 된다.
        if deleted_rows > 0 {
            append_runtime_event(
                &transaction,
                "slot_lease_removed",
                "slot_lease",
                slot_id,
                &format!("runtime slot lease removed / slot: {slot_id}"),
                "{}",
            )?;
        }
        // commit 후 snapshot loader는 해당 slot이 current lease 목록에서 빠진 상태를 읽는다.
        transaction
            .commit()
            .context("failed to commit runtime slot lease removal transaction")?;

        Ok(())
    }

    pub(crate) fn remove_runtime_slot_lease_if_matches(
        workspace_dir: &str,
        expected: &ParallelModeSlotLeaseSnapshot,
    ) -> Result<bool> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let expected_json = serde_json::to_string(expected)
            .context("failed to serialize expected runtime slot lease projection")?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime slot lease compare-and-delete transaction")?;
        let current_json = transaction
            .query_row(
                "SELECT content FROM runtime_slot_leases WHERE slot_id = ?1",
                params![expected.slot_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .with_context(|| {
                format!(
                    "failed to inspect runtime slot lease `{}` before compare-and-delete",
                    expected.slot_id
                )
            })?;
        if current_json.as_deref() != Some(expected_json.as_str()) {
            transaction
                .commit()
                .context("failed to close unmatched runtime slot lease transaction")?;
            return Ok(false);
        }

        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        let deleted_rows = transaction
            .execute(
                "DELETE FROM runtime_slot_leases WHERE slot_id = ?1 AND content = ?2",
                params![expected.slot_id, expected_json],
            )
            .with_context(|| {
                format!(
                    "failed to compare-and-delete runtime slot lease `{}`",
                    expected.slot_id
                )
            })?;
        if deleted_rows != 1 {
            transaction
                .commit()
                .context("failed to close lost runtime slot lease transaction")?;
            return Ok(false);
        }
        transaction
            .execute(
                "DELETE FROM runtime_invalid_slot_leases WHERE slot_id = ?1",
                params![expected.slot_id],
            )
            .with_context(|| {
                format!(
                    "failed to clear invalid runtime slot lease `{}`",
                    expected.slot_id
                )
            })?;
        append_runtime_event(
            &transaction,
            "slot_lease_removed",
            "slot_lease",
            &expected.slot_id,
            &format!(
                "runtime slot lease compare-and-delete completed / slot: {} / session: {}",
                expected.slot_id,
                expected.session_key()
            ),
            &expected_json,
        )?;
        transaction
            .commit()
            .context("failed to commit runtime slot lease compare-and-delete transaction")?;
        Ok(true)
    }

    pub(crate) fn replace_runtime_slot_lease_if_matches(
        workspace_dir: &str,
        expected_current: &ParallelModeSlotLeaseSnapshot,
        replacement: &ParallelModeSlotLeaseSnapshot,
    ) -> Result<bool> {
        if expected_current.slot_id != replacement.slot_id {
            anyhow::bail!("runtime slot lease compare-and-replace requires one slot identity");
        }
        if !expected_current.has_valid_lease_generation()
            || !replacement.has_valid_lease_generation()
        {
            anyhow::bail!("runtime slot lease compare-and-replace requires valid generations");
        }
        if !expected_current.same_generation_as(replacement) {
            anyhow::bail!(
                "runtime slot lease compare-and-replace cannot change immutable generation identity"
            );
        }
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let expected_json = serde_json::to_string(expected_current)
            .context("failed to serialize expected runtime slot lease projection")?;
        let replacement_json = serde_json::to_string(replacement)
            .context("failed to serialize replacement runtime slot lease projection")?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime slot lease compare-and-replace transaction")?;
        let current_json = transaction
            .query_row(
                "SELECT content FROM runtime_slot_leases WHERE slot_id = ?1",
                params![expected_current.slot_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .with_context(|| {
                format!(
                    "failed to inspect runtime slot lease `{}` before compare-and-replace",
                    expected_current.slot_id
                )
            })?;
        if current_json.as_deref() != Some(expected_json.as_str()) {
            transaction
                .commit()
                .context("failed to close unmatched runtime slot lease replacement transaction")?;
            return Ok(false);
        }

        ensure_task_not_retired(&transaction, &replacement.task_id, "slot lease transition")?;
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        let replaced_rows = transaction
            .execute(
                "UPDATE runtime_slot_leases
                 SET updated_at = ?1, content = ?2
                 WHERE slot_id = ?3 AND content = ?4",
                params![
                    Utc::now().to_rfc3339(),
                    replacement_json,
                    expected_current.slot_id,
                    expected_json
                ],
            )
            .with_context(|| {
                format!(
                    "failed to compare-and-replace runtime slot lease `{}`",
                    expected_current.slot_id
                )
            })?;
        if replaced_rows != 1 {
            transaction
                .commit()
                .context("failed to close lost runtime slot lease replacement transaction")?;
            return Ok(false);
        }
        transaction
            .execute(
                "DELETE FROM runtime_invalid_slot_leases WHERE slot_id = ?1",
                params![expected_current.slot_id],
            )
            .with_context(|| {
                format!(
                    "failed to clear invalid runtime slot lease `{}`",
                    expected_current.slot_id
                )
            })?;
        append_runtime_event(
            &transaction,
            "slot_lease_replaced_if_matches",
            "slot_lease",
            &expected_current.slot_id,
            &format!(
                "runtime slot lease compare-and-replace completed / slot: {} / state: {} / session: {}",
                expected_current.slot_id,
                replacement.state.label(),
                expected_current.session_key()
            ),
            &serde_json::to_string(replacement)
                .context("failed to serialize runtime slot lease replacement event payload")?,
        )?;
        transaction
            .commit()
            .context("failed to commit runtime slot lease compare-and-replace transaction")?;
        Ok(true)
    }

    pub(crate) fn clear_parallel_runtime_projections(
        workspace_dir: &str,
        reason: &str,
    ) -> Result<()> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open parallel runtime reset transaction")?;
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        let dispatch_block_rows = preserve_failed_start_dispatch_blocks(&transaction)
            .context("failed to preserve failed-start dispatch blocks before runtime reset")?;
        let slot_rows = transaction
            .execute("DELETE FROM runtime_slot_leases", [])
            .context("failed to clear runtime slot leases")?;
        super::work_orders::settle_removed_handed_work(&transaction, |_| true)?;
        let invalid_rows = transaction
            .execute("DELETE FROM runtime_invalid_slot_leases", [])
            .context("failed to clear invalid runtime slot leases")?;
        let session_rows = transaction
            .execute("DELETE FROM runtime_session_details", [])
            .context("failed to clear runtime session details")?;
        let queue_rows = transaction
            .execute("DELETE FROM runtime_distributor_queue", [])
            .context("failed to clear runtime distributor queue")?;
        let dispatch_command_rows = transaction
            .execute("DELETE FROM runtime_dispatch_commands", [])
            .context("failed to clear runtime dispatch commands")?;
        let claim_rows = transaction
            .execute(
                "DELETE FROM runtime_claims
                 WHERE claim_kind IN (?1, ?2)",
                params![DISTRIBUTOR_QUEUE_CLAIM_KIND, "official-refresh"],
            )
            .context("failed to clear parallel runtime claims")?;
        append_runtime_event(
            &transaction,
            "parallel_runtime_reset",
            "parallel_runtime",
            "pool",
            &format!(
                "parallel runtime reset / leases: {slot_rows} / invalid: {invalid_rows} / sessions: {session_rows} / queue: {queue_rows} / dispatch_commands: {dispatch_command_rows} / claims: {claim_rows} / dispatch_blocks_preserved: {dispatch_block_rows} / reason: {reason}"
            ),
            "{}",
        )?;
        transaction
            .commit()
            .context("failed to commit parallel runtime reset transaction")?;

        Ok(())
    }

    pub(crate) fn clear_parallel_runtime_projections_for_tasks(
        workspace_dir: &str,
        task_ids: &[String],
        reason: &str,
    ) -> Result<()> {
        let task_ids = task_ids
            .iter()
            .map(|task_id| task_id.trim())
            .filter(|task_id| !task_id.is_empty())
            .collect::<BTreeSet<_>>();
        if task_ids.is_empty() {
            return Ok(());
        }

        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open parallel runtime task cleanup transaction")?;
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;

        let mut lease_rows = 0;
        let mut invalid_rows = 0;
        let mut session_rows = 0;
        let mut dispatch_block_rows = 0;
        let mut queue_rows = 0;
        let mut claim_rows = 0;
        for task_id in &task_ids {
            let task_id = *task_id;
            let slot_ids = runtime_slot_ids_for_task(&transaction, task_id)?;
            let queue_item_ids = runtime_queue_item_ids_for_task(&transaction, task_id)?;
            lease_rows += transaction
                .execute(
                    "DELETE FROM runtime_slot_leases
                     WHERE json_extract(content, '$.task_id') = ?1",
                    params![task_id],
                )
                .with_context(|| format!("failed to clear runtime slot leases for `{task_id}`"))?;
            for slot_id in slot_ids {
                invalid_rows += transaction
                    .execute(
                        "DELETE FROM runtime_invalid_slot_leases WHERE slot_id = ?1",
                        params![slot_id],
                    )
                    .with_context(|| {
                        format!("failed to clear invalid runtime slot lease `{slot_id}`")
                    })?;
            }
            session_rows += transaction
                .execute(
                    "DELETE FROM runtime_session_details
                     WHERE json_extract(content, '$.task_id') = ?1",
                    params![task_id],
                )
                .with_context(|| {
                    format!("failed to clear runtime session details for `{task_id}`")
                })?;
            dispatch_block_rows += transaction
                .execute(
                    "DELETE FROM runtime_task_dispatch_blocks WHERE task_id = ?1",
                    params![task_id],
                )
                .with_context(|| {
                    format!("failed to clear runtime task dispatch blocks for `{task_id}`")
                })?;
            queue_rows += transaction
                .execute(
                    "DELETE FROM runtime_distributor_queue
                     WHERE json_extract(content, '$.task_id') = ?1",
                    params![task_id],
                )
                .with_context(|| {
                    format!("failed to clear runtime distributor queue records for `{task_id}`")
                })?;
            for queue_item_id in queue_item_ids {
                claim_rows += transaction
                    .execute(
                        "DELETE FROM runtime_claims
                         WHERE claim_kind = ?1
                           AND scope_key = ?2",
                        params![DISTRIBUTOR_QUEUE_CLAIM_KIND, queue_item_id],
                    )
                    .with_context(|| {
                        format!("failed to clear runtime queue claim `{queue_item_id}`")
                    })?;
            }
        }

        append_runtime_event(
            &transaction,
            "parallel_runtime_task_cleanup",
            "parallel_runtime",
            "task_delete",
            &format!(
                "parallel runtime task cleanup / tasks: {} / leases: {lease_rows} / invalid: {invalid_rows} / sessions: {session_rows} / dispatch_blocks: {dispatch_block_rows} / queue: {queue_rows} / claims: {claim_rows} / reason: {reason}",
                task_ids.len()
            ),
            &serde_json::to_string(&task_ids.into_iter().collect::<Vec<_>>())
                .context("failed to serialize runtime task cleanup event payload")?,
        )?;
        transaction
            .commit()
            .context("failed to commit parallel runtime task cleanup transaction")?;

        Ok(())
    }

    pub(crate) fn apply_parallel_pool_reset_report(
        workspace_dir: &str,
        report: &ParallelModePoolResetReport,
    ) -> Result<()> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open parallel pool reset report transaction")?;
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        let dispatch_block_rows = preserve_failed_start_dispatch_blocks(&transaction)
            .context("failed to preserve failed-start dispatch blocks before pool reset report")?;

        let reset_slot_ids = report.succeeded_reset_slot_ids();
        let mut lease_rows = 0;
        let mut invalid_rows = 0;
        let mut session_rows = 0;
        let mut queue_rows = 0;
        let mut dispatch_command_rows = 0;
        let mut claim_rows = 0;

        for slot_id in &reset_slot_ids {
            lease_rows += transaction
                .execute(
                    "DELETE FROM runtime_slot_leases WHERE slot_id = ?1",
                    params![slot_id],
                )
                .with_context(|| format!("failed to clear reset slot lease `{slot_id}`"))?;
            invalid_rows += transaction
                .execute(
                    "DELETE FROM runtime_invalid_slot_leases WHERE slot_id = ?1",
                    params![slot_id],
                )
                .with_context(|| format!("failed to clear invalid reset slot lease `{slot_id}`"))?;
        }

        super::work_orders::settle_removed_handed_work(&transaction, |key| {
            report
                .reset_session_keys
                .iter()
                .chain(&report.reset_queue_item_ids)
                .any(|removed| removed == key)
        })?;

        for session_key in &report.reset_session_keys {
            session_rows += transaction
                .execute(
                    "DELETE FROM runtime_session_details WHERE session_key = ?1",
                    params![session_key],
                )
                .with_context(|| format!("failed to clear reset session detail `{session_key}`"))?;
        }

        for queue_item_id in &report.reset_queue_item_ids {
            queue_rows += transaction
                .execute(
                    "DELETE FROM runtime_distributor_queue WHERE queue_item_id = ?1",
                    params![queue_item_id],
                )
                .with_context(|| {
                    format!("failed to clear reset distributor queue item `{queue_item_id}`")
                })?;
            claim_rows += transaction
                .execute(
                    "DELETE FROM runtime_claims
                     WHERE claim_kind = ?1
                       AND scope_key = ?2",
                    params![DISTRIBUTOR_QUEUE_CLAIM_KIND, queue_item_id],
                )
                .with_context(|| {
                    format!("failed to clear reset distributor claim `{queue_item_id}`")
                })?;
        }

        for command_id in &report.reset_dispatch_command_ids {
            dispatch_command_rows += transaction
                .execute(
                    "DELETE FROM runtime_dispatch_commands WHERE command_id = ?1",
                    params![command_id],
                )
                .with_context(|| {
                    format!("failed to clear reset runtime dispatch command `{command_id}`")
                })?;
        }

        append_runtime_event(
            &transaction,
            "parallel_pool_reset_report_applied",
            "parallel_runtime",
            report.run_id.as_str(),
            &format!(
                "parallel pool reset report applied / reset_slots: {} / live_blockers: {} / failures: {} / leases: {lease_rows} / invalid: {invalid_rows} / sessions: {session_rows} / queue: {queue_rows} / dispatch_commands: {dispatch_command_rows} / claims: {claim_rows} / dispatch_blocks_preserved: {dispatch_block_rows}",
                reset_slot_ids.len(),
                report.live_blocker_count(),
                report.failed_reset_count()
            ),
            &serde_json::to_string(report)
                .context("failed to serialize parallel pool reset report event payload")?,
        )?;
        transaction
            .commit()
            .context("failed to commit parallel pool reset report transaction")?;

        Ok(())
    }

    // parallel agent session의 상세 상태를 runtime projection에 저장한다.
    // session_key 단위로 최신 row를 유지하고, slot_id는 어떤 slot에서 실행 중인 session인지 빠르게 필터링하는 색인 역할을 한다.
    pub fn upsert_runtime_session_detail(
        // session detail row를 저장할 authority DB를 찾는 workspace 경로이다.
        workspace_dir: &str,
        // domain이 만든 session 상태 snapshot이다. adapter는 이 값을 JSON으로 저장하고 다시 복원한다.
        detail: &ParallelModeAgentSessionDetailSnapshot,
    ) -> Result<()> {
        // workspace 경계를 DB 위치로 바꿔 같은 실행군의 runtime projection을 한 파일에 모은다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // session row upsert와 event append를 원자적으로 처리하기 위해 connection을 mutable로 연다.
        let mut connection = open_authority_connection(&location)?;

        // content column에는 전체 snapshot을 JSON으로 담는다.
        // 개별 column은 조회/정렬에 필요한 최소 필드이고, 나머지 상세 내용은 JSON이 원본 구조를 보존한다.
        let payload_json = serde_json::to_string(detail)
            .context("failed to serialize runtime session detail projection")?;
        // current row와 event log가 서로 다른 상태를 가리키지 않도록 같은 트랜잭션에 넣는다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime session detail transaction")?;
        ensure_task_not_retired(&transaction, &detail.task_id, "session detail")?;
        // runtime projection 변경이므로 claim용 metadata가 아니라 projection용 metadata를 갱신한다.
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        // session_key가 같은 row는 업데이트해 한 session의 최신 상태만 남긴다.
        // slot 이동이나 상태 변화가 생기면 slot_id, updated_at, content가 함께 새 snapshot으로 교체된다.
        transaction
            .execute(
                "INSERT INTO runtime_session_details (session_key, slot_id, updated_at, content)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(session_key) DO UPDATE
                 SET slot_id = excluded.slot_id,
                     updated_at = excluded.updated_at,
                     content = excluded.content",
                params![
                    detail.session_key,
                    detail.slot_id,
                    detail.updated_at,
                    payload_json
                ],
            )
            .with_context(|| {
                format!(
                    "failed to persist runtime session detail `{}`",
                    detail.session_key
                )
            })?;
        // current row만 보면 이전 상태 전이를 알 수 없으므로 upsert 이벤트를 남긴다.
        // event payload도 같은 snapshot JSON을 담아 나중에 진단할 때 당시 값을 재현할 수 있다.
        append_runtime_event(
            &transaction,
            "session_detail_upsert",
            "session_detail",
            &detail.session_key,
            &format!(
                "runtime session detail stored / session: {} / state: {}",
                detail.session_key, detail.state_label
            ),
            &serde_json::to_string(detail)
                .context("failed to serialize runtime session detail event payload")?,
        )?;
        // commit이 성공해야 snapshot loader가 session row와 event를 함께 관찰한다.
        transaction
            .commit()
            .context("failed to commit runtime session detail transaction")?;

        Ok(())
    }

    pub(crate) fn upsert_runtime_task_dispatch_block(
        workspace_dir: &str,
        block: &ParallelModeTaskDispatchBlockSnapshot,
    ) -> Result<()> {
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let payload_json = serde_json::to_string(block)
            .context("failed to serialize runtime task dispatch block projection")?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime task dispatch block transaction")?;
        ensure_task_not_retired(&transaction, &block.task_id, "task dispatch block")?;
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        let changed_rows = transaction
            .execute(
                "INSERT INTO runtime_task_dispatch_blocks
                    (task_id, reason, task_updated_at, blocked_at, content)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(task_id) DO UPDATE
                 SET reason = excluded.reason,
                     task_updated_at = excluded.task_updated_at,
                     blocked_at = excluded.blocked_at,
                     content = excluded.content
                 WHERE excluded.blocked_at >= runtime_task_dispatch_blocks.blocked_at",
                params![
                    block.task_id,
                    block.reason.label(),
                    block.task_updated_at,
                    block.blocked_at,
                    payload_json
                ],
            )
            .with_context(|| {
                format!(
                    "failed to persist runtime task dispatch block `{}`",
                    block.task_id
                )
            })?;
        if block.reason
            == crate::domain::parallel_mode::ParallelModeDispatchBlockReason::StartupFailedUntilTaskChanges
        {
            super::work_orders::settle_handed_work(
                &transaction,
                &block.task_id,
                &HandedWorkState::Failed {
                    reason: HandedWorkFailure::StartupFailed,
                },
            )?;
        }
        if changed_rows > 0 {
            append_runtime_event(
                &transaction,
                "task_dispatch_block_upsert",
                "task_dispatch_block",
                &block.task_id,
                &format!(
                    "runtime task dispatch block stored / task: {} / reason: {}",
                    block.task_id,
                    block.reason.label()
                ),
                &payload_json,
            )?;
        }
        transaction
            .commit()
            .context("failed to commit runtime task dispatch block transaction")?;
        Ok(())
    }

    pub fn compare_and_swap_runtime_distributor_queue_record(
        workspace_dir: &str,
        expected: &PlanningAuthorityDistributorQueueRecord,
        replacement: &PlanningAuthorityDistributorQueueRecord,
    ) -> Result<bool> {
        if expected.queue_item_id != replacement.queue_item_id
            || expected.task_id != replacement.task_id
            || expected.session_key != replacement.session_key
        {
            anyhow::bail!("distributor compare-and-swap must preserve queue ownership");
        }
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        let mut connection = open_authority_connection(&location)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_task_not_retired(
            &transaction,
            &replacement.task_id,
            "distributor queue rearm",
        )?;
        let replacement = &super::task_evidence::protect_queue_evidence(&transaction, replacement)?;
        clear_stale_runtime_claim(
            &transaction,
            DISTRIBUTOR_QUEUE_CLAIM_KIND,
            &replacement.queue_item_id,
        )?;
        let expected_json = serde_json::to_string(expected)?;
        let replacement_json = serde_json::to_string(replacement)?;
        let changed = transaction
            .execute(
                "UPDATE runtime_distributor_queue
             SET session_key = ?2, queue_state = ?3, enqueued_at = ?4, updated_at = ?5, content = ?6
             WHERE queue_item_id = ?1 AND content = ?7
             AND NOT EXISTS (
                 SELECT 1 FROM runtime_claims WHERE claim_kind = ?8 AND scope_key = ?1
             )",
                params![
                    replacement.queue_item_id,
                    replacement.session_key,
                    replacement.queue_state.label(),
                    replacement.enqueued_at,
                    replacement.updated_at,
                    replacement_json,
                    expected_json,
                    DISTRIBUTOR_QUEUE_CLAIM_KIND,
                ],
            )
            .context("failed to compare and swap distributor queue record")?;
        if changed == 0 {
            return Ok(false);
        }
        super::work_orders::settle_handed_pull(&transaction, replacement)?;
        super::work_orders::link_validation_source_in_transaction(
            &transaction,
            &replacement.queue_item_id,
            &replacement.task_id,
        )?;
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        append_runtime_event(
            &transaction,
            "distributor_queue_rearmed",
            "distributor_queue",
            &replacement.queue_item_id,
            "current work-order permit rearmed a waiting task",
            &replacement_json,
        )?;
        transaction
            .commit()
            .context("failed to commit distributor queue rearm")?;
        Ok(true)
    }

    // distributor queue의 현재 item 상태를 runtime projection에 저장한다.
    // queue_item_id 단위로 최신 row를 유지하고, queue_state column은 UI/worker가 JSON을 열지 않고도 상태별로 볼 수 있게 한다.
    pub fn upsert_runtime_distributor_queue_record(
        // distributor queue projection을 저장할 authority DB를 찾는 workspace 경로이다.
        workspace_dir: &str,
        // application port에서 정의한 queue item snapshot이다.
        // 이 adapter는 port 타입을 DB row와 JSON content로 매핑한다.
        record: &PlanningAuthorityDistributorQueueRecord,
    ) -> Result<()> {
        // workspace를 실제 authority DB 위치로 변환해 queue 상태를 같은 저장소에 모은다.
        let location = Self::resolve_authority_location_from_workspace(workspace_dir)?;
        // row upsert와 event append를 하나의 트랜잭션으로 묶기 위해 mutable connection을 연다.
        let mut connection = open_authority_connection(&location)?;

        // 이 트랜잭션 안에서 current queue row와 event log가 같은 record를 기준으로 갱신된다.
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .context("failed to open runtime distributor queue transaction")?;
        ensure_task_not_retired(&transaction, &record.task_id, "distributor queue record")?;
        let record = &super::task_evidence::protect_queue_evidence(&transaction, record)
            .with_context(|| {
                format!(
                    "failed to persist runtime distributor queue record `{}`",
                    record.queue_item_id
                )
            })?;
        let payload_json = serde_json::to_string(record)
            .context("failed to serialize runtime distributor queue projection")?;
        super::work_orders::link_validation_source_in_transaction(
            &transaction,
            &record.queue_item_id,
            &record.task_id,
        )?;
        super::work_orders::settle_handed_pull(&transaction, record)?;
        // projection 변경 시각을 갱신해 외부 polling이 queue snapshot을 다시 읽을 수 있게 한다.
        upsert_authority_metadata(&transaction, &location, "last_runtime_projection_at")?;
        // queue_item_id가 같은 row는 최신 상태로 덮어쓴다.
        // session_key와 queue_state를 column으로 둬 session별/상태별 queue 목록을 만들 때 JSON 파싱을 피한다.
        transaction
            .execute(
                "INSERT INTO runtime_distributor_queue
                 (queue_item_id, session_key, queue_state, enqueued_at, updated_at, content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(queue_item_id) DO UPDATE
                 SET session_key = excluded.session_key,
                     queue_state = excluded.queue_state,
                     enqueued_at = excluded.enqueued_at,
                     updated_at = excluded.updated_at,
                     content = excluded.content",
                params![
                    record.queue_item_id,
                    record.session_key,
                    record.queue_state.label(),
                    record.enqueued_at,
                    record.updated_at,
                    payload_json
                ],
            )
            .with_context(|| {
                format!(
                    "failed to persist runtime distributor queue record `{}`",
                    record.queue_item_id
                )
            })?;
        // queue row는 최신 상태만 남으므로, 상태 전이를 추적할 이벤트를 같이 기록한다.
        append_runtime_event(
            &transaction,
            "distributor_queue_upsert",
            "distributor_queue",
            &record.queue_item_id,
            &format!(
                "runtime distributor queue stored / item: {} / state: {}",
                record.queue_item_id,
                record.queue_state.label()
            ),
            &serde_json::to_string(record)
                .context("failed to serialize runtime distributor queue event payload")?,
        )?;
        // commit 후 queue snapshot과 event stream이 같은 upsert 결과를 보여준다.
        transaction
            .commit()
            .context("failed to commit runtime distributor queue transaction")?;

        Ok(())
    }
}

fn sqlite_count(value: Option<i64>) -> rusqlite::Result<usize> {
    usize::try_from(value.unwrap_or(0)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Integer,
            Box::new(error),
        )
    })
}

fn decode_pr_validation_authority_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<PrValidationAuthorityRecordSnapshot> {
    let record_key = row.get::<_, String>(0)?;
    let content = row.get::<_, String>(2)?;
    let record = serde_json::from_str::<PrValidationRecord>(&content).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(error))
    })?;
    if record.key().as_str() != record_key {
        return Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "PR validation row key does not match its content",
            )),
        ));
    }
    let stored_terminal_rank = row.get::<_, i64>(10)?;
    let expected_terminal_rank = i64::from(matches!(
        record.phase(),
        PrValidationPhase::Settled | PrValidationPhase::Blocked | PrValidationPhase::Failed
    ));
    if stored_terminal_rank != expected_terminal_rank {
        return Err(rusqlite::Error::FromSqlConversionFailure(
            10,
            rusqlite::types::Type::Integer,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "PR validation row phase projection is inconsistent",
            )),
        ));
    }
    let last_error_class = row
        .get::<_, Option<String>>(7)?
        .map(|value| {
            PrValidationPollErrorClass::parse(&value).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    7,
                    rusqlite::types::Type::Text,
                    Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, error)),
                )
            })
        })
        .transpose()?;
    let poll_attempt = u64::try_from(row.get::<_, i64>(5)?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            5,
            rusqlite::types::Type::Integer,
            Box::new(error),
        )
    })?;
    let consecutive_error_count = u32::try_from(row.get::<_, i64>(6)?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Integer,
            Box::new(error),
        )
    })?;
    let rate_limit_remaining = row
        .get::<_, Option<i64>>(8)?
        .map(|value| {
            u64::try_from(value).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    8,
                    rusqlite::types::Type::Integer,
                    Box::new(error),
                )
            })
        })
        .transpose()?;
    Ok(PrValidationAuthorityRecordSnapshot {
        record,
        updated_at: row.get(1)?,
        last_polled_at: row.get(3)?,
        next_poll_at: row.get(4)?,
        poll_attempt,
        consecutive_error_count,
        last_error_class,
        rate_limit_remaining,
        rate_limit_reset_at: row.get(9)?,
        operator_paused: row.get::<_, i64>(11)? != 0,
        operator_acknowledged_at: row.get(12)?,
        last_operator_command_id: row.get(13)?,
    })
}

fn pr_validation_page_position(
    snapshot: &PrValidationAuthorityRecordSnapshot,
) -> PrValidationAuthorityPagePosition {
    PrValidationAuthorityPagePosition {
        terminal_rank: u8::from(matches!(
            snapshot.record.phase(),
            PrValidationPhase::Settled | PrValidationPhase::Blocked | PrValidationPhase::Failed
        )),
        updated_at: snapshot.updated_at.clone(),
        record_key: snapshot.record.key().as_str().to_string(),
    }
}

fn read_runtime_pr_validation_revision(connection: &Connection) -> Result<i64> {
    connection
        .query_row(
            "SELECT COALESCE(MAX(sequence), 0)
             FROM runtime_events
             WHERE projection_kind = 'pr_validation'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .context("failed to read PR validation board revision")
}

// runtime projection 테이블들을 한 번씩 읽어 application port가 요구하는 snapshot 구조로 조립한다.
// 저장 함수들은 table별 current row를 유지하고, 이 함수는 그 row들을 domain/application 타입으로 되돌리는 반대편이다.
pub(super) fn load_runtime_projection_snapshot(
    // 호출자가 이미 authority DB를 열어 전달한다. 이 helper는 위치 해석을 모르고 row 조립에만 집중한다.
    connection: &Connection,
) -> Result<PlanningAuthorityRuntimeProjectionSnapshot> {
    // slot lease는 slot_id로 바로 찾는 current map이 필요하므로 BTreeMap에 담는다.
    // BTreeMap은 key 정렬을 보장해 snapshot 출력과 테스트 결과가 안정적이다.
    let mut slot_leases = BTreeMap::new();
    // invalid slot은 중복 없는 id 집합이면 충분하고, BTreeSet은 정렬된 집합으로 직렬화/표시 순서를 고정한다.
    let mut invalid_slot_leases = BTreeSet::new();
    // session detail은 SQL의 updated_at DESC 순서를 유지해야 하므로 Vec에 push한다.
    let mut session_details = Vec::new();
    // task dispatch block은 pool reset과 별도로 유지되는 orchestrator read model이다.
    let mut task_dispatch_blocks = Vec::new();
    // distributor queue도 enqueued_at 순서가 의미 있으므로 Vec 순서를 그대로 snapshot 순서로 사용한다.
    let mut distributor_queue_records = Vec::new();
    // dispatch commands는 orchestrator scheduler가 durable하게 소비할 명령 큐이다.
    let mut dispatch_commands = Vec::new();
    // runtime event feed는 operator가 최근 전이를 볼 수 있게 최신 sequence부터 제한된 개수만 싣는다.
    let mut runtime_events = Vec::new();

    // slot lease 테이블에서 id와 JSON content만 읽는다.
    // updated_at은 저장 시각으로는 유용하지만 domain snapshot은 JSON content 안의 값을 기준으로 복원된다.
    let mut slot_statement = connection
        .prepare("SELECT slot_id, content FROM runtime_slot_leases ORDER BY slot_id")
        .context("failed to read runtime slot leases")?;
    // rusqlite의 `query_map`은 각 row를 Rust tuple로 바꾸는 iterator를 만든다.
    // 여기서는 아직 JSON 파싱을 하지 않고 DB column decode 실패와 content parse 실패를 분리한다.
    let slot_rows = slot_statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate runtime slot leases")?;
    // 각 row의 content를 원래 저장했던 `ParallelModeSlotLeaseSnapshot`으로 복원해 slot_id map에 넣는다.
    // row의 slot_id를 key로 쓰면 content 내부 id가 잘못됐을 때도 어느 DB row가 문제인지 오류 context에 남길 수 있다.
    for row in slot_rows {
        let (slot_id, content) = row.context("failed to decode runtime slot lease row")?;
        let lease = serde_json::from_str::<ParallelModeSlotLeaseSnapshot>(&content)
            .with_context(|| format!("failed to deserialize runtime slot lease `{slot_id}`"))?;
        slot_leases.insert(slot_id, lease);
    }

    // invalid slot lease 테이블은 slot_id 자체가 payload이다.
    // 별도 JSON을 열 필요 없이 id 집합만 snapshot에 실어 현재 lease와 함께 해석하게 한다.
    let mut invalid_slot_statement = connection
        .prepare("SELECT slot_id FROM runtime_invalid_slot_leases ORDER BY slot_id")
        .context("failed to read invalid runtime slot leases")?;
    // 단일 column row를 문자열 iterator로 바꾸고, 아래 loop에서 BTreeSet에 누적한다.
    let invalid_slot_rows = invalid_slot_statement
        .query_map([], |row| row.get::<_, String>(0))
        .context("failed to iterate invalid runtime slot leases")?;
    // BTreeSet 삽입은 중복을 자연스럽게 제거한다.
    // DB 스키마가 중복을 막더라도 snapshot 타입의 의미를 여기서 한 번 더 분명히 한다.
    for row in invalid_slot_rows {
        invalid_slot_leases.insert(row.context("failed to decode invalid runtime slot row")?);
    }

    // session detail은 최근 업데이트된 session을 먼저 보여주기 위해 updated_at 내림차순으로 읽는다.
    // 같은 시각이면 session_key 오름차순으로 tie-break해 화면/테스트 순서를 안정화한다.
    let mut session_statement = connection
        .prepare(
            "SELECT session_key, content
             FROM runtime_session_details
             ORDER BY updated_at DESC, session_key ASC",
        )
        .context("failed to read runtime session details")?;
    // session_key와 content를 함께 읽어 JSON 파싱 실패 시 어떤 session row가 깨졌는지 알려준다.
    let session_rows = session_statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate runtime session details")?;
    // SQL이 정한 순서대로 Vec에 push하므로 snapshot consumer는 별도 정렬 없이 그대로 표시할 수 있다.
    for row in session_rows {
        let (session_key, content) = row.context("failed to decode runtime session detail row")?;
        session_details.push(
            // 저장 시 JSON으로 보존한 전체 session snapshot을 domain 타입으로 되돌린다.
            serde_json::from_str::<ParallelModeAgentSessionDetailSnapshot>(&content).with_context(
                // session_key를 캡처해 오류 메시지에 넣으면 깨진 row를 바로 찾을 수 있다.
                || format!("failed to deserialize runtime session detail `{session_key}`"),
            )?,
        );
    }

    let mut block_statement = connection
        .prepare(
            "SELECT task_id, content
             FROM runtime_task_dispatch_blocks
             ORDER BY blocked_at DESC, task_id ASC",
        )
        .context("failed to read runtime task dispatch blocks")?;
    let block_rows = block_statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate runtime task dispatch blocks")?;
    for row in block_rows {
        let (task_id, content) = row.context("failed to decode runtime task dispatch block row")?;
        task_dispatch_blocks.push(
            serde_json::from_str::<ParallelModeTaskDispatchBlockSnapshot>(&content).with_context(
                || format!("failed to deserialize runtime task dispatch block `{task_id}`"),
            )?,
        );
    }

    // distributor queue는 오래 들어온 item부터 처리/표시해야 하므로 enqueued_at 오름차순으로 읽는다.
    // 같은 enqueue 시각이면 queue_item_id로 tie-break한다.
    let mut queue_statement = connection
        .prepare(
            "SELECT queue_item_id, content
             FROM runtime_distributor_queue
             ORDER BY enqueued_at ASC, queue_item_id ASC",
        )
        .context("failed to read runtime distributor queue records")?;
    // queue_item_id와 content를 함께 읽어 decode와 deserialize 오류 위치를 분리한다.
    let queue_rows = queue_statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate runtime distributor queue records")?;
    // queue Vec의 순서는 SQL 처리 순서와 같다.
    // worker나 UI가 이 snapshot을 읽으면 먼저 enqueue된 item을 앞에서 보게 된다.
    for row in queue_rows {
        let (queue_item_id, content) =
            row.context("failed to decode runtime distributor queue row")?;
        distributor_queue_records.push(
            // 저장된 JSON을 application port record로 복원해 DB schema 바깥에는 port 타입만 보이게 한다.
            serde_json::from_str::<PlanningAuthorityDistributorQueueRecord>(&content)
                .with_context(|| {
                    format!(
                        "failed to deserialize runtime distributor queue record `{queue_item_id}`"
                    )
                })?,
        );
    }

    let mut dispatch_statement = connection
        .prepare(
            "SELECT command_id, content
             FROM runtime_dispatch_commands
             ORDER BY created_at ASC, command_id ASC",
        )
        .context("failed to read runtime dispatch commands")?;
    let dispatch_rows = dispatch_statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate runtime dispatch commands")?;
    for row in dispatch_rows {
        let (command_id, content) = row.context("failed to decode runtime dispatch command row")?;
        dispatch_commands.push(
            serde_json::from_str::<ParallelModeDispatchCommandSnapshot>(&content).with_context(
                || format!("failed to deserialize runtime dispatch command `{command_id}`"),
            )?,
        );
    }

    let mut event_statement = connection
        .prepare(
            "SELECT sequence,
                    event_kind,
                    projection_kind,
                    projection_key,
                    observed_planning_revision,
                    summary,
                    recorded_at
             FROM runtime_events
             ORDER BY sequence DESC
             LIMIT ?1",
        )
        .context("failed to read runtime event feed")?;
    let event_rows = event_statement
        .query_map(params![RUNTIME_EVENT_FEED_LIMIT], |row| {
            Ok(PlanningAuthorityRuntimeEventRecord::new(
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .context("failed to iterate runtime event feed")?;
    for row in event_rows {
        runtime_events.push(row.context("failed to decode runtime event row")?);
    }

    // current projection과 최근 event feed를 하나의 snapshot으로 묶어 application service가 DB를 몰라도 런타임 상태를 읽게 한다.
    Ok(PlanningAuthorityRuntimeProjectionSnapshot {
        slot_leases,
        invalid_slot_leases,
        session_details,
        task_dispatch_blocks,
        distributor_queue_records,
        dispatch_commands,
        runtime_events,
    })
}

fn load_runtime_event_log_snapshot(
    connection: &Connection,
    request: &ParallelModeRuntimeEventLogRequest,
) -> Result<ParallelModeRuntimeEventsSnapshot> {
    let event_cursor = read_metadata_i64_connection(connection, "runtime_event_sequence")?;
    let projection_kind = request.projection_kind.as_deref();
    let projection_key = request.projection_key.as_deref();
    let after_sequence = request.after_sequence;
    let total_event_count = connection
        .query_row(
            "SELECT COUNT(*)
             FROM runtime_events
             WHERE (?1 IS NULL OR projection_kind = ?1)
               AND (?2 IS NULL OR projection_key = ?2)
               AND (?3 IS NULL OR sequence > ?3)",
            params![projection_kind, projection_key, after_sequence],
            |row| row.get::<_, i64>(0),
        )
        .context("failed to count runtime events")?;
    let limit = request.bounded_limit() as i64;
    let page_query = if after_sequence.is_some() {
        "SELECT sequence, event_kind, projection_kind, projection_key,
                observed_planning_revision, summary, payload_json, recorded_at
         FROM (
             SELECT sequence, event_kind, projection_kind, projection_key,
                    observed_planning_revision, summary, payload_json, recorded_at
             FROM runtime_events
             WHERE (?1 IS NULL OR projection_kind = ?1)
               AND (?2 IS NULL OR projection_key = ?2)
               AND sequence > ?3
             ORDER BY sequence ASC
             LIMIT ?4
         ) AS oldest_unseen
         ORDER BY sequence DESC"
    } else {
        "SELECT sequence, event_kind, projection_kind, projection_key,
                observed_planning_revision, summary, payload_json, recorded_at
         FROM runtime_events
         WHERE (?1 IS NULL OR projection_kind = ?1)
           AND (?2 IS NULL OR projection_key = ?2)
         ORDER BY sequence DESC
         LIMIT ?4"
    };
    let mut statement = connection
        .prepare(page_query)
        .context("failed to read runtime events")?;
    let rows = statement
        .query_map(
            params![projection_kind, projection_key, after_sequence, limit],
            decode_runtime_event_entry,
        )
        .context("failed to iterate runtime events")?;

    let mut entries = Vec::new();
    for row in rows {
        entries.push(row.context("failed to decode runtime event row")?);
    }
    if event_cursor.is_some_and(|cursor| entries.iter().any(|entry| entry.sequence > cursor)) {
        anyhow::bail!("runtime event rows exceeded the authority cursor in one read snapshot");
    }

    let total_event_count = total_event_count.max(0) as usize;
    let empty_state = if total_event_count > 0 && limit == 0 {
        "runtime events hidden by request limit"
    } else {
        "no runtime events captured yet"
    };
    Ok(
        ParallelModeRuntimeEventsSnapshot::new(entries, total_event_count, empty_state)
            .with_event_cursor(event_cursor),
    )
}

fn decode_runtime_event_entry(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<ParallelModeRuntimeEventEntry> {
    let event_kind = row.get::<_, String>(1)?;
    let projection_kind = row.get::<_, String>(2)?;
    let payload_json = row.get::<_, String>(6)?;
    let mut entry = ParallelModeRuntimeEventEntry::new(
        row.get::<_, i64>(0)?,
        event_kind,
        projection_kind.clone(),
        row.get::<_, String>(3)?,
        row.get::<_, i64>(4)?,
        row.get::<_, String>(5)?,
        row.get::<_, String>(7)?,
    );
    if projection_kind == "pr_validation" {
        entry.severity = pr_validation_runtime_event_severity(&payload_json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, error)),
            )
        })?;
    }
    Ok(entry)
}

fn pr_validation_runtime_event_severity(
    payload_json: &str,
) -> std::result::Result<ParallelModeRuntimeEventSeverity, String> {
    let payload = serde_json::from_str::<serde_json::Value>(payload_json)
        .map_err(|error| format!("invalid semantic PR validation event payload: {error}"))?;
    let phase = payload
        .get("phase")
        .filter(|value| !value.is_null())
        .cloned()
        .map(serde_json::from_value::<PrValidationPhase>)
        .transpose()
        .map_err(|error| format!("invalid semantic PR validation event phase: {error}"))?;
    let error_class = payload
        .get("error_class")
        .filter(|value| !value.is_null())
        .cloned()
        .map(serde_json::from_value::<PrValidationPollErrorClass>)
        .transpose()
        .map_err(|error| format!("invalid semantic PR validation event error class: {error}"))?;

    if matches!(
        error_class,
        Some(
            PrValidationPollErrorClass::AuthenticationBlocked
                | PrValidationPollErrorClass::PolicyBlocked
                | PrValidationPollErrorClass::IdentityFailed
                | PrValidationPollErrorClass::IntegrityFailed
        )
    ) || matches!(
        phase,
        Some(PrValidationPhase::Blocked | PrValidationPhase::Failed)
    ) {
        Ok(ParallelModeRuntimeEventSeverity::Danger)
    } else if matches!(
        error_class,
        Some(
            PrValidationPollErrorClass::RetryableProvider
                | PrValidationPollErrorClass::AdmissionRetryable
        )
    ) || matches!(
        phase,
        Some(PrValidationPhase::RemediationQueued | PrValidationPhase::RemediationRunning)
    ) {
        Ok(ParallelModeRuntimeEventSeverity::Warning)
    } else if phase == Some(PrValidationPhase::Settled) {
        Ok(ParallelModeRuntimeEventSeverity::Success)
    } else {
        Ok(ParallelModeRuntimeEventSeverity::Info)
    }
}

fn preserve_failed_start_dispatch_blocks(transaction: &Transaction<'_>) -> Result<usize> {
    let mut preserved_rows = 0;
    let mut statement = transaction
        .prepare("SELECT session_key, content FROM runtime_session_details")
        .context("failed to read session details before runtime reset")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate session details before runtime reset")?;

    for row in rows {
        let (session_key, content) =
            row.context("failed to decode session detail before runtime reset")?;
        let detail = serde_json::from_str::<ParallelModeAgentSessionDetailSnapshot>(&content)
            .with_context(|| {
                format!("failed to deserialize session detail `{session_key}` before reset")
            })?;
        if !is_failed_start_session_detail(&detail) {
            continue;
        }
        let block = ParallelModeTaskDispatchBlockSnapshot::new(
            detail.task_id.clone(),
            String::new(),
            detail.updated_at.clone(),
            crate::domain::parallel_mode::ParallelModeDispatchBlockReason::StartupFailedUntilTaskChanges,
        );
        let payload_json = serde_json::to_string(&block)
            .context("failed to serialize preserved task dispatch block")?;
        let changed_rows = transaction
            .execute(
                "INSERT INTO runtime_task_dispatch_blocks
                    (task_id, reason, task_updated_at, blocked_at, content)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(task_id) DO UPDATE
                 SET reason = excluded.reason,
                     task_updated_at = excluded.task_updated_at,
                     blocked_at = excluded.blocked_at,
                     content = excluded.content
                 WHERE excluded.blocked_at >= runtime_task_dispatch_blocks.blocked_at",
                params![
                    block.task_id,
                    block.reason.label(),
                    block.task_updated_at,
                    block.blocked_at,
                    payload_json
                ],
            )
            .with_context(|| {
                format!(
                    "failed to preserve failed-start task dispatch block `{}`",
                    detail.task_id
                )
            })?;
        preserved_rows += changed_rows;
    }

    Ok(preserved_rows)
}

fn runtime_slot_ids_for_task(transaction: &Transaction<'_>, task_id: &str) -> Result<Vec<String>> {
    let mut statement = transaction
        .prepare(
            "SELECT slot_id
             FROM runtime_slot_leases
             WHERE json_extract(content, '$.task_id') = ?1",
        )
        .context("failed to read runtime slot ids for task cleanup")?;
    let rows = statement
        .query_map(params![task_id], |row| row.get::<_, String>(0))
        .with_context(|| format!("failed to iterate runtime slot ids for `{task_id}`"))?;
    let mut slot_ids = Vec::new();
    for row in rows {
        slot_ids.push(
            row.with_context(|| format!("failed to decode runtime slot id for `{task_id}`"))?,
        );
    }
    Ok(slot_ids)
}

fn runtime_queue_item_ids_for_task(
    transaction: &Transaction<'_>,
    task_id: &str,
) -> Result<Vec<String>> {
    let mut statement = transaction
        .prepare(
            "SELECT queue_item_id
             FROM runtime_distributor_queue
             WHERE json_extract(content, '$.task_id') = ?1",
        )
        .context("failed to read runtime distributor queue ids for task cleanup")?;
    let rows = statement
        .query_map(params![task_id], |row| row.get::<_, String>(0))
        .with_context(|| {
            format!("failed to iterate runtime distributor queue ids for `{task_id}`")
        })?;
    let mut queue_item_ids = Vec::new();
    for row in rows {
        queue_item_ids.push(row.with_context(|| {
            format!("failed to decode runtime distributor queue id for `{task_id}`")
        })?);
    }
    Ok(queue_item_ids)
}

fn is_failed_start_session_detail(detail: &ParallelModeAgentSessionDetailSnapshot) -> bool {
    detail.state_label == "failed"
        && detail.completion_state_label == "aborted"
        && detail
            .latest_summary
            .contains("launch failed before the session reached the running state")
}

// runtime projection의 current row 변경을 시간순 이벤트로 남긴다.
// 호출자는 이미 트랜잭션을 열어 두었고, 이 helper는 같은 트랜잭션 안에서 sequence 증가와 event insert를 함께 수행한다.
pub(super) fn append_runtime_event(
    // current projection row를 저장/삭제하는 트랜잭션이다. event만 따로 commit되지 않게 빌려 쓴다.
    transaction: &rusqlite::Transaction<'_>,
    // upsert/remove 같은 event 동작 종류이다.
    event_kind: &str,
    // slot_lease, session_detail, distributor_queue처럼 어떤 projection 영역의 이벤트인지 나타낸다.
    projection_kind: &str,
    // projection 영역 안에서 대상 row를 찾는 key이다. 예를 들면 slot_id나 session_key이다.
    projection_key: &str,
    // 사람이 로그를 훑을 때 바로 이해할 수 있는 짧은 설명이다.
    summary: &str,
    // 당시 projection payload를 JSON으로 보존해 current row가 나중에 덮여도 과거 값을 추적할 수 있게 한다.
    payload_json: &str,
) -> Result<()> {
    // runtime_event_sequence metadata는 이벤트 로그의 단조 증가 번호이다.
    // runtime_events 테이블의 recorded_at만으로는 동시 저장 순서를 완전히 설명하기 어려워 sequence를 따로 둔다.
    let sequence = read_metadata_i64(transaction, "runtime_event_sequence")?.unwrap_or(0) + 1;
    // 이벤트가 기록될 당시의 planning_revision을 같이 저장한다.
    // 나중에 런타임 변화가 어떤 planning authority 버전을 보고 일어났는지 연결하는 단서이다.
    let observed_planning_revision =
        read_metadata_i64(transaction, "planning_revision")?.unwrap_or(0);
    // 다음 이벤트가 같은 sequence를 쓰지 않도록 insert 전에 metadata를 갱신한다.
    // 같은 트랜잭션이므로 insert 실패 시 sequence 증가도 rollback된다.
    upsert_metadata(transaction, "runtime_event_sequence", &sequence.to_string())?;
    // 이벤트 row에는 정렬용 sequence, 대상 식별자, 사람이 읽는 summary, 원본 payload가 함께 들어간다.
    transaction
        .execute(
            "INSERT INTO runtime_events
             (sequence, event_kind, projection_kind, projection_key, observed_planning_revision, summary, payload_json, recorded_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                sequence,
                event_kind,
                projection_kind,
                projection_key,
                observed_planning_revision,
                summary,
                payload_json,
                // recorded_at은 사람이 보는 시간 축이고, sequence는 DB 안에서의 엄격한 순서 축이다.
                Utc::now().to_rfc3339()
            ],
        )
        .with_context(|| {
            format!(
                "failed to append runtime event `{event_kind}` for `{projection_kind}:{projection_key}`"
            )
        })?;
    // The newest row per projection kind survives so MAX(sequence) revisions never move backwards.
    transaction
        .execute(
            "DELETE FROM runtime_events
             WHERE sequence <= ?1
               AND sequence NOT IN (
                   SELECT MAX(sequence) FROM runtime_events GROUP BY projection_kind
               )",
            params![sequence - RETAINED_RUNTIME_EVENT_COUNT],
        )
        .context("failed to trim old runtime events")?;
    Ok(())
}

// claim helper가 DB에서 읽는 최소 필드 묶음이다.
// Debug 파생은 오류 추적이나 테스트 진단에서 구조체 내용을 쉽게 볼 수 있게 한다.
#[derive(Debug)]
struct RuntimeClaimRecord {
    // 현재 클레임을 잡은 worker/token이다. 재진입과 경합 판단에 쓰인다.
    owner_token: String,
    // 클레임을 잡은 시각이다. stale 판정은 이 값과 현재 UTC 시각의 차이로 결정된다.
    claimed_at: String,
}

// runtime_claims에서 특정 kind/scope의 현재 소유권 row를 읽는다.
// row가 없으면 오류가 아니라 None으로 반환해 caller가 "비어 있음"과 "DB 실패"를 구분하게 한다.
fn load_runtime_claim(
    // acquire/release 함수가 열어 둔 트랜잭션이다. 같은 경합 구간 안에서 claim을 읽는다.
    transaction: &rusqlite::Transaction<'_>,
    // official-refresh인지 distributor-queue인지 같은 클레임 분류이다.
    claim_kind: &str,
    // 같은 kind 안에서 충돌 범위를 나누는 key이다. official refresh는 전역 key, queue는 item id를 쓴다.
    scope_key: &str,
) -> Result<Option<RuntimeClaimRecord>> {
    // owner와 claimed_at만 읽으면 acquire 쪽의 재진입/경합 판단과 stale 판단에 충분하다.
    transaction
        .query_row(
            "SELECT owner_token, claimed_at
             FROM runtime_claims
             WHERE claim_kind = ?1 AND scope_key = ?2",
            params![claim_kind, scope_key],
            // row callback은 SQLite column을 작은 Rust record로 매핑하는 adapter 경계이다.
            |row| {
                Ok(RuntimeClaimRecord {
                    owner_token: row.get::<_, String>(0)?,
                    claimed_at: row.get::<_, String>(1)?,
                })
            },
        )
        // OptionalExtension이 QueryReturnedNoRows를 Ok(None)으로 바꿔 "클레임 없음"을 정상 상태로 표현한다.
        .optional()
        .with_context(|| format!("failed to read runtime claim `{claim_kind}:{scope_key}`"))
}

// 오래된 runtime claim을 발견하면 지워서 다른 worker가 다시 소유권을 잡을 수 있게 한다.
// 반환 bool은 실제 삭제가 있었는지 알려줘 caller가 metadata heartbeat를 추가로 갱신할지 결정하게 한다.
pub(super) fn clear_stale_runtime_claim(
    // stale 확인과 삭제는 acquire 트랜잭션 안에서 실행되어 경합 창을 줄인다.
    transaction: &rusqlite::Transaction<'_>,
    // 지울 후보의 클레임 분류이다.
    claim_kind: &str,
    // 지울 후보의 충돌 범위 key이다.
    scope_key: &str,
) -> Result<bool> {
    // row가 없으면 정리할 것도 없으므로 false를 반환한다.
    let Some(existing_claim) = load_runtime_claim(transaction, claim_kind, scope_key)? else {
        return Ok(false);
    };
    // 아직 stale 임계값을 넘지 않은 클레임은 살아 있는 owner로 간주하고 건드리지 않는다.
    if !claim_is_stale(&existing_claim.claimed_at) {
        return Ok(false);
    }
    if claim_kind == OFFICIAL_REFRESH_CLAIM_KIND
        && official_refresh_owner_is_alive(&existing_claim.owner_token)
    {
        return Ok(false);
    }

    // stale이라고 판단된 row만 kind/scope 기준으로 삭제한다.
    // owner_token을 조건에 넣지 않는 이유는 "이 scope의 오래된 소유권을 회수한다"가 목적이기 때문이다.
    transaction
        .execute(
            "DELETE FROM runtime_claims WHERE claim_kind = ?1 AND scope_key = ?2",
            params![claim_kind, scope_key],
        )
        .with_context(|| {
            format!("failed to clear stale runtime claim `{claim_kind}:{scope_key}`")
        })?;
    Ok(true)
}

fn official_refresh_owner_is_alive(owner_token: &str) -> bool {
    let Some(owner_suffix) = owner_token.strip_prefix("official-refresh-") else {
        return false;
    };
    let Some((pid, owner_suffix)) = owner_suffix.split_once('-') else {
        return false;
    };
    let Ok(pid) = pid.parse::<u32>() else {
        return false;
    };
    // Probe failures are ambiguous, so ownership remains live and recovery fails closed. Legacy
    // tokens have no start identity and retain this PID-only behavior for on-disk compatibility.
    if !crate::process_liveness::process_is_alive(pid).unwrap_or(true) {
        return false;
    }
    let Some((_, expected_start_identity)) = owner_suffix.rsplit_once("-process-start:") else {
        return true;
    };
    if expected_start_identity.is_empty() || expected_start_identity.chars().any(char::is_control) {
        return true;
    }
    match crate::process_liveness::process_start_identity(pid) {
        Ok(Some(current_start_identity)) => current_start_identity == expected_start_identity,
        Ok(None) | Err(_) => true,
    }
}

// claimed_at 문자열이 stale 임계값을 넘었는지 판단한다.
// 파싱할 수 없는 timestamp는 안전하게 stale로 취급해 영구히 회수되지 않는 클레임을 만들지 않는다.
pub(super) fn claim_is_stale(claimed_at: &str) -> bool {
    // DB에는 RFC3339 문자열로 저장했으므로 먼저 timezone이 포함된 DateTime으로 파싱한다.
    chrono::DateTime::parse_from_rfc3339(claimed_at)
        // 파싱에 성공하면 UTC 기준 현재 시각과 claimed_at의 차이를 초 단위로 계산한다.
        .map(|timestamp| {
            Utc::now()
                .signed_duration_since(timestamp.with_timezone(&Utc))
                .num_seconds()
                >= CLAIM_STALE_AFTER_SECS
        })
        // timestamp가 깨졌다면 owner 생존을 신뢰할 수 없으므로 stale=true로 회수 가능하게 둔다.
        .unwrap_or(true)
}

fn dispatch_command_is_stale(updated_at: &str) -> bool {
    chrono::DateTime::parse_from_rfc3339(updated_at)
        .map(|timestamp| {
            Utc::now()
                .signed_duration_since(timestamp.with_timezone(&Utc))
                .num_seconds()
                >= CLAIM_STALE_AFTER_SECS
        })
        .unwrap_or(true)
}
