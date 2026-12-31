//! 읽은 말의 벡터를 뒤에서 만든다 (#4664). 모으기가 할 일이 없고 Codex 가 쉴 때 모으는 스레드가 한 묶음씩 부른다.
//! 모델의 파일은 Desktop 이 받고 지운다. 파일이 있으면 쓰고, 없으면 글자만으로 찾는다.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::pieces::storage;
use crate::application::port::inbound::project_context_port::{
    ContextResult, ModelState, ModelStatus,
};
use crate::application::port::outbound::project_context_store_port::StoreResult;
use crate::application::port::outbound::talk_index_port::{
    TalkVectorPort, TalkVectors, TalkWindow,
};
use crate::application::port::outbound::text_embedder_port::TextEmbedderPort;
use crate::domain::project_context::rules;

/// 한 번에 넣는 말의 수이다. 넣을 때마다 다음 찾기가 색인을 다시 읽으므로 하나씩 넣지 않는다. 재서 고른 수가 아니다.
pub const BATCH: usize = 32;

pub struct TalkMeaningService {
    vectors: Arc<dyn TalkVectorPort>,
    embedder: Arc<dyn TextEmbedderPort>,
    idle: Box<dyn Fn() -> bool + Send + Sync>,
    /// 맥락이 켜져 있고, 사람이 읽기를 멈추지 않았다.
    allowed: Box<dyn Fn() -> StoreResult<bool> + Send + Sync>,
    /// 모델을 놓으라고 했다. 파일이 아직 있어도 쓰지 않는다.
    stopped: AtomicBool,
    /// 모델이 있는데 마지막 글을 벡터로 바꾸지 못했다. 다음 일이 왔을 때 다시 해 본다.
    broken: AtomicBool,
    working: Mutex<()>,
}

impl TalkMeaningService {
    pub fn new(
        vectors: Arc<dyn TalkVectorPort>,
        embedder: Arc<dyn TextEmbedderPort>,
        idle: Box<dyn Fn() -> bool + Send + Sync>,
        allowed: Box<dyn Fn() -> StoreResult<bool> + Send + Sync>,
    ) -> Self {
        Self {
            vectors,
            embedder,
            idle,
            allowed,
            stopped: AtomicBool::new(false),
            broken: AtomicBool::new(false),
            working: Mutex::new(()),
        }
    }

    pub fn status(&self) -> ContextResult<ModelStatus> {
        if self.stopped.load(Ordering::SeqCst) || !self.embedder.has_model() {
            return Ok(ModelStatus::default());
        }
        let (made, total) = self.vectors()?.count_vectors().map_err(storage)?;
        let state = if self.broken.load(Ordering::SeqCst) {
            ModelState::Broken
        } else if made < total {
            ModelState::Making
        } else {
            ModelState::Ready
        };
        Ok(ModelStatus { state, made, total })
    }

    /// 사람의 물음이다. 벡터를 만드는 중이어도 창 하나만 기다린다.
    pub fn question(&self, text: &str) -> anyhow::Result<Option<Vec<f32>>> {
        if self.stopped.load(Ordering::SeqCst) || !self.embedder.has_model() {
            return Ok(None);
        }
        self.vectors()?;
        let vector = self.embedder.question(text);
        self.broken.store(vector.is_err(), Ordering::SeqCst);
        vector
    }

    /// 거짓이면 벡터까지 지운 뒤에 돌아온다. 그 뒤에는 `use_model(true)` 까지 모델을 쓰지 않는다.
    pub fn use_model(&self, used: bool) -> ContextResult<()> {
        self.stopped.store(!used, Ordering::SeqCst);
        if used {
            // 틀린 파일을 다시 받았을 수 있다. 놓지 않으면 모델은 파일을 다시 보지 않는다.
            if self.broken.swap(false, Ordering::SeqCst) {
                self.embedder.release();
            }
            return Ok(());
        }
        // 만들던 묶음은 창 하나 뒤에 끝난다. 그 묶음이 넣은 뒤에 지운다.
        let _working = self.working();
        self.embedder.release();
        self.broken.store(false, Ordering::SeqCst);
        self.vectors.clear_vectors().map_err(storage)
    }

    /// 만들던 묶음을 기다리지 않는다.
    pub fn shutdown(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    /// 최근 말부터 한 묶음을 만든다. 참이면 남은 말이 있을 수 있으므로 바로 다시 부른다.
    pub fn step(&self) -> ContextResult<bool> {
        let _working = self.working();
        if !self.embedder.has_model() || !self.may_go()? {
            return Ok(false);
        }
        let mut made = Vec::new();
        let vectors = self.vectors()?;
        for talk in vectors.without_vectors(BATCH).map_err(storage)? {
            let Some(windows) = self.windows(&talk.text)? else {
                break;
            };
            made.push(TalkVectors { talk, windows });
        }
        // 사용자의 턴이 시작되어 멈췄어도 만든 것은 넣는다. 맥락을 껐거나 읽기를 멈췄으면 아무것도 적지 않는다.
        if !made.is_empty() && (self.allowed)().map_err(storage)? {
            vectors.put_vectors(&made).map_err(storage)?;
        }
        Ok(made.len() == BATCH)
    }

    /// 한 말의 창을 모두 만든다. 지금 만들 때가 아니거나 모델을 쓰지 못하면 없다.
    fn windows(&self, text: &str) -> ContextResult<Option<Vec<TalkWindow>>> {
        let mut windows = Vec::new();
        for (start, text) in rules::meaning_windows(text) {
            if !self.may_go()? {
                return Ok(None);
            }
            let vector = self.embedder.passage(&text);
            self.broken.store(vector.is_err(), Ordering::SeqCst);
            match vector {
                Ok(Some(vector)) => windows.push(TalkWindow { start, vector }),
                Ok(None) => return Ok(None),
                Err(error) => {
                    tracing::warn!(%error, "the search model cannot be used");
                    return Ok(None);
                }
            }
            // 사람의 물음도 이 모델을 쓴다. 틈이 없으면 여기서 잠금을 곧바로 다시 잡아서 물음이 여러 창을 기다릴 수 있다.
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(Some(windows))
    }

    fn may_go(&self) -> ContextResult<bool> {
        let wanted = !self.stopped.load(Ordering::SeqCst) && (self.idle)();
        Ok(wanted && (self.allowed)().map_err(storage)?)
    }

    /// 지금 모델의 벡터만 있는 색인이다. Akra 가 다른 모델로 바뀌었으면 앞의 것은 여기서 없어지고 처음부터 다시 만든다.
    fn vectors(&self) -> ContextResult<&dyn TalkVectorPort> {
        let kept = self.vectors.keep_vectors_of(self.embedder.mark());
        kept.map_err(storage)?;
        Ok(self.vectors.as_ref())
    }

    fn working(&self) -> MutexGuard<'_, ()> {
        self.working.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests;
