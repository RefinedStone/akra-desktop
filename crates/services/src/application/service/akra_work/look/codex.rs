//! Codex 에게 넘긴 시도를 본다 (plan 65 C4, #4449). kernel 은 PR 을 열 때까지만 안다. 그 뒤의 커밋, 검사, 합침, 닫힘은
//! GitHub 에만 있다. 본 것만 적는다: 다시 시키거나, 합치거나, 시도를 닫지 않는다.
use super::*;
use crate::application::port::outbound::akra_work_kernel_port::AkraWorkKernelPort;
use crate::application::port::outbound::akra_work_store_port::EngineSettingsPort;
use crate::application::port::outbound::github_pr_validation_port::GithubPrMergeState;
use crate::application::service::akra_work::hand_over::{HandOver, HandOverService};
use crate::domain::akra_work::attempt::PullRef;

const MINUTE: i64 = 60_000;
/// 커밋마다 45분까지 5분 간격이다. 순환은 마감이 남은 동안 기다리고, 다 지나면 스스로 5분마다 본다. 그래서 간격을 순환과
/// 같게 하고, 더 먼 마감을 두지 않는다: 먼 마감은 순환이 보는 것을 막는다.
pub(super) const DEADLINES: [i64; 9] = [
    5 * MINUTE,
    10 * MINUTE,
    15 * MINUTE,
    20 * MINUTE,
    25 * MINUTE,
    30 * MINUTE,
    35 * MINUTE,
    40 * MINUTE,
    45 * MINUTE,
];
const SAVE_TRIES: usize = 8;

pub(super) struct Handed {
    settings: Arc<dyn EngineSettingsPort>,
    kernel: Arc<dyn AkraWorkKernelPort>,
}

/// 마감을 세는 시작이다. PR 이 있으면 지금 커밋을 처음 본 때이다: 커밋마다 CI 가 다시 돈다.
pub(super) fn since(attempt: &Attempt) -> i64 {
    let seen = attempt.candidates.first();
    seen.map_or(attempt.started_at, |seen| seen.seen_at)
}

impl LookService {
    /// 이것이 없으면 Codex 의 시도를 보지 않는다. `settings` 는 던지기와 같은 것이다.
    pub fn with_codex(
        mut self,
        settings: Arc<dyn EngineSettingsPort>,
        kernel: Arc<dyn AkraWorkKernelPort>,
    ) -> Self {
        self.codex = Some(Handed { settings, kernel });
        self
    }

    /// 새로 적은 영수증이다. 같은 것을 다시 보았거나 아직 PR 이 없으면 없다. kernel 이나 GitHub 을 읽지 못하면 오류이다:
    /// 실패로 적지 않는다. kernel 이 모르는 시도도 같다: 다시 보내는 것은 순환의 일이다. 마감이면
    /// 호스트가 다시 보고, 그래도 모르면 모른다고 적고 그 마감을 쓴다.
    pub(super) fn look_codex(
        &self,
        handed: &Handed,
        work: &Work,
        attempt: &Attempt,
        repository: &str,
        wake: LookWake,
        now: i64,
    ) -> Result<Option<Receipt>> {
        let chunk_id = attempt.chunk_id.as_deref().context("akra_chunk_missing")?;
        let kernel = HandOverService {
            cancel: &std::sync::atomic::AtomicBool::new(false),
            ledger: self.store.as_ref(),
            settings: handed.settings.as_ref(),
            kernel: handed.kernel.as_ref(),
            dots: &self.thrower,
        };
        let observed = match kernel.observe(&work.id, chunk_id) {
            Ok(HandOver::Failed(receipt)) => return Ok(Some(receipt)),
            Ok(HandOver::Going(attempt)) => attempt
                .linked
                .map(|linked| self.read_pull(work, &linked.pull, repository))
                .transpose(),
            Ok(HandOver::Unknown { detail }) => {
                Err(anyhow::anyhow!("akra_kernel_unknown: {detail}"))
            }
            Err(error) => Err(error.into()),
        };
        if wake != LookWake::Deadline {
            return self.record_codex(&work.id, &attempt.id, &Ok(observed?), wake, now);
        }
        self.record_codex(&work.id, &attempt.id, &observed, wake, now)
    }

    fn read_pull(
        &self,
        work: &Work,
        pull: &PullRef,
        repository: &str,
    ) -> Result<GithubPullRequestObservation> {
        let target = GithubPullRequestTarget::new(repository, pull.number);
        let observed = (self.pulls)(work)?.read(&target)?;
        let read = &observed.pull_request;
        anyhow::ensure!(
            read.number == pull.number && read.repository_id == pull.repository_id,
            "akra_pull_changed"
        );
        Ok(observed)
    }

