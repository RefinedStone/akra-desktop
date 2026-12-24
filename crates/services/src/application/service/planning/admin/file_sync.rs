// File sync는 admin facade가 accepted planning 문서를 workspace의 편집 가능한 파일로 내보내고 다시 읽어오는 경로다.
// 실제 쓰기/읽기는 workspace port를 통해 수행하고, planning 저장소 갱신은 facade helper에 맡긴다.
// Admin API는 실패 원인을 operator에게 그대로 보여 주므로 `Context`로 어느 파일 작업이 실패했는지 붙인다.
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use anyhow::{Context, Result, anyhow};
use rand::RngCore;

// 이 파일은 `PlanningAdminFacadeService`에 export/apply 동작을 붙인다. 반환 outcome은 admin page/API가
// notice와 영향을 받은 path 목록을 표시하는 데 쓰는 얇은 DTO다.
use super::{PlanningAdminFacadeService, PlanningAdminFileSyncOutcome};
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

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
