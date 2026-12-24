// File sync는 admin facade가 accepted planning 문서를 workspace의 편집 가능한 파일로 내보내고 다시 읽어오는 경로다.
// 실제 쓰기/읽기는 workspace port를 통해 수행하고, planning 저장소 갱신은 facade helper에 맡긴다.
// Admin API는 실패 원인을 operator에게 그대로 보여 주므로 `Context`로 어느 파일 작업이 실패했는지 붙이고,
// parallel busy guard는 `bail!`로 즉시 중단한다.
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use anyhow::{Context, Result, anyhow};
use rand::RngCore;

// 이 파일은 `PlanningAdminFacadeService`에 export/apply 동작을 붙인다. 반환 outcome은 admin page/API가
// notice와 영향을 받은 path 목록을 표시하는 데 쓰는 얇은 DTO다.
use super::{PlanningAdminFacadeService, PlanningAdminFileSyncOutcome};
// Runtime projection snapshot에는 parallel slot lease와 distributor queue 상태가 함께 들어 있다. file sync는
// accepted 파일을 직접 덮어쓸 수 있으므로 이 snapshot으로 병렬 작업 중 여부를 먼저 검사한다.
#[cfg(test)]
use crate::application::port::outbound::planning_authority_port::PlanningAuthorityRuntimeProjectionSnapshot;
// 현재 admin file sync의 대상은 operator planning documents 중 result-output markdown이다. 상수를 써서 export
// 경로, apply 경로, notice path가 planning service 전체의 canonical path와 일치하게 한다.
use crate::application::service::planning::RESULT_OUTPUT_FILE_PATH;

// 이 impl은 admin facade의 파일 기반 편집 워크플로우를 담당한다. draft staging API와 달리
// "현재 accepted support file을 workspace에 꺼내 고친 뒤 다시 accepted documents에 반영"하는 운영자용 우회로다.
impl PlanningAdminFacadeService {
    // Accepted planning support file을 workspace 파일로 export한다. parallel worker가 같은 planning authority를
    // 수정 중이면 stale file을 내보낼 수 있으므로 guard를 먼저 통과해야 한다.
    pub fn export_active_files_for_edit(&self) -> Result<PlanningAdminFileSyncOutcome> {
        let paths = self.export_operator_planning_files()?;
        Ok(self.file_export_outcome(self.workspace_dir.as_str(), paths))
    }

    // workspace에 export된 파일을 다시 accepted operator documents로 적용한다. 이 경로는 draft validation/promotion이
    // 아니라 admin이 직접 support file을 동기화하는 명령이므로 missing file을 오류로 본다.
    pub fn apply_exported_files(&self) -> Result<PlanningAdminFileSyncOutcome> {
        let (paths, _planning_revision) = self.apply_operator_planning_files()?;
        Ok(self.file_apply_outcome(self.workspace_dir.as_str(), paths))
    }

    /*
     * 끝난 내보내기와 적용의 화면 결과이다. 직접 실행한 변경과 커널 명령으로 간 변경(plan 18 K4-9d-4)이 같은 결과를
     * 만든다. `directory` 는 파일이 있는 작업 공간이다. 커널 명령은 커널의 대표 checkout 을 쓴다. 그 폴더가 이
     * admin 의 작업 공간과 다르면 알림이 그 폴더를 말한다.
     */
    pub fn file_export_outcome(
        &self,
        directory: &str,
        paths: Vec<String>,
    ) -> PlanningAdminFileSyncOutcome {
        PlanningAdminFileSyncOutcome {
            notice: format!(
                "exported {} planning support files for editing{}",
                paths.len(),
                self.other_directory_note(directory)
            ),
            paths,
        }
    }

    pub fn file_apply_outcome(
        &self,
        directory: &str,
        paths: Vec<String>,
    ) -> PlanningAdminFileSyncOutcome {
        PlanningAdminFileSyncOutcome {
            notice: format!(
                "applied {} exported planning paths{}",
                paths.len(),
                self.other_directory_note(directory)
            ),
            paths,
        }
    }

    fn other_directory_note(&self, directory: &str) -> String {
        if directory == self.workspace_dir {
            String::new()
        } else {
            format!(" in `{directory}`")
        }
    }

