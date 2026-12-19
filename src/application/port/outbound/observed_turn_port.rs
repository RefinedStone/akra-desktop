//! Gateway 가 본 클라이언트 턴의 끝을 그 저장소의 커널 기록에 넘기는 출구이다 (#2818).

use crate::domain::kernel_event::TurnEndOutcome;

pub(crate) trait ObservedTurnPort: Send + Sync {
    /// 중계 고리에서 부른다. 커널을 기다리지 않고 바로 돌아온다. 커널이 없으면 버린다.
    fn turn_ended(&self, folder: &str, thread_id: &str, turn_id: &str, outcome: TurnEndOutcome);

    fn context_turn_completed(&self, _folder: &str, _thread_id: &str, _turn_id: &str) {}
}
