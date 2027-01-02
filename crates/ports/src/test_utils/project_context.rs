//! 후속 봇 이슈가 함께 쓰는 가짜 맥락이다. 운영의 순위, 잠금, 저장 규칙을 대신하지 않는다.
use crate::application::port::inbound::project_context_port::*;
use crate::domain::project_context::{locked_names::LockedNames, *};
use std::sync::Mutex;

#[derive(Default)]
pub struct FakeProjectContext {
    pub state: Mutex<FakeContextState>,
}

#[derive(Default)]
pub struct FakeContextState {
    pub status: ContextStatus,
    pub listed: ListResponse,
    pub found: FindResponse,
    /// 다시 찾은 답이다. 없으면 `found` 이다.
    pub more: Option<FindResponse>,
    pub finds: Vec<FindRequest>,
    pub lends: Vec<Lend>,
    pub puts: Vec<PutPieceRequest>,
    pub now: i64,
    /// 이 이름의 읽기 (`status`, `lends`, `list`, `known`, `find`) 는 실패한다.
    pub fails: Option<&'static str>,
    /// 이 이름의 읽기 (`known`, `find`, `lends`, `list`) 바로 뒤에 한 번 바꾼다. 부르는 쪽은 바꾸기 전의 것으로 글을 준비한다.
    pub after: Option<(&'static str, FakeContextChange)>,
}

pub type FakeContextChange = fn(&mut FakeContextState);

impl FakeContextState {
    fn reads(&self, name: &str) -> ContextResult<()> {
        if self.fails == Some(name) {
            return Err(ProjectContextError::Stale);
        }
        Ok(())
    }

    fn was_read(&mut self, name: &str) {
        if let Some((_, change)) = self.after.take_if(|it| it.0 == name) {
            change(self);
        }
    }
}

impl FakeProjectContext {
    /// 공유 본보기의 조각만 채운다. 켜기는 명시적으로 해야 한다.
    pub fn from_fixture() -> Self {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/project_context_contract_v1.json"
        ))
        .unwrap();
        Self {
            state: Mutex::new(FakeContextState {
                listed: serde_json::from_value(fixture["methods"]["list"]["result"].clone())
                    .unwrap(),
                found: serde_json::from_value(fixture["methods"]["find"]["result"].clone())
                    .unwrap(),
                now: 1_800_000_000_001,
                ..Default::default()
            }),
        }
    }

    fn enabled(&self) -> ContextResult<std::sync::MutexGuard<'_, FakeContextState>> {
        let state = self.state.lock().unwrap();
        if !state.status.enabled {
            return Err(ProjectContextError::Disabled);
        }
        Ok(state)
    }
}

fn find_project<'a>(
    state: &'a mut FakeContextState,
    id: &str,
    generation: u64,
) -> ContextResult<&'a mut Project> {
    let project = state
        .listed
        .projects
        .iter_mut()
        .map(|listed| &mut listed.project)
        .find(|p| p.id == id)
        .ok_or_else(|| ProjectContextError::Refused("fixture_project_missing".into()))?;
    if project.generation != generation {
        return Err(ProjectContextError::Stale);
    }
    Ok(project)
}

fn find_piece<'a>(
    state: &'a mut FakeContextState,
    reference: &PieceRef,
    generation: u64,
) -> ContextResult<&'a mut Piece> {
    find_project(state, &reference.project_id, generation)?;
    state
        .listed
        .pieces
        .iter_mut()
        .find(|p| p.piece.id == reference.piece_id && p.piece.project_id == reference.project_id)
        .map(|listed| &mut listed.piece)
        .ok_or_else(|| ProjectContextError::Refused("fixture_piece_missing".into()))
}