    /*
     * 사용자의 파일 내보내기이다. admin 과 저장 명령 `export_planning_files` (plan 18 K4-9d-4)가 같은 길을 쓴다. 쓴
     * 파일의 경로(이 작업 공간 안)를 돌려준다.
     */
    pub fn export_operator_planning_files(&self) -> Result<Vec<String>> {
        self.ensure_default_authority()?;
        self.with_file_sync_guard("export planning support files", |_owner_token| {
            let documents = self.load_operator_planning_documents()?;
            self.planning_workspace_port
                .export_planning_file_sync_candidate(
                    self.workspace_dir.as_str(),
                    RESULT_OUTPUT_FILE_PATH,
                    &documents.result_output_markdown,
                    documents.observed_planning_revision,
                )
                .with_context(|| format!("failed to export {RESULT_OUTPUT_FILE_PATH}"))?;
            Ok(vec![RESULT_OUTPUT_FILE_PATH.to_string()])
        })
    }

    /*
     * 사용자의 파일 적용이다. admin 과 저장 명령 `apply_planning_files` 가 같은 길을 쓴다. 적용한 경로와 그 저장이 만든
     * planning revision 을 돌려준다. 내보낼 때 둔 revision 이 지금의 것과 다르면 저장이 낡은 revision 으로 거절한다.
     */
    pub fn apply_operator_planning_files(&self) -> Result<(Vec<String>, i64)> {
        self.ensure_default_authority()?;
        self.with_file_sync_guard("apply exported planning support files", |owner_token| {
            let exported = self
                .planning_workspace_port
                .load_planning_file_sync_candidate(
                    self.workspace_dir.as_str(),
                    RESULT_OUTPUT_FILE_PATH,
                )?
                .ok_or_else(|| anyhow!("missing exported file: {RESULT_OUTPUT_FILE_PATH}"))?;
            let mut documents = self.load_operator_planning_documents()?;
            documents.result_output_markdown = exported.body;
            documents.observed_planning_revision = exported.observed_planning_revision;
            let planning_revision =
                self.commit_operator_planning_documents_with_guard(documents, owner_token)?;
            Ok((vec![RESULT_OUTPUT_FILE_PATH.to_string()], planning_revision))
        })
    }

    fn with_file_sync_guard<T>(
        &self,
        action: &str,
        operation: impl FnOnce(&str) -> Result<T>,
    ) -> Result<T> {
        let mut token = [0_u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut token);
        let owner_token = token
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        self.planning_authority_port
            .acquire_admin_authority_mutation_guard(
                self.workspace_dir.as_str(),
                &owner_token,
                action,
            )?;
        let result = catch_unwind(AssertUnwindSafe(|| operation(&owner_token)));
        let release = self
            .planning_authority_port
            .release_admin_authority_mutation_guard(self.workspace_dir.as_str(), &owner_token);
        let result = match result {
            Ok(result) => result,
            Err(panic) => resume_unwind(panic),
        };
        match (result, release) {
            (Ok(value), Ok(())) => Ok(value),
            (Ok(_), Err(error)) => Err(error.context(
                "planning file sync completed but its runtime exclusion guard could not be released",
            )),
            (Err(error), Ok(())) => Err(error),
            (Err(error), Err(release_error)) => Err(anyhow!(
                "planning file sync failed: {error:#}; runtime exclusion guard release also failed: {release_error:#}"
            )),
        }
    }
}

// Parallel busy 설명은 guard의 정책을 문자열로 낮추는 helper다. lease를 먼저 검사하는 이유는 이미 실행/정리
// 중인 slot이 queue record보다 accepted 파일 충돌 위험을 더 직접적으로 나타내기 때문이다.
#[cfg(test)]
fn describe_parallel_busy(runtime: &PlanningAuthorityRuntimeProjectionSnapshot) -> Option<String> {
    // Leased/Running/CleanupPending은 모두 file sync가 끼어들면 안 되는 상태다. cleanup도 아직 authority state를
    // 정리하는 중일 수 있어 완료된 슬롯으로 취급하지 않는다.
    if let Some(lease) = runtime.slot_leases.values().find(|lease| {
        matches!(
            lease.state,
            crate::domain::parallel_mode::ParallelModeSlotLeaseState::Leased
                | crate::domain::parallel_mode::ParallelModeSlotLeaseState::Running
                | crate::domain::parallel_mode::ParallelModeSlotLeaseState::CleanupPending
        )
    }) {
        // slot id, state label, task id를 모두 넣어 operator가 어떤 병렬 lane을 기다리거나 정리해야 하는지 알 수 있게 한다.
        return Some(format!(
            "slot {} is {} for task {}",
            lease.slot_id,
            lease.state.label(),
            lease.task_id
        ));
    }
    // lease가 없더라도 distributor queue에 active record가 있으면 곧 slot 작업으로 이어질 수 있다. 이 경우에도
    // export/apply가 stale authority state를 기준으로 움직일 수 있어 차단한다.
    if let Some(record) = runtime
        .distributor_queue_records
        .iter()
        .find(|record| record.queue_state.is_active())
    {
        // queue item id와 task id를 노출해 아직 lease로 승격되지 않은 작업도 operator가 추적할 수 있게 한다.
        return Some(format!(
            "distributor item {} is {} for task {}",
            record.queue_item_id,
            record.queue_state.label(),
            record.task_id
        ));
    }
    None
}

