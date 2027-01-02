//! 기획과 쪼개기가 볼 저장소의 코드이다 (plan 65 §4.2 의 탐색). 커밋된 것만 읽고, 작업 폴더의 파일은 열지 않는다.
use crate::domain::akra_work::WorkRepository;

/// 탐색 한 번에 고르는 파일의 수이다.
pub const MAX_CODE_FILES: usize = 16;

pub struct CodeFile {
    pub path: String,
    pub text: String,
}

/// 커밋 하나에서 읽은 파일이다.
#[derive(Debug, PartialEq, Eq)]
pub struct PinnedFile {
    pub commit: String,
    pub text: String,
}

/// The actual address of a read pinned to the prepared branch commit.
/// A different path is returned only with unambiguous exact move evidence.
#[derive(Debug, PartialEq, Eq)]
pub struct LocatedFile {
    pub path: String,
    pub file: PinnedFile,
}

pub trait AkraWorkCodePort: Send + Sync {
    /// Re-read a known source or resolve a provable, identical-content move.
    /// Fakes and adapters without move evidence may only read the same path.
    fn watch_file(
        &self,
        workspace: &str,
        _previous_commit: &str,
        previous_path: &str,
    ) -> anyhow::Result<Option<LocatedFile>> {
        Ok(self
            .read_at(workspace, "origin/dev", previous_path)?
            .map(|file| LocatedFile {
                path: previous_path.to_owned(),
                file,
            }))
    }

    /// Read the authenticated remote dev HEAD for this exact repository identity.
    /// Local tracking refs and cached observations cannot prove current remote authority.
    fn remote_dev_head(&self, _repository: &WorkRepository) -> anyhow::Result<String> {
        anyhow::bail!("akra_remote_dev_head_unavailable")
    }

    /// None revision means the current remote dev tip. Some means an exact integrated commit.
    fn ci_check(
        &self,
        _repository: &WorkRepository,
        _workflow_id: u64,
        _revision: Option<&str>,
    ) -> anyhow::Result<CiSnapshot> {
        anyhow::bail!("akra_ci_check_unavailable")
    }

    /// 봇에게 보여도 되는 파일의 경로이다. 숨은 파일, 비밀, 글이 아닌 것은 뺀다.
    fn paths(&self, repository: &WorkRepository) -> anyhow::Result<Vec<String>>;

    /// 읽을 수 있는 것만 준다. 없어졌거나, 너무 크거나, 비밀이 든 파일은 빠진다. 저장소를 읽지 못하면 오류이다.
    fn read(&self, repository: &WorkRepository, paths: &[String]) -> anyhow::Result<Vec<CodeFile>>;

    /// 그 커밋의 파일 하나이다. `revision` 은 온전한 커밋 id 나 `origin/<브랜치>` 이고, 읽은 커밋을 함께 준다. `read` 가 빼는
    /// 파일은 여기에서도 없다. 커밋이나 저장소를 읽지 못하면 오류이다. 받아 오지 않는다.
    fn read_at(
        &self,
        _workspace: &str,
        _revision: &str,
        _path: &str,
    ) -> anyhow::Result<Option<PinnedFile>> {
        anyhow::bail!("akra_code_at_unavailable")
    }
}

/** A read-only GitHub Actions observation. No workflow or repository command is executed. */
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CiSnapshot {
    pub repository_id: String,
    pub head: String,
    pub workflow_id: u64,
    pub path: String,
    pub definition: String,
    pub run: Option<CiRun>,
    /// Independently verified observation of a nonterminal attempt. Never a pass/fail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<CiAttemptCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CiAttemptCursor {
    pub id: u64,
    pub attempt: u64,
    pub suite_id: u64,
    pub app_id: u64,
}

impl From<&CiRun> for CiAttemptCursor {
    fn from(run: &CiRun) -> Self {
        Self {
            id: run.id,
            attempt: run.attempt,
            suite_id: run.suite_id,
            app_id: run.app_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CiRun {
    pub id: u64,
    pub attempt: u64,
    pub suite_id: u64,
    pub app_id: u64,
    pub passed: bool,
}
