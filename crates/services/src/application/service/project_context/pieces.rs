//! M7. 모으기는 읽기 상태를 쓰는 유일한 곳이다. 켜짐은 구성할 때 받은 값과
//! configure의 성공 결과로만 바꿔 꺼진 요청이 장부를 열지 않게 한다.
use super::find;
use crate::application::port::inbound::project_context_port::*;
use crate::application::port::outbound::project_context_store_port::{
    ProjectContextStoreError, ProjectContextStorePort,
};
use crate::application::port::outbound::talk_index_port::TalkIndexPort;
use crate::domain::project_context::{locked_names::LockedNames, rules, *};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// M16이 읽기를 멈춘 뒤에만 사본을 지운다. 지운 범위의 수는 M16에서 다시 센다.
pub enum ReadingChange {
    Set(bool),
    IndexCleared(Option<String>),
}

/// 해당 프로젝트의 원본에서 확인한 값. 주소가 없으면 None을 돌려준다.
/// 대화는 그 아이템 하나의 원문을 준다. 다른 출처는 버전만 있을 수 있다.
pub struct Source {
    pub text: Option<String>,
    pub version: Option<String>,
}

type ProjectSources = dyn Fn(&Project) -> ContextResult<Vec<String>> + Send + Sync;
type ListProjects = dyn Fn(ContextStatus) -> ContextResult<Vec<ListedProject>> + Send + Sync;
type Meaning = dyn Fn(&str) -> anyhow::Result<Option<Vec<f32>>> + Send + Sync;
type ReadSource = dyn Fn(&str, SourceKind, &str) -> ContextResult<Option<Source>> + Send + Sync;

/// M18이 원본 확인, 모으기와 연결한다. 원본 주소를 해석하거나 진행 수를 쓰지 않는다.
pub struct ContextInputs {
    pub now_ms: Box<dyn Fn() -> i64 + Send + Sync>,
    pub source: Box<ReadSource>,
    /// 사본을 지웠거나 모으기 전에도 잊을 수 있게 원본 목록에서 얻은 ID.
    /// 색인과 같은 제공자 접두사를 포함한다 (예: codex:t1, claude:t1).
    pub source_ids: Box<ProjectSources>,
    pub reading: Box<dyn Fn(ReadingChange) -> ContextResult<ReadProgress> + Send + Sync>,
    /// 물은 말의 벡터이다 (#4664). 모델이 없으면 None 이고 글자만으로 찾는다.
    pub meaning: Box<Meaning>,
    /// M16의 목록. 꺼져 있으면 작업 폴더만 보고 조각과 대화 본문은 읽지 않는다.
    pub list_projects: Box<ListProjects>,
}

pub struct ProjectContextService {
    pub(super) store: Arc<dyn ProjectContextStorePort>,
    pub(super) index: Arc<dyn TalkIndexPort>,
    pub(super) inputs: ContextInputs,
    // 잠금과 잊기가 허용 목록 계산과 빌림 기록 사이에 끼어들지 않게 한다. 읽기끼리는 기다리지 않는다: 목록은 대화가
    // 많으면 몇 초가 걸린다.
    state: RwLock<ContextStatus>,
    order: ArrivalOrder,
    /// 새 조각은 하나씩 적는다. 상태는 함께 잡으므로 찾기와 목록은 적기를 기다리지 않는다.
    putting: Mutex<()>,
}

/// 상태의 잠금을 온 순서대로 얻게 한다. 표준 잠금은 기다리는 것들의 순서를 약속하지 않아서, 먼저 온 동의가 목록을
/// 기다리는 동안 나중에 온 상태가 앞지를 수 있다. 얻은 뒤에는 곧바로 넘기므로 읽기끼리는 함께 간다.
#[derive(Default)]
struct ArrivalOrder {
    numbers: Mutex<Numbers>,
    passed: Condvar,
}

#[derive(Default)]
struct Numbers {
    next: u64,
    now: u64,
}

/// 지금 차례이다. 잠금이 오류를 주거나 스레드가 패닉해도 넘긴다. 넘기지 못하면 맥락 전체가 멈춘다.
struct CurrentTurn<'a>(&'a ArrivalOrder);

