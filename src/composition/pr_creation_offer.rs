/*
 * PR 생성 제안의 조립이다 (#2819, plan 20 §6.1). 증거는 호스트가 읽는다: 작업 트리는 git 으로, PR 은 GitHub API 로
 * 읽는다. 제안과 등록 기록은 저장소마다 실행 디렉터리의 파일 하나이다.
 *
 * Gateway 가 본 명령은 하나의 FIFO worker 가 받는다. 증거 읽기는 git 과 네트워크를 쓰므로 중계 고리와 커널 스레드
 * 밖에서 한다. 커널이 없거나 내려가는 중이면 버린다: 관찰은 중계와 커널 제출을 막지 않는다.
 */
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::adapter::outbound::db::sqlite_pr_creation_offers::SqlitePrCreationOffers;
use crate::adapter::outbound::git::repository_state::GitRepositoryStateAdapter;
use crate::adapter::outbound::github::GithubReviewPollerAdapter;
use crate::application::port::outbound::pr_creation_offer_port::{
    ObservedCommandPort, PrCreationEvidencePort, PrCreationOfferJournalPort, PrFlowReviewPort,
};
use crate::application::service::pr_creation_offer::PrCreationOfferService;
use crate::domain::github_review::GithubPullRequestTarget;
use crate::domain::pr_creation_offer::{ObservedCommand, PrIdentity, PrPollEvidence, WorktreeHead};
use crate::domain::pr_review::ReviewMode;
use crate::kernel_protocol::{AttentionItem, pr_creation_offer_item};

/// 작업 트리와 GitHub 를 읽는 증거 어댑터이다. 작업 트리 신원은 그 작업 트리 맨 위 폴더의 실제 경로이다.
pub(crate) struct HostPrCreationEvidence;

impl PrCreationEvidencePort for HostPrCreationEvidence {
    fn worktree_head(&self, path: &str) -> Result<Option<WorktreeHead>> {
        let Ok(path) = std::fs::canonicalize(path) else {
            return Ok(None);
        };
        let Some(root) = GitRepositoryStateAdapter::worktree_root(&path)? else {
            return Ok(None);
        };
        let Ok(worktree) = std::fs::canonicalize(root) else {
            return Ok(None);
        };
        let worktree_id = worktree.to_str().context("worktree is not UTF-8")?;
        let Some(state) =
            super::production::repository_state_port().repository_state(worktree_id)?
        else {
            return Ok(None);
        };
        let Some(branch) = state.branch else {
            return Ok(None);
        };
        Ok(Some(WorktreeHead {
            worktree_id: worktree_id.to_owned(),
            repository: GithubReviewPollerAdapter::review_repository(&worktree)?,
            branch,
            commit_sha: state.head,
        }))
    }

    fn read_pull_request(
        &self,
        worktree: &str,
        pr: &PrIdentity,
        now: u64,
    ) -> Result<Option<PrPollEvidence>> {
        let adapter =
            GithubReviewPollerAdapter::from_local_github_credentials(Path::new(worktree))?;
        Ok(Some(adapter.read_pull_request_provenance(pr, now)?))
    }
}

/// 등록한 PR 의 방어 리뷰를 한 번 바탕 일로 시작한다. 같은 PR/HEAD 의 중복은 리뷰 기록이 막는다.
struct BackgroundPrReview;

impl PrFlowReviewPort for BackgroundPrReview {
    fn review_enabled(&self, worktree: &str, pr: &PrIdentity) -> Result<bool> {
        let settings = super::production::pr_review_settings(Path::new(worktree))?;
        anyhow::ensure!(
            settings.repository().eq_ignore_ascii_case(pr.repository()),
            "the registered PR belongs to another repository"
        );
        Ok(settings.mode()? != ReviewMode::Off)
    }

    fn start_review(&self, worktree: &str, pr: &PrIdentity) {
        let worktree = worktree.to_owned();
        let target = GithubPullRequestTarget::new(pr.repository().to_owned(), pr.number());
        // 리뷰 서비스 조립도 자격 증명과 git 을 읽으므로 worker 에서 한다.
        drop(
            crate::kernel::core_effect_worker::spawn_worker_with_panic_fallback(
                move || {
                    let poll = super::production::build_pr_review_service(Path::new(&worktree))
                        .and_then(|review| review.poll(&target));
                    if let Err(error) = poll {
                        tracing::warn!(error = %error, "registered PR review did not finish");
                    }
                },
                || tracing::warn!("registered PR review stopped after a panic"),
            ),
        );
    }
}

/// 저장소 커널 하나의 제안 서비스이다. 실행 디렉터리를 준비하지 못하면 제안은 꺼진다.
pub(crate) fn build(workspace: &str) -> Option<Arc<PrCreationOfferService>> {
    let runtime = match super::production::delegation_runtime(workspace) {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::warn!(error = %error, "PR creation offers are unavailable");
            return None;
        }
    };
    Some(Arc::new(PrCreationOfferService::new(
        Arc::new(SqlitePrCreationOffers::new(runtime)),
        Arc::new(HostPrCreationEvidence),
        Arc::new(BackgroundPrReview),
    )))
}

