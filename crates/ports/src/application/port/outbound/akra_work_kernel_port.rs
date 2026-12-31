//! Gateway 가 일 조각 하나를 저장소의 kernel 에 맡기고, 뒤에 같은 시도 id 로 그 끝을 읽는다 (plan 65 C5, #4450).
//! 언제 맡기고 언제 그만둘지는 부르는 쪽이 정한다. 두 메서드는 답이 올 때까지 막는다.
use anyhow::Result;

use crate::domain::akra_work::WorkRepository;
use crate::domain::akra_work::attempt::PullRef;
use crate::domain::handed_work::HandedWorkFailure;

/// 모델은 없다: kernel 은 slot 마다 정한 병렬 봇 설정을 쓰고, 작업마다 다른 모델을 받지 않는다.
#[derive(Clone, Copy, Debug)]
pub struct AkraWorkHandOver<'a> {
    /// `Attempt::id` 이다. 같은 id 는 몇 번 보내도 작업 하나, 실행 하나이다.
    pub attempt_id: &'a str,
    /// kernel 에 연결한 뒤 명령을 보내기 직전에도 확인한다.
    pub cancel: &'a std::sync::atomic::AtomicBool,
    /// `base_branch` 는 그 저장소 kernel 의 통합 브랜치이어야 한다.
    pub repository: &'a WorkRepository,
    pub title: &'a str,
    pub task: &'a str,
    /// 이어서 만들 커밋의 전체 SHA 이다. 없으면 통합 브랜치의 끝에서 시작한다.
    pub start_commit_sha: Option<&'a str>,
    /// `task` 의 글을 쓴 봇이 본 프로젝트이다. 슬롯을 기다리는 사이에 하나라도 잠기면 kernel 이 시작하지 않는다.
    pub seen_projects: &'a [String],
    /// 잠겨 있어도 보내는 프로젝트이다: 사람이 이번만 허락했거나 이 저장소의 것이다. 그 사이에 하나라도 잊으면 kernel 이 시작하지
    /// 않는다.
    pub granted_projects: &'a [String],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandOverOutcome {
    /// kernel 의 장부에 있다. 다시 보낸 시도도 이것이다.
    Accepted,
    /// 이 시도는 kernel 의 장부에 없고, 시작하지 않았다.
    Refused {
        /// kernel 의 이유 코드이다. 요청의 모양을 거절했으면 `invalid_request` 이다.
        reason: String,
        message: String,
    },
    /// 받았는지 모른다. 시작하지 않은 것으로 보지 않는다. 같은 id 로 다시 보내면 안전하다. kernel 에 닿지 못한
    /// 것도 이것이다: 답을 잃은 앞의 요청을 그 kernel 이 뒤에 처리할 수 있다.
    Unknown { detail: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KernelWork {
    /// 장부에 없다. `Unknown` 뒤에는 앞의 요청이 아직 가는 중일 수 있으므로 증거가 아니다.
    NotKnown,
    /// slot 을 기다린다. 병렬 모드가 꺼져 있어도 이것이다.
    Waiting,
    Running,
    /// PR 이 열려 있다. kernel 은 합치지 않는다.
    Pull(PullRef),
    /// 그 시도는 다시 돌지 않는다. 다시 시키려면 새 시도 id 로 맡긴다.
    Failed(HandedWorkFailure),
}

pub trait AkraWorkKernelPort: Send + Sync {
    fn hand_over(&self, request: AkraWorkHandOver<'_>) -> HandOverOutcome;

    /// 읽지 못하면 오류이다. 오류를 시작하지 않은 것으로 보지 않는다.
    fn look(&self, repository: &WorkRepository, attempt_id: &str) -> Result<KernelWork>;
}