#[cfg(test)]
fn write_candidate_file(
    workspace_dir: &str,
    relative_path: &str,
    body: &str,
    written_paths: &mut Vec<String>,
) -> Result<()> {
    let path = std::path::Path::new(workspace_dir).join(relative_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    std::fs::write(&path, body).with_context(|| format!("failed to write {}", path.display()))?;
    written_paths.push(relative_path.to_string());
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests {
    use super::test_support::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::application::port::outbound::planning_authority_port::PlanningAuthorityRuntimeProjectionSnapshot;

    use crate::domain::parallel_mode::{ParallelModeQueueItemState, ParallelModeSlotLeaseState};

    #[test]
    fn describe_parallel_busy_ignores_empty_and_terminal_runtime_state() {
        let runtime = PlanningAuthorityRuntimeProjectionSnapshot {
            distributor_queue_records: vec![
                queue_record("queue-idle", "task-idle", ParallelModeQueueItemState::Idle),
                queue_record("queue-done", "task-done", ParallelModeQueueItemState::Done),
                queue_record(
                    "queue-failed",
                    "task-failed",
                    ParallelModeQueueItemState::Failed,
                ),
            ],
            ..PlanningAuthorityRuntimeProjectionSnapshot::default()
        };

        assert_eq!(describe_parallel_busy(&runtime), None);
    }

    #[test]
    fn describe_parallel_busy_reports_cleanup_pending_lease_before_queue() {
        let runtime = PlanningAuthorityRuntimeProjectionSnapshot {
            slot_leases: BTreeMap::from([(
                "slot-cleanup".to_string(),
                slot_lease(
                    "slot-cleanup",
                    "task-cleanup",
                    ParallelModeSlotLeaseState::CleanupPending,
                ),
            )]),
            distributor_queue_records: vec![queue_record(
                "queue-active",
                "task-active",
                ParallelModeQueueItemState::Queued,
            )],
            ..PlanningAuthorityRuntimeProjectionSnapshot::default()
        };

        assert_eq!(
            describe_parallel_busy(&runtime),
            Some("slot slot-cleanup is cleanup_pending for task task-cleanup".to_string())
        );
    }

    #[test]
    fn write_candidate_file_reports_directory_creation_failures() {
        let blocking_path = unique_temp_path("admin-file-sync-blocking-file");
        fs::write(&blocking_path, "not a directory").expect("blocking file should write");
        let workspace_dir = blocking_path.display().to_string();
        let mut written_paths = Vec::new();

        let error = write_candidate_file(
            &workspace_dir,
            RESULT_OUTPUT_FILE_PATH,
            "# Result Output\n\nBody.",
            &mut written_paths,
        )
        .expect_err("file workspace root should block parent directory creation");

        assert!(error.to_string().contains("failed to create"));
        assert!(written_paths.is_empty());
        let _ = fs::remove_file(blocking_path);
    }

    #[test]
    fn write_candidate_file_reports_file_write_failures() {
        let workspace = TempPlanningWorkspace::new("admin-file-sync-write-failure");
        let blocking_relative_path = "already-a-directory";
        let blocking_path = Path::new(&workspace.path).join(blocking_relative_path);
        fs::create_dir_all(&blocking_path).expect("blocking directory should be created");
        let mut written_paths = Vec::new();

        let error = write_candidate_file(
            &workspace.path,
            blocking_relative_path,
            "# Result Output\n\nBody.",
            &mut written_paths,
        )
        .expect_err("directory target should block file write");

        assert!(error.to_string().contains("failed to write"));
        assert!(written_paths.is_empty());
    }
}
