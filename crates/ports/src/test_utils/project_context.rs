//! 후속 봇 이슈가 함께 쓰는 가짜 맥락이다. 운영의 순위, 잠금, 저장 규칙을 대신하지 않는다.
use crate::application::port::inbound::project_context_port::*;
use crate::domain::project_context::*;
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
    pub finds: Vec<FindRequest>,
    pub lends: Vec<Lend>,
    pub puts: Vec<PutPieceRequest>,
    pub now: i64,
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

fn find_piece<'a>(
    state: &'a mut FakeContextState,
    reference: &PieceRef,
    generation: u64,
) -> ContextResult<&'a mut Piece> {
    let project = state
        .listed
        .projects
        .iter()
        .find(|p| p.id == reference.project_id)
        .ok_or_else(|| ProjectContextError::Refused("fixture_project_missing".into()))?;
    if project.generation != generation {
        return Err(ProjectContextError::Stale);
    }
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
        Ok(self.state.lock().unwrap().status)
    }
    fn configure(&self, request: ConfigureRequest) -> ContextResult<ContextStatus> {
        let mut state = self.state.lock().unwrap();
        state.status.enabled = request.enabled;
        state.status.progress.reading |= request.enabled && state.status.progress.read_talks == 0;
        for project in &mut state.listed.projects {
            if request.locked_projects.contains(&project.id) {
                project.locked = true;
            }
        }
        Ok(state.status)
    }
    fn set_reading(&self, reading: bool) -> ContextResult<ContextStatus> {
        let mut state = self.enabled()?;
        state.status.progress.reading = reading;
        Ok(state.status)
    }
    fn list(&self) -> ContextResult<ListResponse> {
        let state = self.state.lock().unwrap();
        let mut listed = state.listed.clone();
        if !state.status.enabled {
            listed.pieces.clear();
        }
        Ok(listed)
    }
    fn find(&self, request: FindRequest) -> ContextResult<FindResponse> {
        let mut state = self.enabled()?;
        state.finds.push(request);
        Ok(state.found.clone())
    }
    fn lend(&self, request: LendRequest) -> ContextResult<LendResponse> {
        let mut state = self.enabled()?;
        let lends: ContextResult<Vec<_>> = request
            .pieces
            .iter()
            .map(|reference| {
                let piece = state
                    .listed
                    .pieces
                    .iter()
                    .find(|p| {
                        p.piece.id == reference.piece_id
                            && p.piece.project_id == reference.project_id
                    })
                    .ok_or_else(|| ProjectContextError::Refused("fixture_piece_missing".into()))?;
                Ok(Lend {
                    work_id: request.work_id.clone(),
                    attempt_id: request.attempt_id.clone(),
                    piece: ReadPiece::from(&piece.piece),
                    at: state.now,
                })
            })
            .collect();
        let lends = lends?;
        state.lends.extend(lends.clone());
        Ok(LendResponse { lends })
    }
    fn put_piece(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        let mut state = self.enabled()?;
        let project = state
            .listed
            .projects
            .iter()
            .find(|p| p.id == request.piece.project_id)
            .ok_or_else(|| ProjectContextError::Refused("fixture_project_missing".into()))?;
        if project.generation != request.expected_generation {
            return Err(ProjectContextError::Stale);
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
        let project = state
            .listed
            .projects
            .iter_mut()
            .find(|p| p.id == request.project_id)
            .ok_or_else(|| ProjectContextError::Refused("fixture_project_missing".into()))?;
        if project.generation != request.expected_generation {
            return Err(ProjectContextError::Stale);
        }
        project.locked = request.locked;
        Ok(project.clone())
    }
    fn forget(&self, request: ForgetRequest) -> ContextResult<ForgottenProject> {
        let mut state = self.enabled()?;
        let project = state
            .listed
            .projects
            .iter_mut()
            .find(|p| p.id == request.project_id)
            .ok_or_else(|| ProjectContextError::Refused("fixture_project_missing".into()))?;
        if project.generation != request.expected_generation {
            return Err(ProjectContextError::Stale);
        }
        project.generation += 1;
        let generation = project.generation;
        state
            .listed
            .pieces
            .retain(|p| p.piece.project_id != request.project_id);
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
            total_talks: state.status.progress.total_talks,
            ..Default::default()
        };
        Ok(state.status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let lent = fake
            .lend(LendRequest {
                work_id: "fixture-work".into(),
                attempt_id: "fixture-attempt".into(),
                current_project: Some(piece.project_id.clone()),
                recipient: ContextRecipient::Local,
                pieces: vec![reference.clone()],
                allowed_projects: vec![piece.project_id.clone()],
            })
            .unwrap();
        fake.edit_piece(EditPieceRequest {
            piece: reference,
            text: "바뀐 샘플".into(),
            ask: piece.ask.clone(),
            expected_generation: 0,
        })
        .unwrap();
        assert_eq!(fake.state.lock().unwrap().lends, lent.lends);
        assert_eq!(lent.lends[0].piece.text, piece.text);
        piece.id = "piece-2".into();
        fake.put_piece(PutPieceRequest {
            piece: piece.clone(),
            expected_generation: 0,
        })
        .unwrap();
        assert_eq!(fake.state.lock().unwrap().puts[0].piece, piece);
    }
}
