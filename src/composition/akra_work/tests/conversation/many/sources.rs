//! #4774. 실제 듣기와 SQLite를 지나 화면에 내보내는 답을 확인한다.
use super::*;
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::application::service::akra_work::listen::{ListenService, many::ManyContext};
use crate::domain::project_context::{
    PieceKind, PieceStatus, ReadPiece, SourceKind, rules::mark_seen,
};

struct Ear;

impl AkraWorkBotPort for Ear {
    fn read(&self, request: AkraWorkBotRequest<'_>, _: &AtomicBool, _: Duration) -> Result<String> {
        let input: Value = serde_json::from_str(request.data)?;
        let m = &input["messages"][0];
        let record = &input["records"][0];
        assert_eq!(record["text"], "오후에 받는다");
        Ok(json!({"turns": [{
            "number":m["number"], "text":m["text"], "occurrence":m["occurrence"],
            "action":"reply","project":"p3","reply":"오후입니다.","cites":[record["id"]],
            "workId":"","answers":[],"appliesTo":[],"keep":""
        }], "search":[]})
        .to_string())
    }
}

fn fresh(world: &World, port: &FakeProjectContext, policy: &Policy) -> u64 {
    let db = Arc::new(ledger(world));
    let number = db.say(&say("예시3 사진은 언제 받지?")).unwrap();
    let mut settings = world.settings.load();
    settings.on = vec![Engine::Codex];
    world.settings.save(&settings).unwrap();
    let env = ManyContext {
        projects: policy,
        context: port,
        now: START,
        budget: deciding().budget,
    };
    let service = ListenService::new(db.clone(), Arc::new(Ear), world.settings.clone());
    assert!(
        service
            .hear_many(&env, &AtomicBool::new(false), Duration::from_secs(1))
            .unwrap()
    );
    let saved = db.said(number).unwrap();
    assert!(saved[0].text.contains("오후입니다."));
    assert_eq!(saved[0].read_pieces.len(), 1);
    number
}

fn listed(world: &World) -> (Arc<FakeProjectContext>, Arc<Policy>) {
    let (port, policy) = connect(world, 3);
    let mut state = port.state.lock().unwrap();
    state.listed.projects[2].project.generation = 4;
    state.found.candidates = vec![ProjectCandidate {
        project_id: "p3".into(),
        name: "예시3".into(),
    }];
    state.found.pieces = vec![ReadPiece {
        kind: PieceKind::Fact,
        status: PieceStatus::Current,
        piece_id: mark_seen("date", "p3", ["p2"].into_iter()),
        project_id: "p3".into(),
        ask: None,
        text: "오후에 받는다".into(),
        source_kind: SourceKind::Said,
        source_ref: "1".into(),
        source_version: None,
        seen_at: START,
        said_at: None,
    }];
    drop(state);
    (port, policy)
}

async fn visible(world: &World, after: u64, expected: bool) {
    let response = read(world, after).await;
    let said = &response.said[0];
    assert_eq!(said.text.contains("오후입니다."), expected, "{}", said.text);
    assert_eq!(said.read_pieces.len(), usize::from(expected));
    assert_eq!(json!(said).to_string().contains("오후에 받는다"), expected);
}

#[tokio::test]
async fn current_evidence_survives_reopening_but_not_lock_forget_or_reuse() {
    let mut world = World::new();
    let (port, policy) = listed(&world);
    let original = fresh(&world, &port, &policy);
    visible(&world, original, true).await;

    port.state.lock().unwrap().status.enabled = false;
    visible(&world, original, false).await;
    world.restart();
    // 여러 프로젝트 연결이 아직 없는 동안도 새 출처의 세대를 확인할 수 없다.
    visible(&world, original, false).await;
    let (port, policy) = listed(&world);
    visible(&world, original, true).await;
    policy.lock_during_read.store(true, Ordering::SeqCst);
    visible(&world, original, false).await;
    visible(&world, original, true).await;
    for index in [1, 2] {
        port.state.lock().unwrap().listed.projects[index]
            .project
            .locked = true;
        visible(&world, original, false).await;
        port.state.lock().unwrap().listed.projects[index]
            .project
            .locked = false;
        visible(&world, original, true).await;
    }
    let mut removed = port.state.lock().unwrap().listed.projects.pop().unwrap();
    visible(&world, original, false).await;
    removed.project.generation += 1;
    port.state.lock().unwrap().listed.projects.push(removed);
    visible(&world, original, false).await;
    let newer = fresh(&world, &port, &policy);
    visible(&world, newer, true).await;
    visible(&world, original, false).await;

    let mut writer = port.state.lock().unwrap().listed.projects.remove(1);
    visible(&world, newer, false).await;
    writer.project.generation += 1;
    port.state.lock().unwrap().listed.projects.push(writer);
    visible(&world, newer, false).await;
    assert_eq!(world.dots.sends(), 0);
}

#[tokio::test]
async fn a_record_the_listener_saw_also_limits_the_answer_even_when_not_cited() {
    let world = World::new();
    let (port, policy) = listed(&world);
    {
        let mut state = port.state.lock().unwrap();
        let mut other = state.found.pieces[0].clone();
        other.piece_id = "extra".into();
        other.project_id = "p1".into();
        other.text = "다른 기록".into();
        state.found.pieces.push(other);
        state.found.candidates.push(ProjectCandidate {
            project_id: "p1".into(),
            name: "같은 이름".into(),
        });
    }
    let number = fresh(&world, &port, &policy);
    visible(&world, number, true).await;
    port.state.lock().unwrap().listed.projects[0].project.locked = true;
    visible(&world, number, false).await;
}
