//! 커널에 붙는 기능의 모양이다 (#3932). 커널 본체는 붙은 기능이 무엇인지 모르고 차례로 부르기만 한다. 새 기능은 이
//! trait 을 구현하고 조립 코드에서 `attach_feature` 로 붙인다. 커널 본체는 고치지 않는다.
//!
//! 명령에 답하거나 클라이언트의 조회에 값을 주는 기능은 이 모양이 아니다. 그런 기능은 커널 본체가 직접 가진다.

use std::time::Instant;

use super::journal::KernelJournal;

pub(in crate::composition) trait KernelFeature: Send {
    /// 한 런타임에 같은 이름의 기능은 하나이다.
    fn name(&self) -> &'static str;

    /*
     * 밀린 일을 지금 한다. 기능이 붙었을 때, 기록의 저장소가 붙었을 때, 저장된 사실이 바뀌었을 때 부른다. 순서는
     * 정해져 있지 않으므로 할 일이 없으면 아무것도 하지 않는다.
     */
    fn catch_up(&mut self, now: Instant, journal: &mut KernelJournal);

    /// 커널의 주기마다 부른다. 커널 스레드에서 부르므로 기다리는 일은 하지 않는다. 다른 기능이 볼 사실을 저장했으면
    /// `true` 를 돌려준다. 그러면 커널이 모든 기능의 `catch_up` 을 부른다.
    fn run(&mut self, now: Instant, journal: &mut KernelJournal) -> bool;

    /// 입력이 없어도 커널을 깨울 시각이다.
    fn next_deadline(&self) -> Option<Instant> {
        None
    }

    /// 끝나지 않은 일이 있다. 이 동안 커널은 한가하지 않으므로 내리지 않는다.
    fn has_pending(&self) -> bool {
        false
    }

    /// 커널이 내려간다. 실행 권한이 있는 기능은 여기서 닫는다.
    fn shutdown(&mut self) {}
}
