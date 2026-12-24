/*
 * session_detail/store.rs는 parallel agent session detail의 persistence adapter다.
 * planning authority runtime store를 source of truth로 갱신하고, pool root의 `.agent-sessions`
 * JSON mirror를 recovery/debug용 durable trace로 유지한다.
 */
use std::path::{Path, PathBuf};

use crate::application::port::outbound::parallel_mode_runtime_port::ParallelModeRuntimePort;
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityPort;
use crate::domain::parallel_mode::{
    ParallelModeAgentSessionDetailSnapshot, ParallelModeAgentSessionHistoryEntry,
    ParallelModeSlotLeaseSnapshot,
};

use super::lease_session_key;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AgentSessionDetailStoreWriteOutcome {
    AuthorityRejected { error: String },
    AuthorityCommitted { mirror_warning: Option<String> },
}

pub(super) struct AgentSessionDetailRecordUpdateOutcome {
    pub(super) detail: ParallelModeAgentSessionDetailSnapshot,
    pub(super) mirror_warning: Option<String>,
}

impl AgentSessionDetailRecordUpdateOutcome {
    fn into_detail(self) -> ParallelModeAgentSessionDetailSnapshot {
        if let Some(warning) = self.mirror_warning {
            tracing::warn!(warning = %warning, "agent session detail mirror projection failed");
        }
        self.detail
    }
}

const MAX_SESSION_HISTORY_ENTRIES: usize = 200;

pub(super) fn push_session_history(
    detail: &mut ParallelModeAgentSessionDetailSnapshot,
    state_label: &str,
    timestamp: String,
    summary: String,
) {
    /*
    session detail의 history는 supervisor detail, distributor completion feed,
    recovery 화면이 공통으로 읽는 시간순 사건 목록이다. 같은 상태와 같은 summary가 연속으로
    반복되면 UI에는 의미 없는 중복 줄만 늘어나므로, 마지막 entry와 완전히 같은 전이는 기록하지
    않는다. timestamp가 달라도 운영자가 보는 의미가 같으면 하나의 사건으로 취급하는 설계이다.
    */
    if detail
        .history
        .last()
        .is_some_and(|entry| entry.state_label == state_label && entry.summary == summary)
    {
        return;
    }

    detail
        .history
        .push(ParallelModeAgentSessionHistoryEntry::new(
            state_label,
            timestamp,
            summary,
        ));
    // 검토를 기다리는 배송은 며칠 동안 주기적으로 다시 확인한다. 그 기록이 끝없이 늘지 않게 오래된 것부터 버린다.
    let excess = detail
        .history
        .len()
        .saturating_sub(MAX_SESSION_HISTORY_ENTRIES);
    detail.history.drain(..excess);
}

/*
이 helper는 session detail의 read-modify-write 패턴을 한곳에 모은다. 상위
`session_detail.rs` 함수들은 assigned, running, commit_ready, integrating 같은 구체 상태만
정하고, 기존 detail을 읽고 mutate closure를 적용하고 authority store와 파일 mirror에 쓰는
반복 규칙은 여기로 위임한다.

closure가 `Option<ParallelModeAgentSessionDetailSnapshot>`을 받는 이유는 새 session의 최초
기록과 기존 session의 상태 갱신을 같은 함수로 처리하기 위해서이다. caller가 "없으면 새로
만들기"와 "있으면 이어 쓰기"를 각 상태별 의미에 맞게 결정한다.
*/
pub(super) fn update_agent_session_detail_record<F>(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    pool_root: &Path,
    lease: &ParallelModeSlotLeaseSnapshot,
    mutate: F,
) -> Result<ParallelModeAgentSessionDetailSnapshot, String>
where
    F: FnOnce(
        Option<ParallelModeAgentSessionDetailSnapshot>,
    ) -> ParallelModeAgentSessionDetailSnapshot,
{
    update_agent_session_detail_record_with_outcome(
        planning_authority,
        runtime,
        workspace_dir,
        pool_root,
        lease,
        mutate,
    )
    .map(AgentSessionDetailRecordUpdateOutcome::into_detail)
}