impl ArrivalOrder {
    fn wait(&self) -> CurrentTurn<'_> {
        let mut numbers = self.numbers.lock().unwrap_or_else(PoisonError::into_inner);
        let mine = numbers.next;
        numbers.next += 1;
        let waited = self.passed.wait_while(numbers, |it| it.now != mine);
        drop(waited.unwrap_or_else(PoisonError::into_inner));
        CurrentTurn(self)
    }
}

impl Drop for CurrentTurn<'_> {
    fn drop(&mut self) {
        let numbers = self.0.numbers.lock();
        numbers.unwrap_or_else(PoisonError::into_inner).now += 1;
        self.0.passed.notify_all();
    }
}

pub(super) fn storage(error: ProjectContextStoreError) -> ProjectContextError {
    match error {
        ProjectContextStoreError::Stale => ProjectContextError::Stale,
        ProjectContextStoreError::SecretInText => refused("secret_in_text"),
        ProjectContextStoreError::Storage(e) => ProjectContextError::Storage(e.to_string()),
    }
}

pub(super) fn refused(reason: &str) -> ProjectContextError {
    ProjectContextError::Refused(reason.to_owned())
}

impl ProjectContextService {
    /// 처음 상태를 읽을 수 없으면 구성하는 쪽에서 기본값(꺼짐)을 준다.
    pub fn new(
        store: Arc<dyn ProjectContextStorePort>,
        index: Arc<dyn TalkIndexPort>,
        initial: ContextStatus,
        inputs: ContextInputs,
    ) -> Self {
        Self {
            store,
            index,
            inputs,
            state: RwLock::new(initial),
            order: ArrivalOrder::default(),
            putting: Mutex::default(),
        }
    }