impl ProjectContextPort for FakeProjectContext {
    fn status(&self) -> ContextResult<ContextStatus> {
        let state = self.state.lock().unwrap();
        state.reads("status")?;
        Ok(state.status)
    }
    fn configure(&self, request: ConfigureRequest) -> ContextResult<ContextStatus> {
        let mut state = self.state.lock().unwrap();
        let known = |id: &String| state.listed.projects.iter().any(|p| p.project.id == *id);
        if !request.locked_projects.iter().all(known) {
            return Err(ProjectContextError::Stale);
        }
        state.status.enabled = request.enabled;
        state.status.claude_talks &= request.enabled;
        for ListedProject { project, .. } in &mut state.listed.projects {
            project.locked |= request.locked_projects.contains(&project.id);
        }
        Ok(state.status)
    }
    fn set_reading(&self, reading: bool) -> ContextResult<ContextStatus> {
        let mut state = self.enabled()?;
        state.status.progress.state = if reading {
            ReadState::Reading
        } else {
            ReadState::Stopped
        };
        Ok(state.status)
    }
    fn set_claude(&self, read: bool) -> ContextResult<ContextStatus> {
        let mut state = self.state.lock().unwrap();
        state.status.claude_talks = read;
        Ok(state.status)
    }
    fn list(&self) -> ContextResult<ListResponse> {
        let mut state = self.state.lock().unwrap();
        state.reads("list")?;
        let mut listed = state.listed.clone();
        state.was_read("list");
        if !state.status.enabled {
            listed.pieces.clear();
        }
        Ok(listed)
    }
    fn known(&self) -> ContextResult<Vec<Project>> {
        let mut state = self.enabled()?;
        state.reads("known")?;
        let known = state.listed.projects.iter();
        let known = known.map(|it| it.project.clone()).collect();
        state.was_read("known");
        Ok(known)
    }
    fn locked_names(&self) -> ContextResult<LockedNames> {
        let state = self.state.lock().unwrap();
        state.reads("known")?;
        Ok(state.listed.locked_names(None, &[]))
    }
    fn find_more(&self, request: FindRequest) -> ContextResult<FindResponse> {
        let found = self.find(request)?;
        Ok(self.state.lock().unwrap().more.clone().unwrap_or(found))
    }
    fn find(&self, request: FindRequest) -> ContextResult<FindResponse> {
        let mut state = self.enabled()?;
        state.reads("find")?;
        state.finds.push(request);
        let found = state.found.clone();
        state.was_read("find");
        Ok(found)
    }
    fn lend(&self, request: LendRequest) -> ContextResult<LendResponse> {
        let mut state = self.enabled()?;
        // 허락의 뜻과 가린 이름만 흉내 낸다. 운영의 규칙은 M4 의 것이다.
        let local = request.recipient == ContextRecipient::Local;
        let current = request.current_project.as_deref().filter(|_| local);
        let names = (state.listed).locked_names(current, &request.granted_projects);
        let needs_grant = |id: &String| {
            let own = request.recipient == ContextRecipient::Local
                && request.current_project.as_ref() == Some(id);
            let locked = state
                .listed
                .projects
                .iter()
                .any(|p| p.project.id == *id && p.project.locked);
            locked && !own && !request.granted_projects.contains(id)
        };
        let lends: ContextResult<Vec<_>> = request
            .pieces
            .iter()
            .enumerate()
            .filter(|(index, reference)| {
                !request.pieces[..*index].contains(reference) && !needs_grant(&reference.project_id)
            })
            .map(|(_, reference)| {
                // 같은 시도와 조각은 처음 적은 글 그대로이다.
                if let Some(lent) = state.lends.iter().find(|lent| {
                    lent.attempt_id == request.attempt_id
                        && lent.piece.piece_id == reference.piece_id
                        && lent.piece.project_id == reference.project_id
                }) {
                    let mut lent = lent.clone();
                    names.hide(&mut lent.piece);
                    return Ok(lent);
                }
                let piece = state
                    .listed
                    .pieces
                    .iter()
                    .find(|p| {
                        p.piece.id == reference.piece_id
                            && p.piece.project_id == reference.project_id
                    })
                    .ok_or_else(|| ProjectContextError::Refused("fixture_piece_missing".into()))?;
                let mut piece = ReadPiece::from(&piece.piece);
                names.hide(&mut piece);
                Ok(Lend {
                    work_id: request.work_id.clone(),
                    attempt_id: request.attempt_id.clone(),
                    piece,
                    at: state.now,
                })
            })
            .collect();
        let lends = lends?;
        for lend in &lends {
            if !state.lends.contains(lend) {
                state.lends.push(lend.clone());
            }
        }
        Ok(LendResponse { lends })
    }
    fn lends(&self, attempt_ids: &[String]) -> ContextResult<LendResponse> {
        let mut state = self.enabled()?;
        let read = state.reads("lends");
        state.was_read("lends");
        read?;
        let mut lends = state.lends.clone();
        lends.retain(|lend| attempt_ids.contains(&lend.attempt_id));
        Ok(LendResponse { lends })
    }
    fn put_statement(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        // 이 대역은 검색에서 준 문장이 원본의 전부다. 원문 대조는 실제 서비스에서 시험한다.
        self.put_piece(request)
    }
    fn put_piece(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        let mut state = self.enabled()?;
        let project_id = &request.piece.project_id;
        find_project(&mut state, project_id, request.expected_generation)?;
        let same =
            |piece: &&Piece| piece.covered_by.is_none() && rules::same_piece(piece, &request.piece);
        if let Some(piece) = state.listed.pieces.iter().map(|p| &p.piece).find(same) {
            return Ok(piece.clone());
        }
        // 고정한 조각을 덮으려면 묻는다는 것만 흉내 낸다. 힘의 순서는 M4 의 것이다.
        let pinned = |listed: &ListedPiece| {
            listed.piece.pinned
                && listed.piece.project_id == *project_id
                && request.covers.as_ref() == Some(&listed.piece.id)
        };
        if state.listed.pieces.iter().any(pinned) {
            return Err(ProjectContextError::AskPerson);
        }
        state.puts.push(request.clone());
        state.listed.pieces.push(ListedPiece {
            piece: request.piece.clone(),
            status: PieceStatus::Unchecked,
        });
        Ok(request.piece)
    }
    fn edit_piece(&self, request: EditPieceRequest) -> ContextResult<Piece> {
        let mut state = self.enabled()?;
        let piece = find_piece(&mut state, &request.piece, request.expected_generation)?;
        piece.text = request.text;
        piece.ask = request.ask;
        Ok(piece.clone())
    }
    fn pin_piece(&self, request: PinPieceRequest) -> ContextResult<Piece> {
        let mut state = self.enabled()?;
        let piece = find_piece(&mut state, &request.piece, request.expected_generation)?;
        piece.pinned = request.pinned;
        Ok(piece.clone())
    }
    fn delete_piece(&self, request: DeletePieceRequest) -> ContextResult<Empty> {
        let mut state = self.enabled()?;
        find_piece(&mut state, &request.piece, request.expected_generation)?;
        state.listed.pieces.retain(|p| {
            p.piece.id != request.piece.piece_id || p.piece.project_id != request.piece.project_id
        });
        Ok(Empty {})
    }
    fn lock(&self, request: LockRequest) -> ContextResult<Project> {
        let mut state = self.enabled()?;
        let project = find_project(&mut state, &request.project_id, request.expected_generation)?;
        project.locked = request.locked;
        Ok(project.clone())
    }
    fn forget(&self, request: ForgetRequest) -> ContextResult<ForgottenProject> {
        let mut state = self.enabled()?;
        let project = find_project(&mut state, &request.project_id, request.expected_generation)?;
        project.generation += 1;
        let generation = project.generation;
        let listed = &mut state.listed;
        listed
            .projects
            .retain(|it| it.project.id != request.project_id);
        listed
            .pieces
            .retain(|it| it.piece.project_id != request.project_id);
        state
            .lends
            .retain(|lend| lend.piece.project_id != request.project_id);
        Ok(ForgottenProject {
            project_id: request.project_id,
            generation,
            source_ids: Vec::new(),
        })
    }
    fn clear_index(&self, _request: ClearIndexRequest) -> ContextResult<ContextStatus> {
        let mut state = self.enabled()?;
        state.status.progress = ReadProgress {
            state: ReadState::Stopped,
            total_talks: state.status.progress.total_talks,
            ..Default::default()
        };
        Ok(state.status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ContextRecipient::{Dot, Local};

    #[test]
    fn off_until_configured_and_records_immutable_lends_and_puts() {
        let fake = FakeProjectContext::from_fixture();
        assert_eq!(fake.status().unwrap(), ContextStatus::default());
        let off = fake.list().unwrap();
        assert!(!off.projects.is_empty() && off.pieces.is_empty());
        assert_eq!(fake.set_reading(true), Err(ProjectContextError::Disabled));
        fake.configure(ConfigureRequest {
            enabled: true,
            locked_projects: vec![],
        })
        .unwrap();
        let mut piece = fake.list().unwrap().pieces.remove(0).piece;
        let reference = PieceRef {
            piece_id: piece.id.clone(),
            project_id: piece.project_id.clone(),
        };
        let request = LendRequest {
            work_id: "fixture-work".into(),
            attempt_id: "fixture-attempt".into(),
            current_project: Some(piece.project_id.clone()),
            recipient: ContextRecipient::Local,
            pieces: vec![reference.clone(), reference.clone()],
            granted_projects: vec![],
        };
        let first = fake.lend(request.clone()).unwrap();
        assert_eq!(first.lends.len(), 1);
        fake.state.lock().unwrap().now += 1;
        fake.edit_piece(EditPieceRequest {
            piece: reference.clone(),
            text: "바뀐 샘플".into(),
            ask: piece.ask.clone(),
            expected_generation: 0,
        })
        .unwrap();
        assert_eq!(fake.lend(request).unwrap(), first);
        assert_eq!(fake.lends(&["fixture-attempt".into()]).unwrap(), first);
        assert!(fake.lends(&["other".into()]).unwrap().lends.is_empty());
        assert_eq!(first.lends[0].piece.text, piece.text);
        piece.id = "piece-2".into();
        let put = PutPieceRequest {
            piece,
            covers: Some(reference.piece_id.clone()),
            current_project: None,
            expected_generation: 0,
        };
        let pin = |pinned| {
            fake.pin_piece(PinPieceRequest {
                piece: reference.clone(),
                pinned,
                expected_generation: 0,
            })
            .unwrap()
        };
        pin(true);
        assert_eq!(
            fake.put_piece(put.clone()),
            Err(ProjectContextError::AskPerson)
        );
        assert!(fake.state.lock().unwrap().puts.is_empty());
        pin(false);
        fake.put_piece(put.clone()).unwrap();
        let mut again = put.clone();
        again.piece.id = "piece-3".into();
        assert_eq!(fake.put_piece(again.clone()).unwrap(), put.piece);
        assert_eq!(fake.state.lock().unwrap().puts, std::slice::from_ref(&put));
        again.piece.ask = Some("다른 물음은?".into());
        assert_eq!(fake.put_piece(again.clone()).unwrap(), again.piece);
        assert_eq!(fake.state.lock().unwrap().puts, [put, again]);
    }

    #[test]
    fn turning_on_only_adds_locks_and_refuses_an_unknown_project_whole() {
        let fake = FakeProjectContext::from_fixture();
        let known = fake.list().unwrap().projects[0].project.id.clone();
        let turn_on = |locked_projects: &[&str]| {
            fake.configure(ConfigureRequest {
                enabled: true,
                locked_projects: locked_projects.iter().map(|id| id.to_string()).collect(),
            })
        };
        let before = fake.list().unwrap();
        assert_eq!(
            turn_on(&[&known, "p-unknown"]),
            Err(ProjectContextError::Stale)
        );
        assert!(!fake.status().unwrap().enabled);
        assert_eq!(fake.list().unwrap(), before);
        turn_on(&[&known]).unwrap();
        turn_on(&[]).unwrap();
        assert!(fake.list().unwrap().projects[0].project.locked);
    }

    #[test]
    fn an_empty_grant_leaves_out_only_the_locked_pieces_that_need_one() {
        let fake = FakeProjectContext::from_fixture();
        fake.configure(ConfigureRequest {
            enabled: true,
            locked_projects: vec![],
        })
        .unwrap();
        let project = "p-example".to_string();
        let lent = |recipient, current: Option<&String>, granted: &[String]| {
            let request = LendRequest {
                work_id: "fixture-work".into(),
                attempt_id: "fixture-attempt".into(),
                current_project: current.cloned(),
                recipient,
                pieces: vec![PieceRef {
                    piece_id: "piece-1".into(),
                    project_id: project.clone(),
                }],
                granted_projects: granted.to_vec(),
            };
            fake.lend(request).unwrap().lends.len()
        };
        assert_eq!(lent(Dot, None, &[]), 1);
        fake.lock(LockRequest {
            project_id: project.clone(),
            locked: true,
            expected_generation: 0,
        })
        .unwrap();
        assert_eq!(lent(Local, None, &[]), 0);
        assert_eq!(lent(Local, Some(&project), &[]), 1);
        assert_eq!(lent(Dot, Some(&project), &[]), 0);
        assert_eq!(lent(Dot, Some(&project), std::slice::from_ref(&project)), 1);
    }

    #[test]
    fn only_a_reading_request_or_a_clear_changes_the_reading_state() {
        let fake = FakeProjectContext::from_fixture();
        let restart = || {
            for enabled in [false, true] {
                let locked_projects = vec![];
                fake.configure(ConfigureRequest {
                    enabled,
                    locked_projects,
                })
                .unwrap();
            }
            fake.status().unwrap().progress
        };
        assert_eq!(restart().state, ReadState::Reading);
        // 한 대화도 읽기 전에 멈췄다.
        let stopped = fake.set_reading(false).unwrap().progress;
        assert_eq!((stopped.state, stopped.read_talks), (ReadState::Stopped, 0));
        assert_eq!(restart(), stopped);
        assert_eq!(
            fake.set_reading(true).unwrap().progress.state,
            ReadState::Reading
        );

        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/project_context_contract_v1.json"
        ))
        .unwrap();
        for sample in fixture["progressByPhase"].as_object().unwrap().values() {
            let progress: ReadProgress = serde_json::from_value(sample.clone()).unwrap();
            fake.state.lock().unwrap().status.progress = progress;
            assert_eq!(restart(), progress);
            let cleared = ReadProgress {
                state: ReadState::Stopped,
                total_talks: progress.total_talks,
                ..Default::default()
            };
            fake.clear_index(ClearIndexRequest { project_id: None })
                .unwrap();
            assert_eq!(restart(), cleared);
        }
    }
}