pub(super) fn update_agent_session_detail_record_with_outcome<F>(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    pool_root: &Path,
    lease: &ParallelModeSlotLeaseSnapshot,
    mutate: F,
) -> Result<AgentSessionDetailRecordUpdateOutcome, String>
where
    F: FnOnce(
        Option<ParallelModeAgentSessionDetailSnapshot>,
    ) -> ParallelModeAgentSessionDetailSnapshot,
{
    /*
    session_key는 lease generation과 slot 정체성을 묶는 안정 키이다. authority lookup은
    lease에서 계산한 session_key를 사용하고, legacy mirror fallback은 아래 identity gate에서
    lease의 나머지 불변 필드까지 확인한다.
    */
    let current = read_current_agent_session_detail_record(
        planning_authority,
        runtime,
        workspace_dir,
        pool_root,
        lease,
    )?;
    let detail = mutate(current);
    match write_agent_session_detail_record(
        planning_authority,
        runtime,
        workspace_dir,
        pool_root,
        &detail,
    ) {
        AgentSessionDetailStoreWriteOutcome::AuthorityRejected { error } => Err(error),
        AgentSessionDetailStoreWriteOutcome::AuthorityCommitted { mirror_warning } => {
            Ok(AgentSessionDetailRecordUpdateOutcome {
                detail,
                mirror_warning,
            })
        }
    }
}

fn read_current_agent_session_detail_record(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    pool_root: &Path,
    lease: &ParallelModeSlotLeaseSnapshot,
) -> Result<Option<ParallelModeAgentSessionDetailSnapshot>, String> {
    let session_key = lease_session_key(lease);
    let snapshot = planning_authority
        .load_runtime_projections(workspace_dir)
        .map_err(|error| {
            format!("failed to load authoritative agent session detail `{session_key}`: {error}")
        })?;
    let current = snapshot
        .session_details
        .into_iter()
        .find(|detail| detail.session_key == session_key);
    if current.is_some() {
        return Ok(current);
    }

    // A mirror-only record can seed an authority row created by an older runtime. Once
    // authority has a row, this fallback is never consulted again. Sanitized filenames
    // are not unique identities, so decoded legacy content must also match every immutable
    // lease field shared by the session detail schema.
    let legacy = read_agent_session_detail_record(runtime, pool_root, &session_key);
    if legacy
        .as_ref()
        .is_some_and(|detail| !legacy_session_detail_matches_lease(detail, lease))
    {
        tracing::warn!(session_key = %session_key, "ignored mismatched legacy session detail mirror");
        return Ok(None);
    }
    Ok(legacy)
}

fn legacy_session_detail_matches_lease(
    detail: &ParallelModeAgentSessionDetailSnapshot,
    lease: &ParallelModeSlotLeaseSnapshot,
) -> bool {
    detail.session_key == lease_session_key(lease)
        && detail.slot_id == lease.slot_id
        && detail.agent_id == lease.agent_id
        && detail.task_id == lease.task_id
        && detail.task_title == lease.task_title
        && detail.branch_name == lease.branch_name
        && detail.worktree_path == lease.worktree_path
        && detail.lease_started_at == lease.leased_at
}

/*
read 경로는 파일 mirror를 best-effort projection으로 읽는다. authoritative 최신
상태는 planning authority store에 있지만, parallel supervisor와 여러 recovery 테스트는 pool
root 아래의 JSON mirror를 통해 runtime session history를 빠르게 복원한다. 파일이 없거나
깨졌으면 `None`으로 접어 caller가 새 detail을 만들거나 authority-backed snapshot을 계속 쓰게
한다.
*/
pub fn read_agent_session_detail_record(
    runtime: &dyn ParallelModeRuntimePort,
    pool_root: &Path,
    session_key: &str,
) -> Option<ParallelModeAgentSessionDetailSnapshot> {
    let relative = agent_session_detail_record_relative_path(session_key);
    let content = runtime
        .read_runtime_mirror_optional(pool_root, &relative)
        .ok()??;
    // mirror parse 실패는 authority-backed state를 계속 쓰게 하기 위해 absence로 접는다.
    serde_json::from_str(&content).ok()
}

