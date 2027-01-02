//! 제품은 신뢰 검사를 지난 실행 파일만 쓴다. 이 crate 의 단위 시험은 fixture 실행 파일을 쓰는 규칙을 고른다.
#[cfg(test)]
pub(crate) use akra_platform::git_subprocess::test_support::{
    command, command_for_program, command_with_program,
};
#[cfg(not(test))]
pub(crate) use akra_platform::git_subprocess::{
    command, command_for_program, command_with_program,
};