    fn state(&self) -> ContextResult<RwLockWriteGuard<'_, ContextStatus>> {
        let _turn = self.order.wait();
        self.state
            .write()
            .map_err(|_| ProjectContextError::Storage("project_context_state".into()))
    }

    fn shared(&self) -> ContextResult<RwLockReadGuard<'_, ContextStatus>> {
        let _turn = self.order.wait();
        self.state
            .read()
            .map_err(|_| ProjectContextError::Storage("project_context_state".into()))
    }

    /// 바꾸지 않는 요청이다. 바꾸는 요청만 기다린다.
    fn readable(&self) -> ContextResult<RwLockReadGuard<'_, ContextStatus>> {
        let state = self.shared()?;
        if !state.enabled {
            return Err(ProjectContextError::Disabled);
        }
        Ok(state)
    }

    fn enabled(&self) -> ContextResult<RwLockWriteGuard<'_, ContextStatus>> {
        let state = self.state()?;
        if !state.enabled {
            return Err(ProjectContextError::Disabled);
        }
        Ok(state)
    }

    fn project(&self, id: &str, generation: u64) -> ContextResult<Project> {
        self.store
            .project(id)
            .map_err(storage)?
            .filter(|p| p.generation == generation)
            .ok_or(ProjectContextError::Stale)
    }

    fn listed(&self, status: ContextStatus) -> ContextResult<Vec<Project>> {
        let listed = (self.inputs.list_projects)(status)?;
        Ok(listed.into_iter().map(|it| it.project).collect())
    }

    pub(super) fn active(&self, reference: &PieceRef) -> ContextResult<Piece> {
        self.store
            .piece(reference)
            .map_err(storage)?
            .filter(|p| {
                p.project_id == reference.project_id
                    && p.id == reference.piece_id
                    && p.covered_by.is_none()
            })
            .ok_or_else(|| refused("piece_missing"))
    }

    pub(super) fn freshness(&self, piece: &Piece, now: i64) -> ContextResult<PieceStatus> {
        if piece.kind != PieceKind::State {
            return Ok(rules::freshness(piece, None, now));
        }
        let Some(source) =
            (self.inputs.source)(&piece.project_id, piece.source_kind, &piece.source_ref)?
        else {
            return Ok(PieceStatus::SourceMissing);
        };
        Ok(rules::freshness(piece, source.version.as_deref(), now))
    }

    /// 봇은 잠긴 이름을 가린 글을 인용한다. 원문의 그 자리를 적는다: 장부의 글은 가리지 않고, 줄 때마다 지금의 잠금으로
    /// 가린다. 되돌린 글이 상한을 넘으면 가린 채로 적는다.
    /// 원본은 상태를 놓고 읽는다: 긴 대화를 읽는 동안에도 찾기와 잠그기가 답한다. 적기 바로 앞에서 상태를 다시 본다.
    fn verify_and_put(&self, request: PutPieceRequest, statement: bool) -> ContextResult<Piece> {
        let piece = &request.piece;
        let look = || {
            let state = self.readable()?;
            let project = self.project(&piece.project_id, request.expected_generation)?;
            if project.locked && request.current_project.as_ref() != Some(&project.id) {
                return Err(ProjectContextError::Stale);
            }
            Ok(state)
        };
        drop(look()?);
        if piece.id.trim().is_empty() || piece.covered_by.is_some() {
            return Err(refused("invalid_piece"));
        }
        rules::validate_piece(piece).map_err(|_| refused("invalid_piece"))?;
        let source = (self.inputs.source)(&piece.project_id, piece.source_kind, &piece.source_ref)?
            .ok_or_else(|| refused("source_missing"))?;
        let _putting = self.putting.lock().unwrap_or_else(PoisonError::into_inner);
        let state = look()?;
        // 읽는 사이에 Claude 의 동의를 거두었다. 다른 출처는 그 동의와 상관없다.
        let of_claude =
            piece.source_kind == SourceKind::Talk && piece.source_ref.starts_with("claude:");
        if of_claude && !state.claude_talks {
            return Err(ProjectContextError::Stale);
        }
        let projects = self.store.projects().map_err(storage)?;
        // 봇은 이 프로젝트의 글을 받았으므로 그 이름은 가리지 않는다.
        let names = LockedNames::new(&projects, Some(&request.piece.project_id), &[]);
        let mut piece = self.put(request, &source, &names, statement)?;
        // 답은 화면과 일 장부에 출처로 남는다.
        names.hide_quote(&mut piece);
        Ok(piece)
    }

    fn verify(
        piece: &mut Piece,
        source: &Source,
        names: &LockedNames,
        statement: bool,
    ) -> ContextResult<()> {
        if piece.source_kind == SourceKind::Talk {
            let text = source
                .text
                .as_deref()
                .ok_or_else(|| refused("quote_missing"))?;
            let quoted = names
                .quoted(text, &piece.text)
                .ok_or_else(|| refused("quote_missing"))?;
            if statement && !rules::contains_statement(text, quoted) {
                return Err(refused("incomplete_quote"));
            }
            if quoted.chars().count() <= rules::MAX_PIECE_CHARS {
                piece.text = quoted.to_owned();
            }
        }
        Ok(())
    }

    fn put(
        &self,
        request: PutPieceRequest,
        source: &Source,
        names: &LockedNames,
        statement: bool,
    ) -> ContextResult<Piece> {
        let PutPieceRequest {
            mut piece,
            covers,
            expected_generation,
            current_project: _,
        } = request;
        Self::verify(&mut piece, source, names, statement)?;
        let current = self
            .store
            .pieces(std::slice::from_ref(&piece.project_id))
            .map_err(storage)?;
        let mut active = current.iter().filter(|p| p.covered_by.is_none());
        let same = active.find(|p| rules::same_piece(p, &piece));
        let (piece, covers) = match same {
            None => (piece, covers),
            Some(same) => match rules::seen_together(same, &piece) {
                None => return Ok(same.clone()),
                Some(marked) => (marked, Some(same.id.clone())),
            },
        };
        // save_piece는 고치기에도 쓰인다. 새 조각이 같은 ID로 덮기 판정을 건너뛰면 안 된다.
        // 표시만 다른 id 도 쓴 것이다. 같은 글에 표시를 더할 때만 아니다.
        let root = rules::unmarked(&piece.id);
        let is_more = same.is_some_and(|p| rules::unmarked(&p.id) == root);
        if current
            .iter()
            .any(|p| p.id == piece.id || (!is_more && rules::unmarked(&p.id) == root))
        {
            return Err(refused("piece_id_in_use"));
        }
        let target = covers.map(|piece_id| PieceRef {
            project_id: piece.project_id.clone(),
            piece_id,
        });
        if let Some(previous) = target.as_ref().filter(|_| same.is_none()) {
            let old = self.active(previous)?;
            match rules::cover(&old, &piece) {
                rules::Cover::Ask => return Err(ProjectContextError::AskPerson),
                rules::Cover::Keep => return Err(refused("cannot_cover")),
                rules::Cover::Duplicate => return Ok(old),
                rules::Cover::Replace => {}
            }
        }
        self.store
            .save_piece(&piece, target.as_ref(), expected_generation)
            .map_err(storage)?;
        Ok(piece)
    }

    fn save_change(
        &self,
        reference: &PieceRef,
        generation: u64,
        change: impl FnOnce(&mut Piece) -> ContextResult<()>,
    ) -> ContextResult<Piece> {
        self.project(&reference.project_id, generation)?;
        let mut piece = self.active(reference)?;
        change(&mut piece)?;
        rules::validate_piece(&piece).map_err(|_| refused("invalid_piece"))?;
        self.store
            .save_piece(&piece, None, generation)
            .map_err(storage)?;
        Ok(piece)
    }
}