/*
write 경로는 두 저장소를 함께 갱신한다. 먼저 planning authority의 runtime
session detail store에 upsert해 application의 source of truth를 갱신하고, 그 다음 pool root
아래 JSON mirror를 쓴다. authority write가 실패하면 파일 mirror만 앞서가는 split-brain
상태가 생길 수 있으므로 즉시 오류를 반환한다.

반대로 파일 mirror 쓰기는 authority 성공 뒤에 수행된다. mirror 실패는 authority commit과
분리된 warning으로 반환한다. 이 비대칭은 queue recovery와 supervisor rendering이 authority를
우선으로 보고 mirror는 호환성과 검사 편의를 위한 보조물로 다루는 현재 구조를 반영한다.
*/
pub(super) fn write_agent_session_detail_record(
    planning_authority: &dyn PlanningAuthorityPort,
    runtime: &dyn ParallelModeRuntimePort,
    workspace_dir: &str,
    pool_root: &Path,
    detail: &ParallelModeAgentSessionDetailSnapshot,
) -> AgentSessionDetailStoreWriteOutcome {
    /*
    `workspace_dir`를 authority port에 넘기는 이유는 adapter가 어느 repo와 runtime
    namespace에 기록해야 하는지 결정하게 하기 위해서이다. application service는 sqlite,
    file-backed store, test fake 같은 실제 구현을 알지 않고, port contract만 호출한다.
    */
    if let Err(error) = planning_authority.upsert_runtime_session_detail(workspace_dir, detail) {
        return AgentSessionDetailStoreWriteOutcome::AuthorityRejected {
            error: format!(
                "failed to store agent session detail `{}`: {error}",
                detail.session_key
            ),
        };
    }

    /*
    `.agent-sessions` 디렉터리는 pool root와 함께 움직이는 runtime mirror이다.
    slot worktree 내부가 아니라 pool root 아래에 두면 cleanup으로 worktree를 reset해도 session
    history가 보존되고, supervisor snapshot이 idle로 돌아간 slot의 직전 작업 이력을 계속 보여
    줄 수 있다.
    */
    let body = match serde_json::to_string_pretty(detail) {
        Ok(body) => body,
        Err(error) => {
            return AgentSessionDetailStoreWriteOutcome::AuthorityCommitted {
                mirror_warning: Some(format!(
                    "agent session detail `{}` committed to authority, but its runtime mirror could not be serialized: {error}",
                    detail.session_key
                )),
            };
        }
    };
    /*
    파일 mirror는 adapter의 pinned-root private atomic install로 교체한다. application이
    예측 가능한 temp path를 만들지 않으며, 중간에 프로세스가 종료되어도 기존 JSON을 절반만
    덮어쓴 상태로 남기지 않는다.
    */
    let mirror_warning = runtime
        .write_runtime_mirror_atomic(
            pool_root,
            &agent_session_detail_record_relative_path(&detail.session_key),
            &body,
        )
        .err()
        .map(|error| {
            format!(
                "agent session detail `{}` committed to authority, but its runtime mirror could not be persisted: {error}",
                detail.session_key
            )
        });

    AgentSessionDetailStoreWriteOutcome::AuthorityCommitted { mirror_warning }
}

/*
session history directory 이름은 pool root 내부의 runtime projection namespace이다.
lease 파일, distributor queue mirror와 같은 pool-local 운영 파일들과 나란히 두어, canonical repo
root와 별개로 parallel mode의 실행 상태를 한 위치에서 검사할 수 있게 한다.
*/
fn agent_session_history_dir(pool_root: &Path) -> PathBuf {
    pool_root.join(".agent-sessions")
}

fn agent_session_detail_record_relative_path(session_key: &str) -> PathBuf {
    agent_session_detail_record_path(Path::new(""), session_key)
}

/*
session_key는 slot/task/agent/branch 정보가 섞인 logical key라서 파일명으로 안전하지
않은 문자가 들어올 수 있다. 이 함수는 store key의 의미는 유지하되, 파일 경로에서는 ASCII
문자와 `-`, `_`만 남겨 platform-neutral JSON filename을 만든다. 같은 sanitization을 read와
write가 공유하므로 mirror lookup이 안정적으로 맞물린다.
*/
pub fn agent_session_detail_record_path(pool_root: &Path, session_key: &str) -> PathBuf {
    let mut filename = String::new();
    // session_key의 의미 있는 ASCII segment는 보존하고 path separator나 기호는 `_`로 접는다.
    for ch in session_key.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            filename.push(ch);
        } else {
            filename.push('_');
        }
    }

    agent_session_history_dir(pool_root).join(format!("{filename}.json"))
}
