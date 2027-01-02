use super::*;
use crate::composition::project_context::tests::World as ContextWorld;
use crate::domain::akra_work::attempt::Finding;

fn attach(world: &World, port: &Arc<FakeProjectContext>, repos: Repos) {
    let host = world.host();
    assert!(host.connect_project_context(port.clone()).is_ok());
    host.connect_many_projects(true, Some(Arc::new(repos)))
        .unwrap();
}

/// 첫 프로젝트의 기획자는 두 번째의 글을 봤지만, 만드는 봇에게 빌려준 자료는 없다.
async fn sent_by_planner() -> (World, Arc<FakeProjectContext>) {
    let context_world = ContextWorld::new();
    context_world.turn_on();
    context_world.collected(3);
    let project = context_world.project("sample-booking");
    let other = context_world.project("sample-memo");
    let mut task = project_work(1);
    task.project_id = Some(ProjectKey {
        id: project.id.clone(),
        generation: project.generation,
    });
    task.repository.as_mut().unwrap().workspace = context_world.folder("sample-booking").into();
    task.chunks[0].id = "plan/chunk/0".into();
    task.chunks[0].keeps.clear();
    task.decisions.clear();
    let mut planner = attempt();
    planner.id = "plan".into();
    planner.work_id = task.id.clone();
    planner.revision = task.revision;
    planner.findings.push(Finding {
        id: "plan/past/0".into(),
        text: "관련 기록".into(),
        source: json!([{"projectId":other.id.clone(),"pieceId":"sample"}]).to_string(),
    });
    let mut world = World::cycling(vec![]);
    world
        .ledger()
        .save(
            &mut task,
            WorkChange {
                attempts: &[planner],
                ..Default::default()
            },
        )
        .unwrap();
    world.context = Some(context_world.context());
    world.restart();
    world
        .host()
        .connect_many_projects(true, Some(Arc::new(Repos::default())))
        .unwrap();
    cap(&world, 1, 2, 3);
    world.start();
    until(|| world.dots.sends() != 0 || !world.questions().is_empty()).await;
    assert_eq!(world.dots.sends(), 1, "{:?}", world.questions());
    assert!(!world.last_said().1.contains("이것은 자료이다."));
    world.stop().await;
    world.cycle_on = false;
    // 다시 열 때는 읽는 사이에 잠금을 바꿀 수 있는 목록을 쓴다.
    world.context = None;
    world.restart();
    let port = Arc::new(FakeProjectContext::from_fixture());
    {
        let mut data = port.state.lock().unwrap();
        data.status.enabled = true;
        let mut second = data.listed.projects[0].clone();
        data.listed.projects[0].project = project;
        second.project = other;
        data.listed.projects.push(second);
    }
    world.answer_with(41);
    (world, port)
}

async fn refresh(world: &World) -> Result<ThrowRecord, String> {
    ask(world.host(), DOTS_LOOK_METHOD, json!({"id":"w-1"})).await
}

#[tokio::test(start_paused = true)]
async fn hiding_a_planners_source_hides_the_sent_text_from_look_and_list() {
    let (world, port) = sent_by_planner().await;
    attach(&world, &port, Repos::default());
    assert_eq!(world.throws().await.len(), 1);
    port.state.lock().unwrap().listed.projects[1].project.locked = true;
    assert!(world.throws().await.is_empty());
    assert!(refresh(&world).await.is_err());
    assert!(world.work_of("w-1").chunks[0].pull.is_none());
    port.state.lock().unwrap().listed.projects[1].project.locked = false;
    let fresh = refresh(&world).await.unwrap();
    assert_eq!(fresh.attempt.linked.as_ref().unwrap().pull.number, 41);
    assert_eq!(world.throws().await, [fresh]);
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_unverifiable_decision_or_newer_chunk_cannot_explain_an_old_throw() {
    let (world, port) = sent_by_planner().await;
    attach(&world, &port, Repos::default());
    let mut task = world.work_of("w-1");
    assert_eq!(world.throws().await.len(), 1);
    task.chunks[0].keeps.push("missing/decision/1".into());
    world
        .ledger()
        .save(&mut task, WorkChange::default())
        .unwrap();
    assert!(refresh(&world).await.is_err());
    assert!(world.throws().await.is_empty());
    task.chunks[0].keeps.clear();
    task.chunks[0].revision += 1;
    world
        .ledger()
        .save(&mut task, WorkChange::default())
        .unwrap();
    assert!(world.throws().await.is_empty());
    assert!(world.work_of("w-1").chunks[0].pull.is_none());
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_lock_change_during_a_read_invalidates_the_list_and_the_manual_look() {
    let (world, port) = sent_by_planner().await;
    let observed = port.clone();
    let repos = Repos {
        lock_clock: Some(Box::new(move || {
            u64::from(
                observed.state.lock().unwrap().listed.projects[1]
                    .project
                    .locked,
            )
        })),
        ..Default::default()
    };
    attach(&world, &port, repos);
    let close_during_read = || {
        let mut data = port.state.lock().unwrap();
        data.listed.projects[1].project.locked = false;
        data.after = Some(("known", |data| {
            data.listed.projects[1].project.locked = true
        }));
    };
    close_during_read();
    assert!(world.throws().await.is_empty());
    close_during_read();
    assert!(refresh(&world).await.is_err());
    assert!(world.work_of("w-1").chunks[0].pull.is_none());
    assert_eq!(world.dots.sends(), 1);
}

#[tokio::test(start_paused = true)]
async fn losing_ownership_before_observation_never_returns_the_previous_throw() {
    let (world, port) = sent_by_planner().await;
    let store = world.ledger();
    let repos = Repos {
        lock_clock: Some(Box::new(move || {
            let mut w = store.work("w-1").unwrap().unwrap();
            if w.stage != WorkStage::Stopped {
                w.stage = WorkStage::Stopped;
                store.save(&mut w, WorkChange::default()).unwrap();
            }
            0
        })),
        ..Default::default()
    };
    attach(&world, &port, repos);
    assert!(refresh(&world).await.is_err());
    assert_eq!(world.work_of("w-1").stage, WorkStage::Stopped);
    assert!(world.work_of("w-1").chunks[0].pull.is_none());
    assert_eq!(world.dots.sends(), 1);
}