/// 기다리는 제안의 주의 항목이다. 읽기만 하며 파일이나 디렉터리를 만들지 않는다. 꺼진 커널은 지난 제안을 만료로 바꾸지 않으므로
/// 여기서 뺀다.
pub(crate) fn attention_items(runtime_dir: std::path::PathBuf) -> Result<Vec<AttentionItem>> {
    let journal = SqlitePrCreationOffers::new(runtime_dir);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(journal
        .pending()?
        .iter()
        .filter(|stored| stored.offer.expires_at > now.as_secs())
        .map(|stored| {
            pr_creation_offer_item(
                stored,
                crate::kernel::native_client_runtime::unix_seconds_text(stored.offer.expires_at),
            )
        })
        .collect())
}

/// Gateway 가 본 클라이언트 명령을 증거와 묶어 그 폴더의 커널에 넘긴다. 하나의 FIFO 이다.
pub(crate) struct ObservedCommandRecorder {
    commands: std::sync::Mutex<std::sync::mpsc::Sender<(String, ObservedCommand)>>,
}

impl ObservedCommandRecorder {
    pub(crate) fn new(kernels: Arc<super::repository_kernel::RepositoryKernelRegistry>) -> Self {
        let (commands, received) = std::sync::mpsc::channel::<(String, ObservedCommand)>();
        // 핸들은 버린다. 보내는 쪽이 사라지면 worker 도 끝난다.
        drop(
            crate::kernel::core_effect_worker::spawn_worker_with_panic_fallback(
                move || {
                    for (folder, command) in received {
                        if let Err(error) = record(&kernels, &folder, &command) {
                            tracing::debug!(error = %error, "observed PR creation was not recorded");
                        }
                    }
                },
                || tracing::warn!("observed PR creation recording stopped after a panic"),
            ),
        );
        Self {
            commands: std::sync::Mutex::new(commands),
        }
    }
}

fn record(
    kernels: &super::repository_kernel::RepositoryKernelRegistry,
    folder: &str,
    command: &ObservedCommand,
) -> Result<()> {
    let now = ceil_secs(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?);
    let Some((observation, poll)) =
        PrCreationOfferService::correlate(&HostPrCreationEvidence, folder, command, now)?
    else {
        return Ok(());
    };
    kernels.record_pr_creation_observed(folder, observation, poll)
}

/// 관찰 시각은 명령 완료 시각(`completedAtMs` 올림)과 같은 기준으로 올린다.
/// 내리면 같은 초 안의 관찰이 `observed_at < completed_at` 이 되어 제안이 사라진다.
fn ceil_secs(elapsed: std::time::Duration) -> u64 {
    u64::try_from(elapsed.as_millis().div_ceil(1000)).unwrap_or(u64::MAX)
}

impl ObservedCommandPort for ObservedCommandRecorder {
    fn command_completed(&self, folder: &str, command: ObservedCommand) {
        let sent = self
            .commands
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .send((folder.to_owned(), command));
        if sent.is_err() {
            tracing::warn!("observed PR creation was not recorded: the worker stopped");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn an_offer_past_its_end_does_not_wait() {
        let runtime =
            std::env::temp_dir().join(format!("akra-offer-end-{:x}", rand::random::<u128>()));
        std::fs::create_dir_all(&runtime).unwrap();
        let now = ceil_secs(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap(),
        );
        for (number, at) in [(1, now - 3600), (2, now)] {
            let head = WorktreeHead {
                worktree_id: "/repo".into(),
                repository: "acme/project".into(),
                branch: "feature/one".into(),
                commit_sha: "a".repeat(40),
            };
            let poll = PrPollEvidence {
                pr: PrIdentity::new("acme/project", number).unwrap(),
                head_repository: head.repository.clone(),
                head_branch: head.branch.clone(),
                head_sha: head.commit_sha.clone(),
                base_branch: "dev".into(),
                created_at: at,
                observed_at: at,
                open: true,
            };
            let command = ObservedCommand {
                argv: vec!["gh".into(), "pr".into(), "create".into()],
                exit_code: Some(0),
                pr_url: format!("https://github.com/acme/project/pull/{number}"),
                thread_id: "thread".into(),
                item_id: "item".into(),
                cwd: "/repo".into(),
                started_at: at,
                completed_at: at,
            };
            let offer = crate::domain::pr_creation_offer::PrCreationOffer::open(
                command.observation(head).unwrap(),
                &poll,
                at,
            )
            .unwrap();
            SqlitePrCreationOffers::new(runtime.clone())
                .insert_new(&offer)
                .unwrap();
        }
        let items = attention_items(runtime.clone()).unwrap();
        assert_eq!(items.len(), 1);
        assert!(items[0].subject.id.ends_with('2'), "{:?}", items[0].subject);
        std::fs::remove_dir_all(runtime).unwrap();
    }

    #[test]
    fn observation_time_rounds_up_like_command_completion() {
        // 명령이 805.709 초에 끝나고 50ms 뒤 관찰하면 둘 다 806 이다.
        let completed_at = 805_709_u64.div_ceil(1000);
        assert_eq!(
            super::ceil_secs(Duration::from_millis(805_759)),
            completed_at
        );
        assert_eq!(super::ceil_secs(Duration::from_secs(806)), 806);
    }
}
