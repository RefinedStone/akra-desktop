//! 기획과 쪼개기가 볼 저장소의 코드이다 (plan 65 §4.2 의 탐색). 커밋된 것만 읽고, 작업 폴더의 파일은 열지 않는다.
use crate::domain::akra_work::WorkRepository;

/// 탐색 한 번에 고르는 파일의 수이다.
pub const MAX_CODE_FILES: usize = 16;

pub struct CodeFile {
    pub path: String,
    pub text: String,
}

pub trait AkraWorkCodePort: Send + Sync {
    /// 봇에게 보여도 되는 파일의 경로이다. 숨은 파일, 비밀, 글이 아닌 것은 뺀다.
    fn paths(&self, repository: &WorkRepository) -> anyhow::Result<Vec<String>>;

    /// 읽을 수 있는 것만 준다. 없어졌거나, 너무 크거나, 비밀이 든 파일은 빠진다. 저장소를 읽지 못하면 오류이다.
    fn read(&self, repository: &WorkRepository, paths: &[String]) -> anyhow::Result<Vec<CodeFile>>;
}
