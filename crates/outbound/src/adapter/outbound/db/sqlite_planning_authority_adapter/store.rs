/*
`store.rs`는 SQLite planning authority adapter의 중심 저장소 모듈이다.

이 파일은 "DB 파일을 열었을 때 어떤 schema를 보장하고, domain/application record를 어떤 조회 형태로
다시 꺼낼 것인가"를 담당한다. 이미 별도 모듈로 분리된 active document, draft, task authority row
로직이 있지만, 이 파일은 여전히 전체 authority store의 공통 기반을 잡는다.

이번 구간의 초점은 저장소 기반 계약이다.
- `ensure_schema`는 모든 하위 projection이 의존하는 테이블과 인덱스를 만든다.
- shadow document 함수들은 파일 기반 planning workspace에서 읽은 내용을 DB에 mirror한다.
- metadata 함수들은 schema/mode/root/timestamp처럼 DB snapshot 전체를 설명하는 값을 기록한다.
- shadow load는 이전 schema나 빈 DB에서도 안전하게 빈 map으로 돌아가는 호환성 경계를 제공한다.
*/
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::application::port::outbound::planning_task_repository_port::{
    PlanningDirectionAuthoritySnapshot, PlanningTaskAuthoritySnapshot,
};
use crate::application::port::outbound::planning_workspace_port::PlanningWorkspaceLoadRecord;
use crate::application::port::outbound::review_center_repository_port::{
    ReviewCenterHistoryEntry, ReviewCenterInboxItem, ReviewCenterThreadProjection,
};
use crate::domain::parallel_mode::PrValidationRecord;
use crate::domain::planning::{
    AKRA_WORKSPACE_DIRECTORY, DirectionCatalogDocument, LEGACY_WORKSPACE_DIRECTORY,
    PLANNING_FORMAT_VERSION, PlanningAuthorityLocation, PriorityQueueProjection,
    PriorityQueueSkippedTask, PriorityQueueTask, RESULT_OUTPUT_FILE_PATH, TaskAuthorityDocument,
};

use super::{
    AUTHORITY_STORE_MODE, AUTHORITY_STORE_SCHEMA_VERSION, TASK_LEDGER_VERSION_METADATA_KEY,
    read_metadata_i64_connection, read_metadata_string_connection, replace_task_authority_tables,
    table_exists,
};