impl ProjectContextPort for ProjectContextService {
    fn status(&self) -> ContextResult<ContextStatus> {
        let state = self.shared()?;
        if state.enabled {
            return self.store.status().map_err(storage);
        }
        Ok(*state)
    }

    fn configure(&self, request: ConfigureRequest) -> ContextResult<ContextStatus> {
        let mut state = self.state()?;
        if request.enabled {
            let projects = self.listed(*state)?;
            // 목록을 본 뒤 사라진 ID를 버리면 사람이 잠갔다고 생각한 채 켜진다.
            if request
                .locked_projects
                .iter()
                .any(|id| !projects.iter().any(|p| &p.id == id))
            {
                return Err(ProjectContextError::Stale);
            }
            self.store.add_projects(&projects).map_err(storage)?;
        }
        if request.enabled || state.enabled {
            *state = self
                .store
                .configure(
                    request.enabled,
                    &request.locked_projects,
                    state.claude_talks,
                )
                .map_err(storage)?;
        }
        // 켜지 않고 그만둔 답도 남기지 않는다.
        state.claude_talks &= request.enabled;
        Ok(*state)
    }

    fn set_claude(&self, read: bool) -> ContextResult<ContextStatus> {
        let mut state = self.state()?;
        if !state.enabled {
            // 켜기 전에는 파일을 만들지 않는다. 켤 때 장부에 적는다.
            state.claude_talks = read;
            return Ok(*state);
        }
        if read {
            let asked = ContextStatus {
                claude_talks: true,
                ..*state
            };
            let projects = self.listed(asked)?;
            self.store.add_projects(&projects).map_err(storage)?;
        }
        *state = self.store.configure(true, &[], read).map_err(storage)?;
        Ok(*state)
    }

    fn set_reading(&self, reading: bool) -> ContextResult<ContextStatus> {
        let mut state = self.enabled()?;
        state.progress = (self.inputs.reading)(ReadingChange::Set(reading))?;
        Ok(*state)
    }

    fn list(&self) -> ContextResult<ListResponse> {
        // 목록이 끝날 때까지 놓지 않는다. 놓으면 동의를 거두었다고 답한 뒤에 Claude Code 의 기록을 열게 된다.
        let state = self.shared()?;
        let projects = (self.inputs.list_projects)(*state)?;
        if !state.enabled {
            return Ok(ListResponse {
                projects,
                ..ListResponse::default()
            });
        }
        let ids: Vec<_> = projects.iter().map(|p| p.project.id.clone()).collect();
        let now = (self.inputs.now_ms)();
        let mut pieces = Vec::new();
        for piece in self.store.pieces(&ids).map_err(storage)? {
            if piece.covered_by.is_none() {
                pieces.push(ListedPiece {
                    status: self.freshness(&piece, now)?,
                    piece,
                });
            }
        }
        Ok(ListResponse {
            projects,
            pieces,
            ..ListResponse::default()
        })
    }

    fn known(&self) -> ContextResult<Vec<Project>> {
        let _state = self.readable()?;
        self.store.projects().map_err(storage)
    }

    fn locked_names(&self) -> ContextResult<LockedNames> {
        let projects = self.store.projects().map_err(storage)?;
        Ok(LockedNames::new(&projects, None, &[]))
    }

    fn find(&self, request: FindRequest) -> ContextResult<FindResponse> {
        let _state = self.readable()?;
        find::find(self, request)
    }

