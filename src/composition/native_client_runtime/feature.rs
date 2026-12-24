//! 커널에 붙는 기능의 모양이다 (#3932). 커널 본체는 붙은 기능이 무엇인지 모르고 차례로 부르기만 한다. 새 기능은 이
//! trait 을 구현하고 조립 코드에서 `attach_feature` 로 붙인다. 커널 본체는 고치지 않는다.
//!
//! 명령에 답하거나 클라이언트의 조회에 값을 주는 기능은 이 모양이 아니다. 그런 기능은 커널 본체가 직접 가진다.

use std::time::Instant;

use super::journal::KernelJournal;

pub(in crate::composition) trait KernelFeature: Send {
    /// 기능이 붙었거나 기록의 저장소가 붙었다. 밀린 일을 지금 한다. 둘의 순서는 정해져 있지 않으므로 두 번 부를 수 있다.
    fn catch_up(&mut self, journal: &mut KernelJournal);

    /// 커널의 주기마다 부른다. 커널 스레드에서 부르므로 기다리는 일은 하지 않는다.
    fn run(&mut self, now: Instant, journal: &mut KernelJournal);
}
