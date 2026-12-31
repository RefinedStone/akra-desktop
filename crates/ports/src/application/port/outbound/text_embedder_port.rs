//! 글의 뜻을 벡터로 바꾸는 모델의 경계이다 (#4664). 모델은 이 컴퓨터에서만 돌고, 글을 밖으로 보내지 않는다.
use anyhow::Result;

/// 뜻이 가까운 글의 벡터는 방향이 가깝다. 묻는 글과 찾을 글은 모델에게 다르게 준다.
/// 모델이 없으면 None 이고, 있는데 쓰지 못하면 오류이다. 둘 다 글자만으로 찾는 까닭이 된다.
pub trait TextEmbedderPort: Send + Sync {
    /// 어느 모델을 어떻게 돌리는지이다. 표지가 다른 벡터끼리는 견주지 않는다.
    fn mark(&self) -> &str;
    /// 파일이 있는지만 본다. 파일이 맞는지는 처음 글을 받을 때 확인한다.
    fn has_model(&self) -> bool;
    fn question(&self, text: &str) -> Result<Option<Vec<f32>>>;
    fn passage(&self, text: &str) -> Result<Option<Vec<f32>>>;
    /// 모델을 메모리에서 내린다. 파일은 읽을 때만 열므로 잡고 있지 않다. 다음 글은 파일을 다시 보고 확인한다.
    fn release(&self);
}
