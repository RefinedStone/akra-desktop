/*
 * Evidence Vault 의 백업 서비스이다 (#2432). 이슈의 연결 레코드를 보관 파일로 내보내고, 사용자가 보관한 복구 키와
 * 승인으로 다른 장치의 Vault 에 가져온다.
 *
 * 내보내기는 복구 키를 OS 난수로 새로 만들어 한 번만 돌려준다. 이 서비스는 복구 키를 저장하지 않는다.
 * 가져오기는 사용자가 확인했고 복구 키가 맞을 때만 쓴다. 사용자가 승인한 프로젝트의 레코드만, 사용자가 고른
 * 로컬 프로젝트에 쓴다. 원격 이슈는 바꾸지 않는다. 가져온 레코드도 복원 서비스(`evidence_vault_restore`)가 최신
 * 게시본과 맞는지 확인한 뒤에만 평문을 준다.
 *
 * 이 파일의 타입은 `Serialize` 를 구현하지 않는다. Kernel 이벤트와 Gateway 응답에 넣지 않는다.
 */
use std::fmt;
use std::sync::Arc;

use rand::{RngCore, rngs::OsRng};

use crate::application::port::outbound::evidence_vault_backup_port::{
    EvidenceVaultBackupPort, VAULT_RECOVERY_KEY_LEN, VaultBackupError, VaultBackupExportRequest,
    VaultBackupImportPlan, VaultBackupImportReport, VaultBackupProjectApproval,
    VaultBackupRecoveryMode, VaultBackupSelection, VaultRecoveryKey,
};
use crate::application::port::outbound::evidence_vault_port::{
    EvidenceVaultStorePort, VaultRecordBinding, VaultRecordField, VaultRecordLoadRequest,
    VaultRecordScope, VaultStoreError,
};
use crate::application::service::evidence_vault_unlock::{
    EvidenceVaultUnlockService, VaultSharedCopyReason, VaultUserDecision,
};
use crate::domain::issue_work::IssueReference;

/// 내보내기의 결과이다. 보관 파일의 내용에는 복구 키가 없다. 복구 키는 사용자에게 한 번만 보여준다.
#[derive(Debug, PartialEq, Eq)]
pub struct VaultBackupExport {
    pub archive: String,
    pub recovery_key: VaultRecoveryKey,
}

/// 신뢰된 로컬 UI 에서 온 가져오기 요청이다.
#[derive(Debug)]
pub struct VaultBackupApprovedImport {
    /// 보관 파일의 내용이다.
    pub archive: String,
    pub recovery_key: VaultRecoveryKey,
    pub decision: VaultUserDecision,
    pub recovery_mode: VaultBackupRecoveryMode,
    /// 사용자가 승인한 프로젝트이다. 여기에 없는 프로젝트의 레코드는 쓰지 않는다.
    pub projects: Vec<VaultBackupProjectApproval>,
}

/// 백업을 못 한 이유이다. 어떤 값도 평문이나 키를 담지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultBackupFailure {
    /// 사용자가 가져오기를 승인하지 않았다. 아무것도 읽거나 쓰지 않았다.
    NotApproved,
    /// 이 장치의 키를 쓸 수 없다.
    Locked(VaultSharedCopyReason),
    Backup(VaultBackupError),
}

impl fmt::Display for VaultBackupFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotApproved => formatter.write_str("the user did not approve the vault import"),
            Self::Locked(reason) => write!(formatter, "the vault is locked: {reason:?}"),
            Self::Backup(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for VaultBackupFailure {}

pub struct EvidenceVaultBackupService {
    vault: Arc<dyn EvidenceVaultStorePort>,
    backup: Arc<dyn EvidenceVaultBackupPort>,
    unlock: Arc<EvidenceVaultUnlockService>,
}

impl EvidenceVaultBackupService {
    pub fn new(
        vault: Arc<dyn EvidenceVaultStorePort>,
        backup: Arc<dyn EvidenceVaultBackupPort>,
        unlock: Arc<EvidenceVaultUnlockService>,
    ) -> Self {
        Self {
            vault,
            backup,
            unlock,
        }
    }

    /// 이 이슈들의 연결(`CurrentVersion`)과 그 판의 레코드를 내보낸다. 연결이 없는 이슈는 건너뛴다.
    /// 평문을 돌려주지 않는다. 게시 의도의 레코드는 내보내지 않는다.
    pub fn export(
        &self,
        issues: &[IssueReference],
    ) -> Result<VaultBackupExport, VaultBackupFailure> {
        let key = self
            .unlock
            .existing_key()
            .map_err(VaultBackupFailure::Locked)?;
        let mut scopes = Vec::new();
        for issue in issues {
            let current = VaultRecordScope::current_version(issue.clone());
            let version = match self.vault.load(VaultRecordLoadRequest {
                scope: current.clone(),
                key: key.clone(),
            }) {
                Ok(version) => version,
                Err(VaultStoreError::RecordNotFound) => continue,
                Err(error) => {
                    return Err(VaultBackupFailure::Backup(VaultBackupError::Record(error)));
                }
            };
            scopes.push(current);
            for field in [VaultRecordField::Title, VaultRecordField::Body] {
                scopes.push(VaultRecordScope {
                    issue: issue.clone(),
                    field,
                    binding: VaultRecordBinding::ConfirmedVersion(version.expose().to_string()),
                });
            }
        }

        let mut recovery_key = vec![0u8; VAULT_RECOVERY_KEY_LEN];
        OsRng.fill_bytes(&mut recovery_key);
        let recovery_key = VaultRecoveryKey::new(recovery_key);
        let archive = self
            .backup
            .export(VaultBackupExportRequest {
                scopes,
                key,
                recovery_key: recovery_key.clone(),
            })
            .map_err(VaultBackupFailure::Backup)?;
        Ok(VaultBackupExport {
            archive,
            recovery_key,
        })
    }

    /// 사용자가 확인한 보관 파일을 가져온다. 취소하면 키 저장소와 Vault 를 건드리지 않는다.
    /// 이 장치에 키가 없으면 새 키를 만든다. 이미 있는 키는 바꾸지 않는다.
    pub fn import(
        &self,
        request: VaultBackupApprovedImport,
    ) -> Result<VaultBackupImportReport, VaultBackupFailure> {
        if request.decision == VaultUserDecision::Cancelled {
            return Err(VaultBackupFailure::NotApproved);
        }
        let plan = self
            .backup
            .prepare_import(VaultBackupSelection {
                archive: &request.archive,
                recovery_key: &request.recovery_key,
                projects: &request.projects,
                recovery_mode: request.recovery_mode,
            })
            .map_err(VaultBackupFailure::Backup)?;
        match plan {
            VaultBackupImportPlan::ReadOnly(report) => Ok(report),
            VaultBackupImportPlan::Install(install) => {
                let key = self
                    .unlock
                    .sealing_key()
                    .map_err(VaultBackupFailure::Locked)?;
                install(&key).map_err(VaultBackupFailure::Backup)
            }
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {}