/*
authority store가 필요로 하는 전체 schema를 idempotent하게 보장한다.

이 함수는 `CREATE TABLE IF NOT EXISTS`와 `CREATE INDEX IF NOT EXISTS`만 사용하므로, 새 DB 파일뿐 아니라
이미 존재하는 DB 파일에 여러 번 호출해도 같은 결과를 유지한다. adapter의 다른 함수들은 자기 작업에
필요한 테이블이 이미 있다고 가정하므로, DB connection을 만든 직후 이 schema 초기화가 먼저 실행되어야
한다.

테이블 묶음별 의미는 다음과 같다.
- `authority_metadata`: schema version, 저장 mode, canonical repo root, 최근 갱신 시각 같은 store 전체 정보이다.
- `shadow_documents`: 파일시스템 workspace에서 읽은 planning 파일의 mirror이다.
- `staged_drafts` / `staged_draft_files`: repo-scoped draft staging 영역이다.
- `planning_file_sync_baselines`: 외부 편집 후보가 관찰한 authority revision이다.
- `active_documents`: commit된 planning workspace snapshot이다.
- `planning_direction_*`: direction authority 문서와 방향별 JSON 원문이다.
- `planning_tasks` / `planning_task_edges` / `planning_queue_projection`: task authority와 queue projection이다.
- `runtime_*`: app-server/parallel runtime에서 쓰는 lease, session, queue, event projection이다.
- `conversation_thread_turn_options`: app-server thread별 interactive model/effort 선택이다.

schema가 한 함수에 모여 있는 이유는 projection 모듈들이 서로 다른 테이블을 만져도 migration 기준은
하나여야 하기 때문이다. 분산된 `CREATE TABLE`은 버전 추적과 테스트 초기화를 어렵게 만든다.
*/
pub(super) fn ensure_schema(
    connection: &mut Connection,
    location: &PlanningAuthorityLocation,
) -> Result<()> {
    // Opening a current store must not take the write lock, or every read serializes behind writers.
    if authority_schema_is_current(connection, location)? {
        return Ok(());
    }
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .context("failed to open authority-store schema migration transaction")?;
    let previous_schema_version = if table_exists(&transaction, "authority_metadata")? {
        read_metadata_i64_connection(&transaction, "schema_version")?
    } else {
        None
    };
    transaction
        .execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS authority_metadata (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS shadow_documents (
                relative_path TEXT PRIMARY KEY,
                content TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS staged_drafts (
                draft_name TEXT PRIMARY KEY,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS staged_draft_files (
                draft_name TEXT NOT NULL,
                active_path TEXT NOT NULL,
                content TEXT NOT NULL,
                PRIMARY KEY (draft_name, active_path),
                FOREIGN KEY (draft_name) REFERENCES staged_drafts(draft_name) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS planning_file_sync_baselines (
                relative_path TEXT PRIMARY KEY,
                observed_planning_revision INTEGER,
                exported_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS active_documents (
                relative_path TEXT PRIMARY KEY,
                content TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS planning_direction_config (
                config_key TEXT PRIMARY KEY,
                version INTEGER NOT NULL,
                queue_idle_policy TEXT NOT NULL,
                queue_idle_prompt_path TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS planning_directions (
                direction_id TEXT PRIMARY KEY,
                direction_order INTEGER NOT NULL,
                title TEXT NOT NULL,
                state TEXT NOT NULL,
                detail_doc_path TEXT NOT NULL,
                content_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS planning_tasks (
                task_id TEXT PRIMARY KEY,
                task_order INTEGER NOT NULL,
                direction_id TEXT NOT NULL,
                title TEXT NOT NULL,
                status TEXT NOT NULL,
                base_priority INTEGER NOT NULL,
                dynamic_priority_delta INTEGER NOT NULL,
                combined_priority INTEGER NOT NULL,
                updated_at TEXT NOT NULL,
                source_turn_id TEXT,
                origin_session_kind TEXT,
                thread_id TEXT,
                turn_id TEXT,
                parent_thread_id TEXT,
                parent_turn_id TEXT,
                content_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS retired_planning_tasks (
                task_id TEXT PRIMARY KEY,
                retired_at TEXT NOT NULL,
                reason TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS planning_task_edges (
                task_id TEXT NOT NULL,
                edge_kind TEXT NOT NULL,
                target_task_id TEXT NOT NULL,
                edge_order INTEGER NOT NULL,
                PRIMARY KEY (task_id, edge_kind, edge_order),
                FOREIGN KEY (task_id) REFERENCES planning_tasks(task_id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS planning_queue_projection (
                bucket TEXT NOT NULL,
                rank INTEGER NOT NULL,
                task_id TEXT NOT NULL,
                item_kind TEXT NOT NULL,
                content_json TEXT NOT NULL,
                PRIMARY KEY (bucket, rank, task_id),
                FOREIGN KEY (task_id) REFERENCES planning_tasks(task_id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS planning_task_mutation_events (
                planning_revision INTEGER NOT NULL,
                event_order INTEGER NOT NULL,
                task_id TEXT NOT NULL,
                content_json TEXT NOT NULL,
                PRIMARY KEY (planning_revision, event_order)
            );

            CREATE INDEX IF NOT EXISTS idx_planning_task_mutation_events_revision
                ON planning_task_mutation_events(planning_revision, event_order);

            CREATE TABLE IF NOT EXISTS review_center_thread_reviews (
                workspace_root TEXT NOT NULL,
                thread_id TEXT NOT NULL,
                review_id TEXT NOT NULL,
                review_label TEXT NOT NULL,
                review_state TEXT NOT NULL,
                review_summary TEXT NOT NULL,
                requested_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                handoff_target TEXT,
                handoff_note TEXT,
                PRIMARY KEY (workspace_root, thread_id, review_id)
            );

            CREATE TABLE IF NOT EXISTS review_center_inbox (
                workspace_root TEXT NOT NULL,
                review_id TEXT NOT NULL,
                thread_id TEXT NOT NULL,
                inbox_state TEXT NOT NULL,
                summary TEXT NOT NULL,
                requested_at TEXT NOT NULL,
                last_activity_at TEXT NOT NULL,
                handoff_target TEXT,
                PRIMARY KEY (workspace_root, thread_id, review_id)
            );

            CREATE TABLE IF NOT EXISTS review_center_history (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                workspace_root TEXT NOT NULL,
                review_id TEXT NOT NULL,
                thread_id TEXT NOT NULL,
                event_kind TEXT NOT NULL,
                summary TEXT NOT NULL,
                recorded_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_review_center_thread_reviews_workspace_thread_updated
                ON review_center_thread_reviews(workspace_root, thread_id, updated_at DESC, review_id ASC);
            CREATE INDEX IF NOT EXISTS idx_review_center_inbox_workspace_requested
                ON review_center_inbox(workspace_root, requested_at DESC, review_id ASC);
            CREATE INDEX IF NOT EXISTS idx_review_center_history_workspace_recorded
                ON review_center_history(workspace_root, recorded_at DESC, sequence DESC);

            CREATE TABLE IF NOT EXISTS telegram_update_streams (
                stream_key TEXT PRIMARY KEY,
                next_offset INTEGER NOT NULL CHECK (next_offset >= 0),
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS telegram_update_runner_leases (
                stream_key TEXT PRIMARY KEY,
                owner_token TEXT NOT NULL,
                lease_expires_at_epoch_millis INTEGER NOT NULL
                    CHECK (lease_expires_at_epoch_millis >= 0),
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS telegram_update_inbox (
                stream_key TEXT NOT NULL,
                update_id INTEGER NOT NULL CHECK (update_id >= 0),
                update_state TEXT NOT NULL CHECK (update_state IN ('executing', 'completed')),
                received_at TEXT NOT NULL,
                completed_at TEXT,
                PRIMARY KEY (stream_key, update_id)
            );

            CREATE INDEX IF NOT EXISTS idx_telegram_update_inbox_stream_state_id
                ON telegram_update_inbox(stream_key, update_state, update_id DESC);

            CREATE INDEX IF NOT EXISTS idx_planning_tasks_status_priority_updated
                ON planning_tasks(status, combined_priority, updated_at);
            CREATE INDEX IF NOT EXISTS idx_planning_tasks_direction
                ON planning_tasks(direction_id);
            CREATE INDEX IF NOT EXISTS idx_planning_directions_order
                ON planning_directions(direction_order, direction_id);
            CREATE INDEX IF NOT EXISTS idx_planning_task_edges_lookup
                ON planning_task_edges(target_task_id, edge_kind);
            CREATE INDEX IF NOT EXISTS idx_planning_queue_projection_bucket_rank
                ON planning_queue_projection(bucket, rank);

            CREATE TABLE IF NOT EXISTS runtime_claims (
                claim_kind TEXT NOT NULL,
                scope_key TEXT NOT NULL,
                owner_token TEXT NOT NULL,
                claim_value TEXT NOT NULL,
                claimed_at TEXT NOT NULL,
                PRIMARY KEY (claim_kind, scope_key)
            );

            CREATE TABLE IF NOT EXISTS runtime_slot_leases (
                slot_id TEXT PRIMARY KEY,
                updated_at TEXT NOT NULL,
                content TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runtime_worker_continuations (
                command_id TEXT PRIMARY KEY NOT NULL,
                question_id TEXT NOT NULL,
                task_id TEXT NOT NULL,
                work_order_id TEXT NOT NULL,
                worktree_path TEXT NOT NULL,
                delivery_state TEXT NOT NULL CHECK (delivery_state IN ('queued','unknown','accepted','rejected')),
                updated_at TEXT NOT NULL,
                content TEXT NOT NULL
            );
            CREATE UNIQUE INDEX IF NOT EXISTS idx_runtime_worker_continuation_active_question
                ON runtime_worker_continuations(work_order_id, question_id)
                WHERE delivery_state IN ('queued','unknown','accepted');
            CREATE INDEX IF NOT EXISTS idx_runtime_worker_continuation_question_history
                ON runtime_worker_continuations(work_order_id, question_id, delivery_state);
            CREATE UNIQUE INDEX IF NOT EXISTS idx_runtime_worker_continuation_pending_task
                ON runtime_worker_continuations(task_id)
                WHERE delivery_state IN ('queued','unknown');
            CREATE INDEX IF NOT EXISTS idx_runtime_worker_continuation_pending_path
                ON runtime_worker_continuations(worktree_path, delivery_state);

            CREATE TABLE IF NOT EXISTS planning_work_order_validation_recoveries (
                command_id TEXT PRIMARY KEY NOT NULL,
                work_order_id TEXT NOT NULL,
                terminal_record_id TEXT NOT NULL,
                original_record_key TEXT NOT NULL,
                original_revision INTEGER NOT NULL CHECK (original_revision >= 0),
                remediation_origin_record_key TEXT NOT NULL,
                successor_record_key TEXT NOT NULL UNIQUE,
                request_json TEXT NOT NULL,
                receipt_json TEXT NOT NULL,
                UNIQUE (work_order_id, terminal_record_id)
            );
            CREATE INDEX IF NOT EXISTS idx_work_order_validation_recovery_original
                ON planning_work_order_validation_recoveries(original_record_key);

            CREATE TABLE IF NOT EXISTS runtime_invalid_slot_leases (
                slot_id TEXT PRIMARY KEY,
                detected_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runtime_session_details (
                session_key TEXT PRIMARY KEY,
                slot_id TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                content TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runtime_task_dispatch_blocks (
                task_id TEXT PRIMARY KEY,
                reason TEXT NOT NULL,
                task_updated_at TEXT NOT NULL,
                blocked_at TEXT NOT NULL,
                content TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runtime_distributor_queue (
                queue_item_id TEXT PRIMARY KEY,
                session_key TEXT NOT NULL,
                queue_state TEXT NOT NULL,
                enqueued_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                content TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runtime_pr_validation_records (
                record_key TEXT PRIMARY KEY,
                updated_at TEXT NOT NULL,
                content TEXT NOT NULL,
                integration_method TEXT,
                integration_source_sha TEXT,
                integration_evidence_sha TEXT,
                integration_remote_verified_at TEXT,
                validation_repository TEXT,
                validation_phase TEXT,
                review_watch_active INTEGER NOT NULL DEFAULT 0,
                next_poll_at TEXT,
                last_polled_at TEXT,
                poll_attempt INTEGER NOT NULL DEFAULT 0,
                consecutive_error_count INTEGER NOT NULL DEFAULT 0,
                poll_lease_owner TEXT,
                poll_lease_token TEXT,
                poll_lease_expires_at TEXT,
                last_error_class TEXT,
                rate_limit_remaining INTEGER,
                rate_limit_reset_at TEXT,
                operator_paused INTEGER NOT NULL DEFAULT 0,
                operator_acknowledged_at TEXT,
                last_operator_command_id TEXT
            );

            CREATE TABLE IF NOT EXISTS runtime_pr_validation_admin_commands (
                command_id TEXT PRIMARY KEY,
                record_key TEXT NOT NULL,
                command_action TEXT NOT NULL,
                expected_observation_revision INTEGER NOT NULL,
                command_state TEXT NOT NULL,
                created_at TEXT NOT NULL,
                content TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runtime_pr_validation_evidence_snapshots (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                scope_key TEXT NOT NULL,
                dedupe_key TEXT NOT NULL,
                repository TEXT,
                base_branch TEXT,
                evidence_sha TEXT,
                generated_at TEXT,
                sort_at TEXT NOT NULL,
                observed_at TEXT NOT NULL,
                observation_kind TEXT NOT NULL,
                status_label TEXT NOT NULL,
                artifact_sha TEXT NOT NULL,
                content_json TEXT NOT NULL,
                stored_at TEXT NOT NULL,
                UNIQUE (scope_key, dedupe_key)
            );

            CREATE INDEX IF NOT EXISTS idx_runtime_pr_validation_evidence_history
                ON runtime_pr_validation_evidence_snapshots(
                    scope_key, sort_at DESC, artifact_sha DESC, sequence DESC
                );

            CREATE TABLE IF NOT EXISTS runtime_pr_validation_evidence_collection (
                scope_key TEXT PRIMARY KEY,
                lease_owner TEXT,
                lease_token TEXT,
                lease_expires_at_epoch_millis INTEGER,
                next_collect_at_epoch_millis INTEGER NOT NULL DEFAULT 0,
                last_collected_at TEXT,
                last_outcome TEXT,
                last_error_class TEXT,
                revision INTEGER NOT NULL DEFAULT 0,
                stale_lease_recovery_count INTEGER NOT NULL DEFAULT 0,
                identity_conflict_count INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runtime_dispatch_commands (
                command_id TEXT PRIMARY KEY,
                command_kind TEXT NOT NULL,
                trigger TEXT NOT NULL,
                command_state TEXT NOT NULL,
                queue_head_signature TEXT,
                epoch_id INTEGER,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                owner_token TEXT,
                content TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS runtime_events (
                sequence INTEGER PRIMARY KEY,
                event_kind TEXT NOT NULL,
                projection_kind TEXT NOT NULL,
                projection_key TEXT NOT NULL,
                observed_planning_revision INTEGER NOT NULL,
                summary TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                recorded_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_server_prompt_interactions (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                interaction_id TEXT NOT NULL,
                session_kind TEXT NOT NULL,
                operation TEXT NOT NULL,
                service_name TEXT,
                thread_id TEXT,
                turn_id TEXT,
                status TEXT NOT NULL,
                started_at TEXT NOT NULL,
                completed_at TEXT NOT NULL,
                content_json TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_app_server_prompt_interactions_recent
                ON app_server_prompt_interactions(sequence DESC);
            CREATE INDEX IF NOT EXISTS idx_app_server_prompt_interactions_thread
                ON app_server_prompt_interactions(thread_id, turn_id);

            CREATE TABLE IF NOT EXISTS conversation_thread_turn_options (
                thread_id TEXT PRIMARY KEY,
                model TEXT,
                reasoning_effort TEXT,
                updated_at TEXT NOT NULL
            );
            "#,
        )
        .context("failed to initialize authority-store schema")?;
    ensure_planning_task_provenance_columns(&transaction)?;
    ensure_runtime_event_projection_index(&transaction)?;
    ensure_pr_validation_attestation_columns(&transaction)?;
    ensure_pr_validation_scheduler_columns(&transaction)?;
    ensure_pr_validation_admin_operation_schema(&transaction)?;
    ensure_dispatch_command_rerun_column(&transaction)?;
    ensure_review_center_inbox_thread_key(&transaction)?;
    if previous_schema_version.is_some_and(|version| version < 12) {
        migrate_legacy_pr_validation_attestations(&transaction)?;
    }
    if previous_schema_version.is_none_or(|version| version < 13) {
        migrate_pr_validation_scheduler_projection(&transaction)?;
    }
    if previous_schema_version.is_some_and(|version| version < 14) {
        migrate_pr_validation_review_watch_projection(&transaction)?;
    }
    if previous_schema_version.is_some_and(|version| version < 21) {
        migrate_legacy_workspace_directory_paths(&transaction)?;
    }
    upsert_metadata(
        &transaction,
        "schema_version",
        &AUTHORITY_STORE_SCHEMA_VERSION.to_string(),
    )?;
    // A newly-created database must be reopenable immediately, before any
    // projection write happens to call `upsert_authority_metadata`. Keep the
    // schema marker and repository binding in the same migration transaction;
    // otherwise a version-only file is indistinguishable from an incomplete or
    // foreign SQLite database on the next strict open.
    upsert_metadata(&transaction, "mode", AUTHORITY_STORE_MODE)?;
    upsert_metadata(
        &transaction,
        "canonical_repo_root",
        &location.canonical_repo_root,
    )?;
    upsert_metadata(
        &transaction,
        "repository_identity",
        &location.repository_identity,
    )?;
    upsert_metadata(&transaction, "workspace_root", &location.workspace_root)?;
    transaction
        .commit()
        .context("failed to commit authority-store schema migration")?;
    Ok(())
}

/*
현재 schema version과 repository binding marker가 이미 모두 기록된 store인지 한 번의 read로 확인한다.
하나라도 다르면 기존 IMMEDIATE migration 경로가 그대로 실행된다. `workspace_root`는 보지 않는다. 연결된 worktree들이
한 store를 쓰므로 그 값은 마지막에 쓴 worktree를 뜻할 뿐이다.
*/
fn authority_schema_is_current(
    connection: &Connection,
    location: &PlanningAuthorityLocation,
) -> Result<bool> {
    if !table_exists(connection, "authority_metadata")? {
        return Ok(false);
    }
    let expected = [
        ("schema_version", AUTHORITY_STORE_SCHEMA_VERSION.to_string()),
        ("mode", AUTHORITY_STORE_MODE.to_string()),
        ("canonical_repo_root", location.canonical_repo_root.clone()),
        ("repository_identity", location.repository_identity.clone()),
    ];
    let mut statement = connection
        .prepare(
            "SELECT key, value FROM authority_metadata
             WHERE key IN ('schema_version', 'mode', 'canonical_repo_root',
                           'repository_identity')",
        )
        .context("failed to prepare authority-store schema marker read")?;
    let stored = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        .context("failed to read authority-store schema markers")?;
    Ok(expected
        .iter()
        .all(|(key, value)| stored.get(*key) == Some(value)))
}

fn ensure_runtime_event_projection_index(connection: &Connection) -> Result<()> {
    if !table_column_exists(connection, "runtime_events", "projection_kind")?
        || !table_column_exists(connection, "runtime_events", "sequence")?
    {
        // Preserve the existing corruption-diagnostic path: a legacy or deliberately malformed
        // event table must reach the contextual projection write instead of failing while an
        // optional read-optimization index is installed.
        return Ok(());
    }
    connection
        .execute(
            "CREATE INDEX IF NOT EXISTS idx_runtime_events_projection_sequence
             ON runtime_events(projection_kind, sequence DESC)",
            [],
        )
        .context("failed to initialize runtime event projection index")?;
    Ok(())
}

/// 승인 대기함의 키에 thread_id 를 넣는다. 예전 키 (workspace_root, review_id) 에서는 다른 스레드의 같은
/// target item id 가 기존 행을 덮어써서 첫 스레드의 대기 승인이 사라졌다. SQLite 는 기본 키를 바꿀 수 없으므로
/// 표를 새로 만들어 옮긴다. 이미 새 키이면 아무것도 하지 않는다.
fn ensure_review_center_inbox_thread_key(connection: &Connection) -> Result<()> {
    if table_primary_key_columns(connection, "review_center_inbox")?
        == ["workspace_root", "thread_id", "review_id"]
    {
        return Ok(());
    }
    connection
        .execute_batch(
            "CREATE TABLE review_center_inbox_thread_keyed (
                workspace_root TEXT NOT NULL,
                review_id TEXT NOT NULL,
                thread_id TEXT NOT NULL,
                inbox_state TEXT NOT NULL,
                summary TEXT NOT NULL,
                requested_at TEXT NOT NULL,
                last_activity_at TEXT NOT NULL,
                handoff_target TEXT,
                PRIMARY KEY (workspace_root, thread_id, review_id)
            );
            INSERT INTO review_center_inbox_thread_keyed
                SELECT workspace_root, review_id, thread_id, inbox_state, summary,
                       requested_at, last_activity_at, handoff_target
                FROM review_center_inbox;
            DROP TABLE review_center_inbox;
            ALTER TABLE review_center_inbox_thread_keyed RENAME TO review_center_inbox;
            CREATE INDEX IF NOT EXISTS idx_review_center_inbox_workspace_requested
                ON review_center_inbox(workspace_root, requested_at DESC, review_id ASC);",
        )
        .context("failed to migrate review center inbox to a thread-scoped key")?;
    Ok(())
}

#[cfg(test)]
pub(super) fn ensure_review_center_inbox_thread_key_for_tests(
    connection: &Connection,
) -> Result<()> {
    ensure_review_center_inbox_thread_key(connection)
}

/// 기본 키 열 이름을 키 순서대로 돌려준다.
fn table_primary_key_columns(connection: &Connection, table_name: &str) -> Result<Vec<String>> {
    let mut statement = connection
        .prepare(&format!("PRAGMA table_info({table_name})"))
        .with_context(|| format!("failed to inspect {table_name} primary key"))?;
    let mut columns = statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(5)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|(position, _)| *position > 0)
        .collect::<Vec<_>>();
    columns.sort_by_key(|(position, _)| *position);
    Ok(columns.into_iter().map(|(_, name)| name).collect())
}

fn ensure_dispatch_command_rerun_column(connection: &Connection) -> Result<()> {
    if table_column_exists(connection, "runtime_dispatch_commands", "rerun_requested")? {
        return Ok(());
    }
    connection
        .execute(
            "ALTER TABLE runtime_dispatch_commands
             ADD COLUMN rerun_requested INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .context("failed to add runtime dispatch command rerun column")?;
    Ok(())
}

fn ensure_planning_task_provenance_columns(connection: &Connection) -> Result<()> {
    for (column_name, column_definition) in [
        ("origin_session_kind", "origin_session_kind TEXT"),
        ("thread_id", "thread_id TEXT"),
        ("turn_id", "turn_id TEXT"),
        ("parent_thread_id", "parent_thread_id TEXT"),
        ("parent_turn_id", "parent_turn_id TEXT"),
    ] {
        if !planning_tasks_column_exists(connection, column_name)? {
            connection
                .execute(
                    &format!("ALTER TABLE planning_tasks ADD COLUMN {column_definition}"),
                    [],
                )
                .with_context(|| {
                    format!("failed to add planning_tasks provenance column `{column_name}`")
                })?;
        }
    }
    Ok(())
}

fn planning_tasks_column_exists(connection: &Connection, column_name: &str) -> Result<bool> {
    let mut statement = connection
        .prepare("PRAGMA table_info(planning_tasks)")
        .context("failed to inspect planning_tasks schema")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(1))?;
    for row in rows {
        if row? == column_name {
            return Ok(true);
        }
    }
    Ok(false)
}

fn ensure_pr_validation_attestation_columns(connection: &Connection) -> Result<()> {
    for (column_name, column_definition) in [
        ("integration_method", "integration_method TEXT"),
        ("integration_source_sha", "integration_source_sha TEXT"),
        ("integration_evidence_sha", "integration_evidence_sha TEXT"),
        (
            "integration_remote_verified_at",
            "integration_remote_verified_at TEXT",
        ),
    ] {
        if !table_column_exists(connection, "runtime_pr_validation_records", column_name)? {
            connection
                .execute(
                    &format!(
                        "ALTER TABLE runtime_pr_validation_records ADD COLUMN {column_definition}"
                    ),
                    [],
                )
                .with_context(|| {
                    format!(
                        "failed to add runtime_pr_validation_records attestation column `{column_name}`"
                    )
                })?;
        }
    }
    Ok(())
}

fn ensure_pr_validation_scheduler_columns(connection: &Connection) -> Result<()> {
    for (column_name, column_definition) in [
        ("validation_repository", "validation_repository TEXT"),
        ("validation_phase", "validation_phase TEXT"),
        (
            "review_watch_active",
            "review_watch_active INTEGER NOT NULL DEFAULT 0",
        ),
        ("next_poll_at", "next_poll_at TEXT"),
        ("last_polled_at", "last_polled_at TEXT"),
        ("poll_attempt", "poll_attempt INTEGER NOT NULL DEFAULT 0"),
        (
            "consecutive_error_count",
            "consecutive_error_count INTEGER NOT NULL DEFAULT 0",
        ),
        ("poll_lease_owner", "poll_lease_owner TEXT"),
        ("poll_lease_token", "poll_lease_token TEXT"),
        ("poll_lease_expires_at", "poll_lease_expires_at TEXT"),
        ("last_error_class", "last_error_class TEXT"),
        ("rate_limit_remaining", "rate_limit_remaining INTEGER"),
        ("rate_limit_reset_at", "rate_limit_reset_at TEXT"),
    ] {
        if !table_column_exists(connection, "runtime_pr_validation_records", column_name)? {
            connection
                .execute(
                    &format!(
                        "ALTER TABLE runtime_pr_validation_records ADD COLUMN {column_definition}"
                    ),
                    [],
                )
                .with_context(|| {
                    format!(
                        "failed to add runtime_pr_validation_records scheduler column `{column_name}`"
                    )
                })?;
        }
    }
    connection
        .execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_runtime_pr_validation_due
                 ON runtime_pr_validation_records(
                     validation_phase, review_watch_active, next_poll_at, record_key
                 );
             CREATE INDEX IF NOT EXISTS idx_runtime_pr_validation_watch_due
                 ON runtime_pr_validation_records(
                     review_watch_active, validation_phase, next_poll_at, record_key
                 );
             CREATE INDEX IF NOT EXISTS idx_runtime_pr_validation_repository_lease
                 ON runtime_pr_validation_records(
                     validation_repository, poll_lease_expires_at, record_key
                 );
             CREATE INDEX IF NOT EXISTS idx_runtime_pr_validation_repository_poll
                 ON runtime_pr_validation_records(
                     validation_repository, last_polled_at, record_key
                 );
             CREATE INDEX IF NOT EXISTS idx_runtime_pr_validation_repository_provider_hold
                 ON runtime_pr_validation_records(
                     validation_repository, last_error_class, next_poll_at, record_key
                 );
             CREATE INDEX IF NOT EXISTS idx_runtime_pr_validation_repository_rate_limit
                 ON runtime_pr_validation_records(
                     validation_repository, rate_limit_remaining,
                     rate_limit_reset_at, record_key
                 );",
        )
        .context("failed to initialize PR validation scheduler indexes")?;
    Ok(())
}

fn ensure_pr_validation_admin_operation_schema(connection: &Connection) -> Result<()> {
    for (column_name, column_definition) in [
        (
            "operator_paused",
            "operator_paused INTEGER NOT NULL DEFAULT 0",
        ),
        ("operator_acknowledged_at", "operator_acknowledged_at TEXT"),
        ("last_operator_command_id", "last_operator_command_id TEXT"),
    ] {
        if !table_column_exists(connection, "runtime_pr_validation_records", column_name)? {
            connection
                .execute(
                    &format!(
                        "ALTER TABLE runtime_pr_validation_records ADD COLUMN {column_definition}"
                    ),
                    [],
                )
                .with_context(|| {
                    format!(
                        "failed to add runtime_pr_validation_records Admin column `{column_name}`"
                    )
                })?;
        }
    }
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS runtime_pr_validation_admin_commands (
                 command_id TEXT PRIMARY KEY,
                 record_key TEXT NOT NULL,
                 command_action TEXT NOT NULL,
                 expected_observation_revision INTEGER NOT NULL,
                 command_state TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 content TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_runtime_pr_validation_admin_commands_record
                 ON runtime_pr_validation_admin_commands(record_key, created_at DESC);",
        )
        .context("failed to initialize PR validation Admin operation schema")?;
    Ok(())
}

fn migrate_pr_validation_scheduler_projection(connection: &Connection) -> Result<()> {
    let rows = {
        let mut statement = connection
            .prepare(
                "SELECT record_key, updated_at, content
                 FROM runtime_pr_validation_records
                 WHERE validation_repository IS NULL
                    OR validation_phase IS NULL
                    OR next_poll_at IS NULL
                 ORDER BY record_key",
            )
            .context("failed to prepare PR validation scheduler migration")?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (record_key, updated_at, content) in rows {
        let record = serde_json::from_str::<PrValidationRecord>(&content).with_context(|| {
            format!("failed to deserialize PR validation scheduler record `{record_key}`")
        })?;
        connection
            .execute(
                "UPDATE runtime_pr_validation_records
                 SET validation_repository = ?2,
                     validation_phase = ?3,
                     next_poll_at = COALESCE(next_poll_at, ?4)
                 WHERE record_key = ?1",
                params![
                    record_key,
                    record.target().repository(),
                    record.phase().storage_label(),
                    updated_at,
                ],
            )
            .with_context(|| {
                format!("failed to migrate PR validation scheduler record `{record_key}`")
            })?;
    }
    Ok(())
}

/*
#2588: 작업 폴더의 Akra 디렉터리가 `.codex-exec-loop/`에서 `.akra/`로 바뀌었다. 저장된 작업 폴더 상대 경로의
접두어를 schema migration transaction 안에서 한 번 바꾼다. 같은 transaction이 `schema_version` 21을 기록하므로
두 번째 열기에서는 실행되지 않는다. 실패하면 transaction 전체가 되돌아가 원래 행이 남는다.

경로를 열쇠나 참조로 쓰는 열만 바꾼다. 실행 기록(`runtime_events`, `app_server_prompt_interactions`,
`kernel_events`)과 문서 본문은 그때의 사실이므로 바꾸지 않는다.
*/
pub(super) const WORKSPACE_PATH_COLUMNS: [(&str, &str); 6] = [
    ("shadow_documents", "relative_path"),
    ("staged_draft_files", "active_path"),
    ("planning_file_sync_baselines", "relative_path"),
    ("active_documents", "relative_path"),
    ("planning_direction_config", "queue_idle_prompt_path"),
    ("planning_directions", "detail_doc_path"),
];

fn migrate_legacy_workspace_directory_paths(connection: &Connection) -> Result<()> {
    let legacy = format!("{LEGACY_WORKSPACE_DIRECTORY}/");
    let current = format!("{AKRA_WORKSPACE_DIRECTORY}/");
    // `LIKE` treats `_` and `%` as wildcards, so the prefix check compares exact characters.
    for (table, column) in WORKSPACE_PATH_COLUMNS {
        connection
            .execute(
                &format!(
                    "UPDATE {table} SET {column} = ?2 || substr({column}, length(?1) + 1)
                     WHERE substr({column}, 1, length(?1)) = ?1"
                ),
                params![legacy, current],
            )
            .with_context(|| {
                format!("failed to move `{table}.{column}` to the `{current}` workspace directory")
            })?;
    }
    migrate_legacy_direction_path_references(connection)
}

/*
direction 경로의 예전 입력 규칙(`is_valid_planning_markdown_path`)은 양끝 공백과 `\`를 받아들였다. 저장할 때 column은
trim만 했고, load가 역직렬화하는 `content_json`에는 원문이 남았다. 그래서 위의 접두어 비교가 놓친 queue-idle prompt
경로, direction column, JSON 사본을 같은 규칙으로 정규화한 뒤 옮긴다.
*/
fn migrate_legacy_direction_path_references(connection: &Connection) -> Result<()> {
    let prompt_paths = {
        let mut statement = connection
            .prepare("SELECT config_key, queue_idle_prompt_path FROM planning_direction_config")?;
        statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (config_key, path) in prompt_paths {
        if let Some(moved) = moved_legacy_workspace_path(&path) {
            connection
                .execute(
                    "UPDATE planning_direction_config SET queue_idle_prompt_path = ?2
                     WHERE config_key = ?1",
                    params![config_key, moved],
                )
                .context("failed to move the queue-idle prompt path to the `.akra/` directory")?;
        }
    }
    let direction_paths = {
        let mut statement = connection.prepare(
            "SELECT direction_id, detail_doc_path,
                    CASE WHEN json_valid(content_json) THEN
                        CASE WHEN json_type(content_json, '$.detail_doc_path') = 'text'
                             THEN json_extract(content_json, '$.detail_doc_path') END
                    END
             FROM planning_directions",
        )?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (direction_id, column_path, json_path) in direction_paths {
        if let Some(moved) = moved_legacy_workspace_path(&column_path) {
            connection
                .execute(
                    "UPDATE planning_directions SET detail_doc_path = ?2 WHERE direction_id = ?1",
                    params![direction_id, moved],
                )
                .with_context(|| {
                    format!("failed to move direction `{direction_id}` detail path")
                })?;
        }
        if let Some(moved) = json_path.as_deref().and_then(moved_legacy_workspace_path) {
            connection
                .execute(
                    "UPDATE planning_directions
                     SET content_json = json_set(content_json, '$.detail_doc_path', ?2)
                     WHERE direction_id = ?1",
                    params![direction_id, moved],
                )
                .with_context(|| format!("failed to move direction `{direction_id}` JSON path"))?;
        }
    }
    Ok(())
}

/// 예전 입력 규칙대로 `trim`과 `\` -> `/` 정규화를 한 뒤 `.codex-exec-loop/` 경로만 `.akra/` 경로로 돌려준다.
fn moved_legacy_workspace_path(path: &str) -> Option<String> {
    let normalized = path.trim().replace('\\', "/");
    let rest = normalized
        .strip_prefix(LEGACY_WORKSPACE_DIRECTORY)?
        .strip_prefix('/')?;
    Some(format!("{AKRA_WORKSPACE_DIRECTORY}/{rest}"))
}

fn migrate_pr_validation_review_watch_projection(connection: &Connection) -> Result<()> {
    let rows = {
        let mut statement = connection
            .prepare(
                "SELECT record_key, updated_at, content
                 FROM runtime_pr_validation_records
                 WHERE validation_phase = 'Settled'
                 ORDER BY record_key",
            )
            .context("failed to prepare PR validation review-watch migration")?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (record_key, updated_at, content) in rows {
        let record = serde_json::from_str::<PrValidationRecord>(&content).with_context(|| {
            format!("failed to deserialize PR validation review-watch record `{record_key}`")
        })?;
        let migrated = record.clone().with_migrated_review_watch_completion();
        if migrated == record && !migrated.review_watch_active() {
            continue;
        }
        let migrated_content = serde_json::to_string(&migrated).with_context(|| {
            format!("failed to serialize PR validation review-watch record `{record_key}`")
        })?;
        let review_watch_active = i64::from(migrated.review_watch_active());
        connection
            .execute(
                "UPDATE runtime_pr_validation_records
                 SET content = ?2,
                     review_watch_active = ?3,
                     next_poll_at = CASE
                         WHEN ?3 = 1 THEN COALESCE(next_poll_at, ?4)
                         ELSE next_poll_at
                     END
                 WHERE record_key = ?1",
                params![
                    record_key,
                    migrated_content,
                    review_watch_active,
                    updated_at,
                ],
            )
            .with_context(|| {
                format!("failed to migrate PR validation review-watch record `{record_key}`")
            })?;
    }
    Ok(())
}

fn table_column_exists(
    connection: &Connection,
    table_name: &str,
    column_name: &str,
) -> Result<bool> {
    let mut statement = connection
        .prepare(&format!("PRAGMA table_info({table_name})"))
        .with_context(|| format!("failed to inspect {table_name} schema"))?;
    let rows = statement.query_map([], |row| row.get::<_, String>(1))?;
    for row in rows {
        if row? == column_name {
            return Ok(true);
        }
    }
    Ok(false)
}

fn migrate_legacy_pr_validation_attestations(connection: &Connection) -> Result<()> {
    let rows = {
        let mut statement = connection
            .prepare(
                "SELECT record_key, updated_at, content
                 FROM runtime_pr_validation_records ORDER BY record_key",
            )
            .context("failed to prepare legacy PR validation attestation migration")?;
        statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (record_key, updated_at, content) in rows {
        let record = serde_json::from_str::<PrValidationRecord>(&content).with_context(|| {
            format!("failed to deserialize legacy PR validation record `{record_key}`")
        })?;
        let observed_at = chrono::DateTime::parse_from_rfc3339(&updated_at)
            .with_context(|| {
                format!("legacy PR validation record `{record_key}` has an invalid timestamp")
            })?
            .with_timezone(&Utc);
        let migrated = record
            .with_migrated_legacy_attestation(observed_at)
            .map_err(|error| {
                anyhow::anyhow!("failed to migrate PR validation record `{record_key}`: {error}")
            })?;
        let migrated_content = serde_json::to_string(&migrated).with_context(|| {
            format!("failed to serialize migrated PR validation record `{record_key}`")
        })?;
        let attestation = migrated.integration_attestation();
        let remote_verified_at = attestation.map(|value| value.remote_verified_at().to_rfc3339());
        connection
            .execute(
                "UPDATE runtime_pr_validation_records
                 SET content = ?2,
                     integration_method = ?3,
                     integration_source_sha = ?4,
                     integration_evidence_sha = ?5,
                     integration_remote_verified_at = ?6
                 WHERE record_key = ?1",
                params![
                    record_key,
                    migrated_content,
                    attestation.map(|value| value.method().label()),
                    attestation.map(|value| value.source_sha().as_str()),
                    attestation.map(|value| value.evidence_sha().as_str()),
                    remote_verified_at,
                ],
            )
            .with_context(|| {
                format!("failed to persist migrated PR validation record `{record_key}`")
            })?;
    }
    Ok(())
}

/*
파일시스템에서 읽은 planning 문서들을 `shadow_documents` 테이블에 전체 교체 방식으로 저장한다.

shadow store는 "현재 repo의 planning 파일들이 DB 관점에서 어떻게 보이는가"를 나타내는 mirror이다.
증분 patch를 시도하지 않고 먼저 테이블을 비우는 이유는 파일 삭제를 정확하게 반영하기 위해서이다.
입력 `documents`에 없는 파일이 DB에 남아 있으면 이후 authority snapshot 로더가 삭제된 파일을 여전히
존재하는 것처럼 볼 수 있다.

이 함수는 transaction 안에서 shadow rows와 metadata timestamp를 함께 갱신한다. 따라서 mirror 내용은
항상 `last_synced_at`과 같은 commit 시점의 상태로 해석할 수 있다.
*/
pub(super) fn store_shadow_documents(
    connection: &mut Connection,
    location: &PlanningAuthorityLocation,
    documents: &BTreeMap<String, String>,
) -> Result<()> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .context("failed to open shadow-store transaction")?;
    transaction
        .execute("DELETE FROM shadow_documents", [])
        .context("failed to clear shadow documents")?;
    for (relative_path, content) in documents {
        transaction
            .execute(
                "INSERT INTO shadow_documents (relative_path, content) VALUES (?1, ?2)",
                params![relative_path, content],
            )
            .with_context(|| format!("failed to mirror `{relative_path}` into the shadow store"))?;
    }

    upsert_authority_metadata(&transaction, location, "last_synced_at")?;

    transaction
        .commit()
        .context("failed to commit shadow-store transaction")?;
    Ok(())
}

/*
authority DB 전체를 설명하는 공통 metadata를 upsert한다.

`timestamp_key`를 인자로 받는 이유는 호출 맥락마다 "무엇이 갱신되었는지"가 다르기 때문이다.
shadow sync는 `last_synced_at`, draft staging은 `last_draft_updated_at`처럼 다른 key를 넘긴다.
하지만 schema version, mode, canonical repo root, workspace root는 모든 갱신에서 함께 확인되어야 하는
store identity 값이다.
*/
pub(super) fn upsert_authority_metadata(
    transaction: &rusqlite::Transaction<'_>,
    location: &PlanningAuthorityLocation,
    timestamp_key: &str,
) -> Result<()> {
    upsert_metadata(
        transaction,
        "schema_version",
        &AUTHORITY_STORE_SCHEMA_VERSION.to_string(),
    )?;
    upsert_metadata(transaction, "mode", AUTHORITY_STORE_MODE)?;
    upsert_metadata(
        transaction,
        "canonical_repo_root",
        &location.canonical_repo_root,
    )?;
    upsert_metadata(
        transaction,
        "repository_identity",
        &location.repository_identity,
    )?;
    upsert_metadata(transaction, "workspace_root", &location.workspace_root)?;
    upsert_metadata(transaction, timestamp_key, &Utc::now().to_rfc3339())?;
    Ok(())
}

/*
metadata key/value 하나를 insert-or-update한다.

metadata는 단순한 문자열 map이지만, 여러 저장 흐름에서 같은 key를 반복 갱신한다. `ON CONFLICT(key)`
절을 사용하면 caller가 "처음 쓰는 값인지, 기존 값을 갱신하는지"를 구분하지 않아도 된다. 이 함수는
작은 helper지만 schema version, mode, ledger version처럼 store 해석에 필요한 기준값을 쓰는 공통
입구이다.
*/
pub(super) fn upsert_metadata(
    transaction: &rusqlite::Transaction<'_>,
    key: &str,
    value: &str,
) -> Result<()> {
    transaction
        .execute(
            "INSERT INTO authority_metadata (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .with_context(|| format!("failed to update authority metadata `{key}`"))?;
    Ok(())
}

/*
shadow store에 mirror된 planning 문서들을 deterministic map으로 읽어온다.

`table_exists`를 먼저 확인하는 것은 이전 버전 DB나 아직 schema 초기화가 끝나지 않은 테스트 DB를
읽을 때의 방어 장치이다. shadow table이 없으면 "mirror가 없다"는 의미로 빈 map을 반환한다.

조회는 `ORDER BY relative_path`를 사용하고 결과 컨테이너도 `BTreeMap`이다. 둘 다 출력 순서를
안정화하기 위한 선택이다. planning 문서는 사람이 diff로 검토하는 일이 많기 때문에, DB가 반환하는
행 순서가 실행마다 달라지는 상황을 피해야 한다.
*/
pub(super) fn load_shadow_documents(connection: &Connection) -> Result<BTreeMap<String, String>> {
    if !table_exists(connection, "shadow_documents")? {
        return Ok(BTreeMap::new());
    }

    let mut statement = connection
        .prepare("SELECT relative_path, content FROM shadow_documents ORDER BY relative_path")
        .context("failed to read shadow-store documents")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate shadow-store documents")?;
    let mut documents = BTreeMap::new();
    for row in rows {
        let (relative_path, content) = row.context("failed to decode shadow-store row")?;
        documents.insert(relative_path, content);
    }

    Ok(documents)
}

/*
commit된 active planning 문서 snapshot을 모두 읽어온다.

`shadow_documents`가 파일시스템 mirror라면, `active_documents`는 authority DB가 현재 활성 workspace로
간주하는 확정본이다. repo-scoped flow에서는 draft를 staging한 뒤 commit하면 active snapshot이
바뀌고, 이후 TUI나 service는 이 active snapshot을 기준으로 결과 출력 파일과 authority 문서를 본다.

정렬과 `BTreeMap` 사용은 shadow load와 같은 이유이다. 같은 DB 상태는 항상 같은 iteration 순서를
만들어야 diff, 테스트, TUI rendering이 안정된다.
*/
pub(super) fn load_active_documents(connection: &Connection) -> Result<BTreeMap<String, String>> {
    let mut statement = connection
        .prepare("SELECT relative_path, content FROM active_documents ORDER BY relative_path")
        .context("failed to read active authority documents")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate active authority documents")?;
    let mut documents = BTreeMap::new();
    for row in rows {
        let (relative_path, content) = row.context("failed to decode active authority row")?;
        documents.insert(relative_path, content);
    }

    Ok(documents)
}

/*
active authority document map을 그대로 노출하는 얇은 별칭이다.

이 함수는 현재 `load_active_documents`에 바로 위임하지만 이름을 따로 둔다. 호출자 입장에서는
"active workspace의 일반 문서 map"을 읽는지, "authority 문서 저장소"를 읽는지 의도가 다를 수 있기
때문이다. 같은 구현을 공유하더라도 adapter 내부 API 이름으로 경계 의미를 남긴다.
*/
pub(super) fn load_active_authority_documents(
    connection: &Connection,
) -> Result<BTreeMap<String, String>> {
    load_active_documents(connection)
}

/*
active documents에서 `PlanningWorkspaceLoadRecord`를 구성한다.

workspace port가 필요로 하는 load record는 전체 파일 map이 아니라 현재 결과 출력 markdown이다.
그래서 active snapshot 전체를 읽은 뒤 `RESULT_OUTPUT_FILE_PATH`만 골라 optional field에 넣는다.
파일이 없으면 `None`이 되며, 이는 아직 결과 문서가 생성되지 않은 정상 상태를 뜻한다.
*/
pub(super) fn load_active_workspace_record(
    connection: &Connection,
) -> Result<PlanningWorkspaceLoadRecord> {
    let documents = load_active_documents(connection)?;
    Ok(PlanningWorkspaceLoadRecord {
        result_output_markdown: documents.get(RESULT_OUTPUT_FILE_PATH).cloned(),
    })
}

/*
direction authority snapshot을 DB에서 복원한다.

snapshot은 direction catalog 본문과 planning revision metadata의 조합이다. direction catalog가 없으면
아직 direction authority가 초기화되지 않은 상태이므로 `Ok(None)`을 반환한다. catalog는 있는데
`planning_revision` metadata가 없으면 이전 schema나 초기 상태로 보고 0을 사용한다.
*/
pub(super) fn load_direction_authority_snapshot_from_connection(
    connection: &Connection,
) -> Result<Option<PlanningDirectionAuthoritySnapshot>> {
    let Some(directions) = load_direction_catalog_from_connection(connection)? else {
        return Ok(None);
    };
    let planning_revision =
        read_metadata_i64_connection(connection, "planning_revision")?.unwrap_or(0);
    Ok(Some(PlanningDirectionAuthoritySnapshot {
        planning_revision,
        directions,
    }))
}

/*
direction authority 테이블들을 domain의 `DirectionCatalogDocument`로 다시 조립한다.

저장 구조는 config row 하나와 direction row 여러 개로 나뉜다. config row에는 catalog 전체에 적용되는
format version과 queue-idle 설정이 들어 있고, `planning_directions`에는 각 direction의 JSON 원문이
순서와 함께 들어 있다. 이 함수는 그 둘을 합쳐 application 계층이 기대하는 catalog 문서 형태로
복원한다.

`direction_authority_exists`를 먼저 확인하는 이유는 "authority가 없음"과 "authority는 있는데 direction이
0개"를 구분하기 위해서이다. 현재 schema에서는 config row 존재가 direction authority snapshot의
존재 신호이다.
*/
pub(super) fn load_direction_catalog_from_connection(
    connection: &Connection,
) -> Result<Option<DirectionCatalogDocument>> {
    if !direction_authority_exists(connection)? {
        return Ok(None);
    }
    let (version, queue_idle_policy, queue_idle_prompt_path) = connection
        .query_row(
            "SELECT version, queue_idle_policy, queue_idle_prompt_path
             FROM planning_direction_config
             WHERE config_key = 'default'",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)? as u32,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .context("failed to read planning direction config")?
        .unwrap_or((PLANNING_FORMAT_VERSION, "stop".to_string(), String::new()));
    let mut statement = connection
        .prepare(
            "SELECT direction_id, content_json
             FROM planning_directions
             ORDER BY direction_order ASC, direction_id ASC",
        )
        .context("failed to read planning direction rows")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate planning direction rows")?;
    let mut directions = Vec::new();
    /*
        row에는 `direction_id` column과 `content_json`이 함께 있지만, 복원 결과는 JSON 안의 domain 구조를
    신뢰한다. `direction_id`는 오류 메시지에 붙여 어느 행의 JSON decode가 실패했는지 보여주는
    진단 정보로 사용된다.
    */
    for row in rows {
        let (direction_id, content_json) =
            row.context("failed to decode planning direction row")?;
        directions.push(serde_json::from_str(&content_json).with_context(|| {
            format!("failed to deserialize planning direction row `{direction_id}`")
        })?);
    }
    /*
        queue-idle 설정은 DB column 두 개로 저장되어 있지만 domain 타입은 structured enum/record이다.
    작은 JSON value로 다시 감싼 뒤 serde가 domain 타입으로 decode하게 해서, 문자열 policy 해석 규칙을
    이 store 함수 안에 중복 구현하지 않는다.
    */
    let queue_idle = serde_json::from_value(serde_json::json!({
        "policy": queue_idle_policy,
        "prompt_path": queue_idle_prompt_path,
    }))
    .context("failed to decode planning direction queue-idle config")?;

    Ok(Some(DirectionCatalogDocument {
        version,
        queue_idle,
        directions,
    }))
}

/*
active snapshot에서 특정 문서 하나만 읽는다.

대부분의 load 함수는 전체 map을 복원하지만, 일부 호출자는 상대 경로 하나의 본문만 필요하다. 이
helper는 `OptionalExtension`을 사용해 row 없음과 SQL 오류를 분리한다. row가 없으면 정상적으로
`Ok(None)`이고, DB 조회 자체가 실패하면 context가 붙은 error가 된다.
*/
pub(super) fn load_active_document(
    connection: &Connection,
    relative_path: &str,
) -> Result<Option<String>> {
    connection
        .query_row(
            "SELECT content FROM active_documents WHERE relative_path = ?1",
            params![relative_path],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .with_context(|| format!("failed to read active authority document `{relative_path}`"))
}

/*
task authority snapshot을 DB에서 복원한다.

task authority snapshot은 세 가지 조각의 조합이다.
1. `planning_tasks`에 저장된 `TaskAuthorityDocument`
2. `planning_queue_projection`에 저장된 현재 queue 계산 결과
3. `authority_metadata`에 저장된 `planning_revision`

task 문서가 없으면 아직 task authority가 초기화되지 않은 상태이므로 `Ok(None)`이다. 반대로 task
문서는 있는데 queue projection이 없으면, 이전 schema나 부분 초기화 상태를 고려해 빈 projection을
사용한다. 이렇게 하면 application 계층은 snapshot을 받았을 때 queue field가 항상 존재한다고
가정할 수 있다.
*/
pub(super) fn load_task_authority_snapshot_from_connection(
    connection: &Connection,
) -> Result<Option<PlanningTaskAuthoritySnapshot>> {
    let Some(task_authority) = load_task_authority_from_connection(connection)? else {
        return Ok(None);
    };
    let queue_projection =
        load_queue_projection_from_connection(connection)?.unwrap_or_else(empty_queue_projection);
    let planning_revision =
        read_metadata_i64_connection(connection, "planning_revision")?.unwrap_or(0);
    Ok(Some(PlanningTaskAuthoritySnapshot {
        planning_revision,
        task_authority,
        queue_projection,
    }))
}

/*
`planning_tasks` 행들을 domain의 `TaskAuthorityDocument`로 복원한다.

저장할 때 task row는 조회용 column들과 `content_json`을 함께 갖다. 복원에서는 JSON 원문을
신뢰한다. column들은 SQL 조회/정렬/인덱싱을 위한 projection이고, domain 객체의 전체 형태는
`content_json`에 보존되어 있기 때문이다. `task_id` column은 JSON decode 오류를 설명하는 context로
사용한다.

version은 `authority_metadata`의 task ledger version에서 읽는다. 값이 없으면 format 기본 버전을
사용해 오래된 DB도 읽을 수 있게 한다.
*/
pub(super) fn load_task_authority_from_connection(
    connection: &Connection,
) -> Result<Option<TaskAuthorityDocument>> {
    if !task_authority_exists(connection)? {
        return Ok(None);
    }

    let version = read_metadata_i64_connection(connection, TASK_LEDGER_VERSION_METADATA_KEY)?
        .unwrap_or(i64::from(PLANNING_FORMAT_VERSION)) as u32;
    let mut statement = connection
        .prepare(
            "SELECT task_id, content_json
             FROM planning_tasks
             ORDER BY task_order ASC, task_id ASC",
        )
        .context("failed to read planning task rows")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .context("failed to iterate planning task rows")?;
    let mut tasks = Vec::new();
    for row in rows {
        let (task_id, content_json) = row.context("failed to decode planning task row")?;
        tasks.push(
            serde_json::from_str(&content_json)
                .with_context(|| format!("failed to deserialize planning task row `{task_id}`"))?,
        );
    }

    Ok(Some(TaskAuthorityDocument { version, tasks }))
}

/*
queue projection rows를 `PriorityQueueProjection` 구조로 복원한다.

`planning_queue_projection` 테이블은 active/proposed/skipped를 같은 schema에 담는다. bucket과
item_kind가 row 의미를 나누고, `content_json`은 각 bucket에 맞는 projection 타입으로 decode된다.
이 함수는 bucket을 기준으로 세 Vec에 분배한다.

알 수 없는 bucket은 무시한다. 이는 forward compatibility를 위한 느슨한 처리이다. 새 bucket이
추가된 DB를 오래된 binary가 읽을 때 전체 load를 실패시키기보다, 현재 binary가 이해하는 bucket만
복원한다.
*/
pub(super) fn load_queue_projection_from_connection(
    connection: &Connection,
) -> Result<Option<PriorityQueueProjection>> {
    if !task_authority_exists(connection)? {
        return Ok(None);
    }

    let mut active_tasks = Vec::new();
    let mut proposed_tasks = Vec::new();
    let mut skipped_tasks = Vec::new();
    let mut statement = connection
        .prepare(
            "SELECT bucket, task_id, content_json
             FROM planning_queue_projection
             ORDER BY bucket ASC, rank ASC, task_id ASC",
        )
        .context("failed to read planning queue projection")?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .context("failed to iterate planning queue projection")?;
    /*
        row의 `task_id`는 projection JSON에도 들어 있지만 오류 메시지를 위해 column 값을 함께 읽는다.
    queue projection은 task authority 문서의 파생 결과라 JSON decode가 실패하면 DB snapshot 자체가
    깨진 것이므로, 어느 bucket/task에서 실패했는지 최대한 좁혀 준다.
    */
    for row in rows {
        let (bucket, task_id, content_json) =
            row.context("failed to decode planning queue projection row")?;
        match bucket.as_str() {
            "active" => {
                active_tasks.push(
                    serde_json::from_str::<PriorityQueueTask>(&content_json).with_context(
                        || format!("failed to deserialize active queue projection `{task_id}`"),
                    )?,
                );
            }
            "proposed" => {
                proposed_tasks.push(
                    serde_json::from_str::<PriorityQueueTask>(&content_json).with_context(
                        || format!("failed to deserialize proposed queue projection `{task_id}`"),
                    )?,
                );
            }
            "skipped" => {
                skipped_tasks.push(
                    serde_json::from_str::<PriorityQueueSkippedTask>(&content_json).with_context(
                        || format!("failed to deserialize skipped queue projection `{task_id}`"),
                    )?,
                );
            }
            _ => {}
        }
    }

    Ok(Some(PriorityQueueProjection {
        // active queue의 첫 항목이 TUI와 worker가 우선 볼 다음 task가 된다.
        next_task: active_tasks.first().cloned(),
        active_tasks,
        proposed_tasks,
        skipped_tasks,
    }))
}

/*
DB에 task authority snapshot이 존재하는지 확인한다.

가장 명확한 신호는 `TASK_LEDGER_VERSION_METADATA_KEY` metadata이다. 다만 이전 버전 DB나 partial write
상황에서는 metadata 없이 `planning_tasks` row만 있을 수 있으므로, fallback으로 task row 존재도
확인한다. 이 함수는 load 계열에서 `None`과 실제 빈 document를 구분하는 gate 역할을 한다.
*/
pub(super) fn task_authority_exists(connection: &Connection) -> Result<bool> {
    if read_metadata_string_connection(connection, TASK_LEDGER_VERSION_METADATA_KEY)?.is_some() {
        return Ok(true);
    }
    connection
        .query_row("SELECT 1 FROM planning_tasks LIMIT 1", [], |_| Ok(()))
        .optional()
        .context("failed to inspect planning task authority")
        .map(|value| value.is_some())
}

/*
queue projection이 없을 때 사용할 구조적으로 완전한 빈 projection을 만든다.

`PriorityQueueProjection`은 option이 아니라 내부 Vec들을 가진 값이므로, caller가 매번 None 처리를
반복하지 않게 이 helper에서 빈 active/proposed/skipped 목록과 `next_task: None`을 함께 제공한다.
*/
pub(super) fn empty_queue_projection() -> PriorityQueueProjection {
    PriorityQueueProjection {
        next_task: None,
        active_tasks: Vec::new(),
        proposed_tasks: Vec::new(),
        skipped_tasks: Vec::new(),
    }
}

/*
direction catalog 변경 후 task authority가 가리키는 direction 참조를 정리한다.

task는 반드시 존재하는 direction에 속해야 한다. direction authority가 교체되거나 지워지면 기존 task 중
사라진 direction을 참조하는 것들이 생길 수 있다. 이 함수는 현재 task authority를 읽고, 유효한
direction id 집합에 맞지 않는 task를 제거한 뒤, 남은 task의 depends_on/blocked_by에서도 제거된 task를
참조하는 edge를 지운다.

queue projection은 pruning 후 `empty_queue_projection`으로 초기화한다. task 집합이 바뀌면 기존 rank와
next task 계산은 더 이상 신뢰할 수 없으므로, 다음 계산 흐름이 새 projection을 만들게 하는 것이 안전한다.
*/
pub(super) fn reconcile_task_authority_with_directions(
    transaction: &rusqlite::Transaction<'_>,
    directions: Option<&DirectionCatalogDocument>,
) -> Result<()> {
    let Some(mut task_authority) = load_task_authority_from_connection(transaction)? else {
        return Ok(());
    };
    let direction_ids = match directions {
        Some(directions) => direction_ids(directions),
        None => BTreeSet::new(),
    };
    if !prune_task_authority_to_direction_ids(&mut task_authority, &direction_ids) {
        return Ok(());
    }
    replace_task_authority_tables(transaction, &task_authority, &empty_queue_projection())?;
    Ok(())
}

/*
direction catalog에서 유효한 direction id 집합만 추출한다.

이 helper는 task pruning과 validation에서 "현재 살아 있는 direction"의 기준을 만든다. id는 trim해서
저장한다. direction 문서 작성 과정에서 공백이 섞여도 DB의 task direction_id 비교는 정규화된
문자열끼리 이루어져야 하기 때문이다.
*/
pub(super) fn direction_ids(directions: &DirectionCatalogDocument) -> BTreeSet<String> {
    directions
        .directions
        .iter()
        .map(|direction| direction.id.trim().to_string())
        .collect()
}

/*
direction authority tables를 새 catalog 문서로 전체 교체한다.

direction authority는 config row 하나와 direction row 여러 개로 나뉘어 저장된다. config row에는 catalog
전체 version과 queue idle 정책이 들어가고, 각 direction row에는 조회용 column과 JSON 원문이 함께
들어간다. task 저장과 마찬가지로 SQL에서 자주 볼 필드는 column으로 풀고, domain 복원에는
`content_json`을 사용한다.

먼저 기존 row를 모두 지우는 이유는 삭제된 direction을 정확히 반영하기 위해서이다. direction은 개수가
많지 않고 catalog 전체가 하나의 권위 문서이므로, 부분 upsert보다 전체 재생성이 의미가 더 분명한다.
*/
pub(super) fn replace_direction_authority_tables(
    transaction: &rusqlite::Transaction<'_>,
    directions: &DirectionCatalogDocument,
) -> Result<()> {
    clear_direction_authority_rows(transaction)?;
    transaction
        .execute(
            "INSERT INTO planning_direction_config
             (config_key, version, queue_idle_policy, queue_idle_prompt_path)
             VALUES ('default', ?1, ?2, ?3)",
            params![
                directions.version,
                directions.queue_idle.policy.label(),
                directions.queue_idle.prompt_path.trim(),
            ],
        )
        .context("failed to persist planning direction config")?;
    for (index, direction) in directions.directions.iter().enumerate() {
        let direction_id = direction.id.trim();
        transaction
            .execute(
                "INSERT INTO planning_directions
                 (direction_id, direction_order, title, state, detail_doc_path, content_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    direction_id,
                    index as i64,
                    direction.title.trim(),
                    direction.state.label(),
                    direction.detail_doc_path.trim(),
                    serde_json::to_string(direction)
                        .context("failed to serialize planning direction row")?,
                ],
            )
            .with_context(|| format!("failed to persist planning direction `{direction_id}`"))?;
    }
    /*
        `direction_authority_version`은 load 쪽의 존재 판단에는 직접 쓰이지 않지만, DB를 열어 보는 도구나
    미래 migration이 현재 저장된 direction catalog version을 빠르게 확인할 수 있게 하는 metadata이다.
    */
    upsert_metadata(
        transaction,
        "direction_authority_version",
        &directions.version.to_string(),
    )?;
    Ok(())
}

/*
direction authority를 비운 뒤 metadata version을 0으로 표시한다.

row를 삭제하는 것만으로도 `direction_authority_exists`는 false를 반환한다. 여기에 version 0 metadata를
쓰는 것은 "명시적으로 비워진 상태"를 store metadata에서도 읽을 수 있게 하기 위한 표식이다.
*/
pub(super) fn clear_direction_authority_tables(
    transaction: &rusqlite::Transaction<'_>,
) -> Result<()> {
    clear_direction_authority_rows(transaction)?;
    upsert_metadata(transaction, "direction_authority_version", "0")?;
    Ok(())
}

/*
direction authority의 실제 row들을 삭제한다.

direction rows를 먼저 지우고 config를 나중에 지우면, 중간 실패가 발생하더라도 config만 남아 있는 상태를
줄일 수 있다. 이 함수는 보통 외부 transaction 안에서 호출되므로 최종 원자성은 caller의 commit이
보장한다.
*/
fn clear_direction_authority_rows(transaction: &rusqlite::Transaction<'_>) -> Result<()> {
    transaction
        .execute("DELETE FROM planning_directions", [])
        .context("failed to clear planning direction rows")?;
    transaction
        .execute("DELETE FROM planning_direction_config", [])
        .context("failed to clear planning direction config")?;
    Ok(())
}

/*
direction authority가 DB에 존재하는지 확인한다.

현재 존재 신호는 `planning_directions`에 최소 한 row가 있는지이다. config row만으로 판단하지 않는
이유는 config는 기본값이나 metadata 성격이 강하고, 실제 direction catalog의 핵심은 direction 목록이기
때문이다.
*/
fn direction_authority_exists(connection: &Connection) -> Result<bool> {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM planning_directions LIMIT 1)",
            [],
            |row| row.get::<_, i64>(0),
        )
        .map(|exists| exists != 0)
        .context("failed to inspect planning direction rows")
}

/*
task authority 문서를 현재 유효한 direction id 집합에 맞게 in-place로 정리한다.

이 함수는 두 단계로 동작한다.
1. 존재하지 않는 direction을 참조하는 task를 제거하고, 제거된 task id를 모은다.
2. 남은 task들의 `depends_on` / `blocked_by`에서 제거된 task id를 참조하는 edge를 삭제한다.

반환값은 실제로 문서가 바뀌었는지 여부이다. caller는 false면 DB rewrite를 생략할 수 있고, true면
정리된 task authority와 빈 queue projection을 다시 저장한다. 빈 direction id 집합을 넘기면 모든 task가
제거되므로, direction authority가 삭제된 경우에도 같은 helper를 재사용할 수 있다.
*/
pub(super) fn prune_task_authority_to_direction_ids(
    task_authority: &mut TaskAuthorityDocument,
    direction_ids: &BTreeSet<String>,
) -> bool {
    let mut removed_task_ids = BTreeSet::new();
    task_authority.tasks.retain(|task| {
        let keep = direction_ids.contains(task.direction_id.trim());
        if !keep {
            removed_task_ids.insert(task.id.trim().to_string());
        }
        keep
    });
    if removed_task_ids.is_empty() {
        return false;
    }
    for task in &mut task_authority.tasks {
        task.depends_on
            .retain(|task_id| !removed_task_ids.contains(task_id.trim()));
        task.blocked_by
            .retain(|task_id| !removed_task_ids.contains(task_id.trim()));
    }
    true
}

pub(super) fn load_review_center_thread_reviews_rows(
    connection: &Connection,
    workspace_root: &str,
    thread_id: &str,
) -> Result<Vec<ReviewCenterThreadProjection>> {
    let mut statement = connection
        .prepare(
            "SELECT thread_id, review_id, review_label, review_state, review_summary,
                    requested_at, updated_at, handoff_target, handoff_note
             FROM review_center_thread_reviews
             WHERE workspace_root = ?1 AND thread_id = ?2
             ORDER BY requested_at ASC, updated_at ASC, review_id ASC",
        )
        .context("failed to prepare review center thread review query")?;
    let rows = statement
        .query_map(params![workspace_root, thread_id], |row| {
            Ok(ReviewCenterThreadProjection {
                thread_id: row.get(0)?,
                review_id: row.get(1)?,
                review_label: row.get(2)?,
                review_state: row.get(3)?,
                review_summary: row.get(4)?,
                requested_at: row.get(5)?,
                updated_at: row.get(6)?,
                handoff_target: row.get(7)?,
                handoff_note: row.get(8)?,
            })
        })
        .context("failed to iterate review center thread review rows")?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("failed to decode review center thread review rows")
}

pub(super) fn load_review_center_pending_inbox_rows(
    connection: &Connection,
    workspace_root: &str,
) -> Result<Vec<ReviewCenterInboxItem>> {
    let mut statement = connection
        .prepare(
            "SELECT review_id, thread_id, inbox_state, summary, requested_at,
                    last_activity_at, handoff_target
             FROM review_center_inbox
             WHERE workspace_root = ?1
             ORDER BY requested_at DESC, review_id ASC",
        )
        .context("failed to prepare review center inbox query")?;
    let rows = statement
        .query_map(params![workspace_root], |row| {
            Ok(ReviewCenterInboxItem {
                review_id: row.get(0)?,
                thread_id: row.get(1)?,
                inbox_state: row.get(2)?,
                summary: row.get(3)?,
                requested_at: row.get(4)?,
                last_activity_at: row.get(5)?,
                handoff_target: row.get(6)?,
            })
        })
        .context("failed to iterate review center inbox rows")?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("failed to decode review center inbox rows")
}

const RECENT_REVIEW_HISTORY_LIMIT: i64 = 100;

pub(super) fn load_review_center_recent_history_rows(
    connection: &Connection,
    workspace_root: &str,
) -> Result<Vec<ReviewCenterHistoryEntry>> {
    let mut statement = connection
        .prepare(
            "SELECT review_id, thread_id, event_kind, summary, recorded_at
             FROM review_center_history
             WHERE workspace_root = ?1
             ORDER BY recorded_at DESC, sequence DESC
             LIMIT ?2",
        )
        .context("failed to prepare review center history query")?;
    let rows = statement
        .query_map(
            params![workspace_root, RECENT_REVIEW_HISTORY_LIMIT],
            |row| {
                Ok(ReviewCenterHistoryEntry {
                    review_id: row.get(0)?,
                    thread_id: row.get(1)?,
                    event_kind: row.get(2)?,
                    summary: row.get(3)?,
                    recorded_at: row.get(4)?,
                })
            },
        )
        .context("failed to iterate review center history rows")?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("failed to decode review center history rows")
}

pub(super) fn upsert_review_center_thread_review_row(
    transaction: &rusqlite::Transaction<'_>,
    workspace_root: &str,
    review: &ReviewCenterThreadProjection,
) -> Result<()> {
    transaction
        .execute(
            "INSERT INTO review_center_thread_reviews (
                workspace_root, thread_id, review_id, review_label, review_state, review_summary,
                requested_at, updated_at, handoff_target, handoff_note
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(workspace_root, thread_id, review_id) DO UPDATE SET
                review_label = excluded.review_label,
                review_state = excluded.review_state,
                review_summary = excluded.review_summary,
                requested_at = excluded.requested_at,
                updated_at = excluded.updated_at,
                handoff_target = excluded.handoff_target,
                handoff_note = excluded.handoff_note",
            params![
                workspace_root,
                review.thread_id,
                review.review_id,
                review.review_label,
                review.review_state,
                review.review_summary,
                review.requested_at,
                review.updated_at,
                review.handoff_target,
                review.handoff_note,
            ],
        )
        .context("failed to upsert review center thread review row")?;
    Ok(())
}

pub(super) fn replace_review_center_pending_inbox_rows(
    transaction: &rusqlite::Transaction<'_>,
    workspace_root: &str,
    inbox: &[ReviewCenterInboxItem],
) -> Result<()> {
    transaction
        .execute(
            "DELETE FROM review_center_inbox WHERE workspace_root = ?1",
            params![workspace_root],
        )
        .context("failed to clear review center inbox rows")?;
    for item in inbox {
        upsert_review_center_inbox_row(transaction, workspace_root, item)?;
    }
    Ok(())
}

pub(super) fn upsert_review_center_inbox_row(
    transaction: &rusqlite::Transaction<'_>,
    workspace_root: &str,
    item: &ReviewCenterInboxItem,
) -> Result<()> {
    transaction
        .execute(
            "INSERT INTO review_center_inbox (
                workspace_root, review_id, thread_id, inbox_state, summary,
                requested_at, last_activity_at, handoff_target
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(workspace_root, thread_id, review_id) DO UPDATE SET
                inbox_state = excluded.inbox_state,
                summary = excluded.summary,
                requested_at = excluded.requested_at,
                last_activity_at = excluded.last_activity_at,
                handoff_target = excluded.handoff_target",
            params![
                workspace_root,
                item.review_id,
                item.thread_id,
                item.inbox_state,
                item.summary,
                item.requested_at,
                item.last_activity_at,
                item.handoff_target,
            ],
        )
        .context("failed to upsert review center inbox row")?;
    Ok(())
}

pub(super) fn delete_review_center_inbox_row(
    transaction: &rusqlite::Transaction<'_>,
    workspace_root: &str,
    review: &ReviewCenterThreadProjection,
) -> Result<()> {
    transaction
        .execute(
            "DELETE FROM review_center_inbox
             WHERE workspace_root = ?1 AND review_id = ?2 AND thread_id = ?3",
            params![workspace_root, review.review_id, review.thread_id],
        )
        .context("failed to delete review center inbox row")?;
    Ok(())
}

pub(super) fn append_review_center_history_row(
    transaction: &rusqlite::Transaction<'_>,
    workspace_root: &str,
    entry: &ReviewCenterHistoryEntry,
) -> Result<()> {
    transaction
        .execute(
            "INSERT INTO review_center_history (
                workspace_root, review_id, thread_id, event_kind, summary, recorded_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                workspace_root,
                entry.review_id,
                entry.thread_id,
                entry.event_kind,
                entry.summary,
                entry.recorded_at,
            ],
        )
        .context("failed to append review center history row")?;
    Ok(())
}