    fn find_more(&self, request: FindRequest) -> ContextResult<FindResponse> {
        let _state = self.readable()?;
        find::find_more(self, request)
    }

    fn lend(&self, request: LendRequest) -> ContextResult<LendResponse> {
        let _state = self.enabled()?;
        find::lend(self, request)
    }

    fn lends(&self, attempt_ids: &[String]) -> ContextResult<LendResponse> {
        let _state = self.readable()?;
        let lends = self.store.attempt_lends(attempt_ids).map_err(storage)?;
        Ok(LendResponse { lends })
    }

    fn put_piece(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        self.verify_and_put(request, false)
    }

    fn put_statement(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        if request.piece.source_kind != SourceKind::Talk {
            return Err(refused("not_a_talk"));
        }
        self.verify_and_put(request, true)
    }

    fn edit_piece(&self, request: EditPieceRequest) -> ContextResult<Piece> {
        let _state = self.enabled()?;
        let names = self.locked_names()?;
        let mut piece = self.save_change(&request.piece, request.expected_generation, |piece| {
            let restored = |before: &str, edited: &str| {
                let text = names.restored(before, edited);
                text.ok_or_else(|| refused("hidden_names"))
            };
            let before = piece.ask.as_deref().unwrap_or_default();
            let ask = request.ask.map(|ask| restored(before, &ask));
            piece.ask = ask.transpose()?;
            piece.text = restored(&piece.text, &request.text)?;
            piece.author = PieceAuthor::Person {};
            Ok(())
        })?;
        names.hide_quote(&mut piece);
        Ok(piece)
    }

    fn pin_piece(&self, request: PinPieceRequest) -> ContextResult<Piece> {
        let _state = self.enabled()?;
        let names = self.locked_names()?;
        let mut piece = self.save_change(&request.piece, request.expected_generation, |piece| {
            piece.pinned = request.pinned;
            Ok(())
        })?;
        names.hide_quote(&mut piece);
        Ok(piece)
    }

    fn delete_piece(&self, request: DeletePieceRequest) -> ContextResult<Empty> {
        let _state = self.enabled()?;
        self.store
            .delete_piece(&request.piece, request.expected_generation)
            .map_err(storage)?;
        Ok(Empty {})
    }

    fn lock(&self, request: LockRequest) -> ContextResult<Project> {
        let _state = self.enabled()?;
        let mut project = self.project(&request.project_id, request.expected_generation)?;
        project.locked = request.locked;
        self.store
            .save_project(&project, request.expected_generation)
            .map_err(storage)?;
        Ok(project)
    }

    fn forget(&self, request: ForgetRequest) -> ContextResult<ForgottenProject> {
        let _state = self.enabled()?;
        let id = &request.project_id;
        // 장부의 거래가 끝나고 색인을 지우기 전에 멈춘 요청은 표식으로 마친다.
        let previous = self
            .store
            .forgotten()
            .map_err(storage)?
            .into_iter()
            .find(|marker| {
                marker.project_id == *id
                    && Some(marker.generation) == request.expected_generation.checked_add(1)
            });
        let forgotten = if let Some(marker) = previous {
            marker
        } else {
            let project = self.project(id, request.expected_generation)?;
            let mut sources = (self.inputs.source_ids)(&project)?;
            sources.extend(self.index.source_ids(id).map_err(storage)?);
            sources.sort_unstable();
            sources.dedup();
            self.store
                .forget(id, request.expected_generation, &sources)
                .map_err(storage)?
        };
        self.index.forget(&forgotten).map_err(storage)?;
        Ok(forgotten)
    }

    fn clear_index(&self, request: ClearIndexRequest) -> ContextResult<ContextStatus> {
        let mut state = self.enabled()?;
        state.progress = (self.inputs.reading)(ReadingChange::Set(false))?;
        self.index
            .clear(request.project_id.as_deref())
            .map_err(storage)?;
        let counted = (self.inputs.reading)(ReadingChange::IndexCleared(request.project_id));
        state.progress = counted.map_err(|error| match error {
            // 사본은 이미 지웠다. 목록을 읽지 못한 것을 "바꾸지 않았다" 는 거절로 답하지 않는다.
            ProjectContextError::Refused(reason) => ProjectContextError::Storage(reason),
            error => error,
        })?;
        Ok(*state)
    }
}

#[cfg(test)]
mod tests;
