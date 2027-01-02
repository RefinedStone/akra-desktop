//! Akra 의 기획이 읽는 코드이다. 개발 브랜치의 커밋에서만 읽는다. 읽는 법과 비밀을 거르는 법은 이슈 평가의 것을 쓴다.
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};

use super::issue_assessment_evidence::{checked_workspace, current_head, git, oid_line, read_path};
use crate::application::port::outbound::akra_work_code_port::{
    AkraWorkCodePort, CodeFile, LocatedFile, PinnedFile,
};
use crate::application::port::outbound::issue_assessment_evidence_port::{
    IssueAssessmentEvidenceEntry as Entry, IssueAssessmentEvidenceError as Error,
};
use crate::domain::akra_work::WorkRepository;
use crate::domain::git_graph::is_git_commit_id;
use crate::domain::issue_automation::policy::BUILTIN_ISSUE_PROTECTION_PATHS;
use crate::domain::issue_automation::triage::matches_glob;
use crate::domain::issue_masking::IssueTextField;
use crate::domain::issue_secret_spans::secret_spans;

mod relocation;

const MAX_LISTING_BYTES: usize = 8 * 1024 * 1024;
/// 봇 하나가 받는 글의 한도 (1 MiB) 보다 작다. 넘는 저장소는 뒤의 것이 빠진다.
const MAX_PATH_BYTES: usize = 512 * 1024;
const MAX_FILE_BYTES: usize = 64 * 1024;
const MAX_TOTAL_BYTES: usize = 256 * 1024;
const NOT_TEXT: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "ico", "icns", "pdf", "zip", "gz", "woff", "woff2", "ttf",
    "otf", "mp3", "mp4", "wasm", "lock",
];

#[derive(Default)]
pub struct GitAkraWorkCodeAdapter;

/// 읽을 폴더와 커밋이다.
struct Source {
    workspace: PathBuf,
    commit: String,
}

impl Source {
    /// 커밋 하나를 정확히 고른다. 짧은 id 나 `HEAD` 처럼 뒤에 다른 것을 가리킬 이름은 받지 않는다.
    fn at(workspace: &str, revision: &str) -> Result<Self> {
        let name = match revision.strip_prefix("origin/") {
            Some(branch) => format!("refs/remotes/origin/{branch}"),
            None => {
                ensure!(is_git_commit_id(revision), "akra_code_revision_refused");
                revision.to_owned()
            }
        };
        let workspace = checked_workspace(workspace)?;
        let name = format!("{name}^{{commit}}");
        let line = git(
            &workspace,
            &["rev-parse", "--verify", "--quiet", &name],
            128,
        )?;
        let commit = oid_line(&line)?;
        Ok(Self { workspace, commit })
    }

    /// 사람이 다른 브랜치를 보고 있어도 만들 곳은 개발 브랜치이다. 받아 둔 것이 없을 때만 지금 커밋을 읽는다.
    fn open(repository: &WorkRepository) -> Result<Self> {
        let workspace = checked_workspace(&repository.workspace.0)?;
        let branch = format!(
            "refs/remotes/origin/{}^{{commit}}",
            repository.base_branch.0
        );
        let commit = git(
            &workspace,
            &["rev-parse", "--verify", "--quiet", &branch],
            128,
        )
        .and_then(|line| oid_line(&line))
        .or_else(|_| current_head(&workspace))?;
        Ok(Self { workspace, commit })
    }

    fn text(&self, path: &str) -> Result<Option<String>> {
        match read_path(&self.workspace, &self.commit, path, MAX_FILE_BYTES) {
            Ok(Entry::File { text, .. }) => Ok(Some(text)),
            Ok(Entry::Absent { .. })
            | Err(Error::UnsupportedEntry | Error::TooLarge | Error::InvalidText) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

impl AkraWorkCodePort for GitAkraWorkCodeAdapter {
    fn remote_dev_head(&self, repository: &WorkRepository) -> Result<String> {
        let root = checked_workspace(&repository.workspace.0)?;
        crate::adapter::outbound::github::pr_validation::read_remote_dev_head(&root, repository)
    }

    fn watch_file(
        &self,
        workspace: &str,
        previous_commit: &str,
        previous_path: &str,
    ) -> Result<Option<LocatedFile>> {
        relocation::locate(workspace, previous_commit, previous_path)
    }

    fn ci_check(
        &self,
        repository: &WorkRepository,
        workflow_id: u64,
        revision: Option<&str>,
    ) -> Result<crate::application::port::outbound::akra_work_code_port::CiSnapshot> {
        let root = checked_workspace(&repository.workspace.0)?;
        crate::adapter::outbound::github::pr_validation::read_ci_check(
            &root,
            repository,
            workflow_id,
            revision,
        )
    }

    fn paths(&self, repository: &WorkRepository) -> Result<Vec<String>> {
        let source = Source::open(repository)?;
        let args = ["ls-tree", "-r", "-z", "--name-only", &source.commit];
        let listed = git(&source.workspace, &args, MAX_LISTING_BYTES)?;
        let names = listed.split(|byte| *byte == 0);
        let mut left = MAX_PATH_BYTES;
        let shown = names
            .filter_map(|name| std::str::from_utf8(name).ok())
            .filter(|path| shareable(path))
            .take_while(|path| match left.checked_sub(path.len()) {
                Some(rest) => {
                    left = rest;
                    true
                }
                None => false,
            });
        Ok(shown.map(str::to_owned).collect())
    }

    fn read(&self, repository: &WorkRepository, paths: &[String]) -> Result<Vec<CodeFile>> {
        let source = Source::open(repository)?;
        let mut left = MAX_TOTAL_BYTES;
        let mut files = Vec::new();
        for path in paths {
            ensure!(shareable(path), "akra_code_path_refused");
            let Some(text) = source.text(path)? else {
                continue;
            };
            if let Some(rest) = left.checked_sub(text.len()) {
                left = rest;
                files.push(CodeFile {
                    path: path.clone(),
                    text,
                });
            }
        }
        Ok(files)
    }

    fn read_at(&self, workspace: &str, revision: &str, path: &str) -> Result<Option<PinnedFile>> {
        let source = Source::at(workspace, revision)?;
        let text = shareable(path).then(|| source.text(path)).transpose()?;
        let commit = source.commit;
        Ok(text.flatten().map(|text| PinnedFile { commit, text }))
    }
}

fn shareable(path: &str) -> bool {
    let guarded = |pattern: &&str| {
        matches_glob(&pattern.to_ascii_lowercase(), &path.to_ascii_lowercase()) != Some(false)
    };
    let extension = Path::new(path).extension().and_then(|it| it.to_str());
    !path.is_empty()
        && !path.chars().any(char::is_control)
        && !path
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.'))
        && !extension.is_some_and(|it| NOT_TEXT.contains(&it.to_ascii_lowercase().as_str()))
        && !BUILTIN_ISSUE_PROTECTION_PATHS.iter().any(guarded)
        && secret_spans(IssueTextField::Body, path).is_empty()
}

#[cfg(test)]
mod tests;