    /// 본 것과 지난 마감을 한 번에 적는다. 그 사이에 조각이 다른 시도로 갔으면 적지 않는다.
    fn record_codex(
        &self,
        work_id: &str,
        attempt_id: &str,
        observed: &Result<Option<GithubPullRequestObservation>>,
        wake: LookWake,
        now: i64,
    ) -> Result<Option<Receipt>> {
        for _ in 0..SAVE_TRIES {
            let (mut work, attempts) = self.snapshot(work_id)?;
            let mut attempt = find_attempt(&attempts, attempt_id)?.clone();
            if !current(&work, &attempt) {
                return Ok(None);
            }
            let schedule = (
                attempt.candidates.clone(),
                attempt
                    .observation
                    .as_ref()
                    .map_or(0, |it| it.deadlines_seen),
            );
            let mut receipt = match observed {
                Ok(Some(observed)) => Some(write(&mut work, &mut attempt, observed, now)),
                Ok(None) => None,
                Err(_) => Some(unread(&attempt)),
            };
            let unknown = receipt
                .as_ref()
                .is_some_and(|receipt| receipt.result == ReceiptResult::Uncertain);
            let since = since(&attempt);
            let passed = DEADLINES.iter().filter(|offset| since + **offset <= now);
            let state = attempt.observation.get_or_insert_default();
            let again =
                unknown && wake == LookWake::Deadline && state.unread_looks < MAX_UNREAD_LOOKS;
            if again {
                // 호스트는 이 마감으로 1초, 2초, 4초를 센다. 새 커밋의 마감은 읽은 뒤에 센다.
                state.unread_looks += 1;
                (attempt.candidates, state.deadlines_seen) = schedule;
            } else if wake == LookWake::Deadline {
                state.unread_looks = 0;
                state.deadlines_seen = state.deadlines_seen.max(passed.count() as u8);
            }
            let written = self.store.receipts(work_id)?;
            let last = written.iter().rev().find(|it| it.attempt_id == attempt_id);
            if last == receipt.as_ref() || (again && observed.is_err()) {
                receipt = None;
            }
            let change = WorkChange {
                attempts: std::slice::from_ref(&attempt),
                receipt: receipt.as_ref(),
                said: None,
            };
            match self.store.save(&mut work, change) {
                Err(AkraWorkStoreError::Stale) => continue,
                saved => saved?,
            }
            if again {
                let reason = observed.as_ref().err().map(ToString::to_string);
                anyhow::bail!(reason.unwrap_or_else(|| "akra_look_unknown".into()));
            }
            return Ok(receipt);
        }
        Err(AkraWorkStoreError::Stale.into())
    }
}

/// 마감에 끝내 읽지 못했다. 끝난 것이 장부에서 보여야 순환이 넘기거나 사람에게 묻는다.
fn unread(attempt: &Attempt) -> Receipt {
    Receipt {
        attempt_id: attempt.id.clone(),
        result: ReceiptResult::Uncertain,
        line: "kernel 이나 GitHub 에서 확인하지 못해 결과를 모릅니다.".into(),
        refs: vec![],
        touches: attempt.chunk_id.clone().into_iter().collect(),
        target: None,
        revision: attempt.revision,
    }
}

/// 지금 커밋을 시도와 조각에 적고, 그 영수증을 만든다.
fn write(
    work: &mut Work,
    attempt: &mut Attempt,
    observed: &GithubPullRequestObservation,
    now: i64,
) -> Receipt {
    let read = &observed.pull_request;
    let pull = facts::pull(observed).pull;
    let known = attempt.candidates.iter().find(|known| known.pull == pull);
    let seen_at = known.map(|known| known.seen_at);
    if seen_at.is_none() {
        attempt.observation.get_or_insert_default().deadlines_seen = 0;
    }
    attempt.candidates = vec![Candidate {
        pull: pull.clone(),
        base_branch: read.base_branch.clone(),
        from_fork: read.head_repository_id.as_ref() != Some(&read.repository_id),
        opened_at: read.opened_at.timestamp_millis(),
        seen_at: seen_at.unwrap_or(now),
    }];
    if let Some(linked) = &mut attempt.linked {
        linked.pull = pull.clone();
    }
    let chunks = &mut work.chunks;
    if let Some(chunk) = chunks
        .iter_mut()
        .find(|chunk| Some(&chunk.id) == attempt.chunk_id.as_ref())
    {
        chunk.pull = Some(pull.clone());
    }
    let base = work.repository.as_ref().map(|it| it.base_branch.0.as_str());
    let (result, line, target) = seen(observed, pull, base);
    attempt.state = if result == ReceiptResult::Done {
        AttemptState::Passed
    } else {
        AttemptState::Looking
    };
    Receipt {
        attempt_id: attempt.id.clone(),
        result,
        line,
        refs: vec![],
        touches: attempt.chunk_id.clone().into_iter().collect(),
        target: Some(target),
        revision: attempt.revision,
    }
}

/// 열린 PR 은 dot 의 PR 과 같은 규칙으로 본다. 이미 합쳐졌으면 순환이 합친 커밋과 그 순서를 적는다. 여기서 `Done` 이라고
/// 적으면 합친 PR 을 다시 검토한다. 합치지 않고 닫았거나 대상 브랜치를 바꾼 것은 사람이 한 일이므로 다시 시키지 않고 사람에게 간다.
fn seen(
    observed: &GithubPullRequestObservation,
    pull: PullRef,
    base: Option<&str>,
) -> (ReceiptResult, String, ReceiptTarget) {
    use GithubPrMergeState as State;
    let number = pull.number;
    let line = |what: &str| format!("PR #{number}, {what}");
    let target = ReceiptTarget::Pull { pull };
    let same_base = base == Some(observed.pull_request.base_branch.as_str());
    match (&observed.state, &observed.merge_sha) {
        (State::Closed, _) => (
            ReceiptResult::Person,
            line("합치지 않고 닫혔습니다."),
            target,
        ),
        (State::Open | State::Merged, _) if !same_base => {
            let line = line("대상 브랜치가 이 일의 것이 아닙니다.");
            (ReceiptResult::Person, line, target)
        }
        (State::Open, _) => {
            let (result, line) = facts::result(observed);
            (result, line, target)
        }
        (State::Merged, Some(_)) => (ReceiptResult::Pending, line("이미 합쳐졌습니다."), target),
        (State::Merged, None) | (State::Unknown(_), _) => {
            (ReceiptResult::Uncertain, line("상태를 모릅니다."), target)
        }
    }
}
