//! 합성 프로젝트와 실제 SQLite로 듣기와 선택을 검증한다. 폴더나 모델을 열지 않는다.
use super::*;
use akra_domain::domain::akra_work::{
    WorkRepository,
    speech::{PartState, ProjectKey, SpeechPart},
};
use akra_domain::domain::project_context::{ListedProject, Project, ProjectPlace};
use akra_ports::application::port::inbound::akra_work_host_port::{
    AssignPart, SayRequest, StopRequest,
};
use akra_ports::application::port::outbound::akra_work_project_port::{
    AkraWorkProjectPort, RepositoryIssue,
};
use akra_ports::test_utils::project_context::FakeProjectContext;
use akra_services::application::service::akra_work::listen::many::{ManyContext, assign};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
struct Repos {
    reads: Mutex<Vec<String>>,
    changes: AtomicU64,
    unavailable: AtomicBool,
}

impl AkraWorkProjectPort for Repos {
    fn lock_changes(&self) -> u64 {
        self.changes.load(Ordering::Acquire)
    }
    fn resolve(
        &self,
        key: &ProjectKey,
        expected: Option<&WorkRepository>,
    ) -> Result<(String, WorkRepository), RepositoryIssue> {
        assert!(expected.is_none());
        self.reads.lock().unwrap().push(key.id.clone());
        if self.unavailable.load(Ordering::Acquire) {
            return Err(RepositoryIssue::LoginRequired);
        }
        Ok((
            format!("sample/{}", key.id),
            WorkRepository {
                id: format!("node-{}", key.id).into(),
                workspace: format!("/never-send/{}", key.id).into(),
                base_branch: "main".into(),
            },
        ))
    }
}

fn project(index: usize, name: &str, locked: bool) -> ListedProject {
    ListedProject {
        project: Project {
            id: format!("p{index}"),
            name: name.into(),
            aliases: vec![],
            places: vec![ProjectPlace::Folder {
                path: format!("/never-send/{index}"),
            }],
            locked,
            generation: 4,
        },
        talks: 1,
        repository_unclear: false,
    }
}

fn catalog() -> Arc<FakeProjectContext> {
    let port = Arc::new(FakeProjectContext::default());
    let mut state = port.state.lock().unwrap();
    state.status.enabled = true;
    state.listed.projects = vec![
        project(1, "파랑", false),
        project(2, "노랑", false),
        project(3, "잠금상점", true),
    ];
    drop(state);
    port
}

type Script = dyn Fn(&Value, usize) -> Value + Send + Sync;

struct Splitter {
    max_chars: std::sync::atomic::AtomicUsize,
    calls: Mutex<Vec<Value>>,
    script: Box<Script>,
}

impl Splitter {
    fn new(script: impl Fn(&Value, usize) -> Value + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            max_chars: Default::default(),
            calls: Mutex::default(),
            script: Box::new(script),
        })
    }
}

impl AkraWorkBotPort for Splitter {
    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        _: &AtomicBool,
        _: Duration,
    ) -> anyhow::Result<String> {
        let chars = request.data.chars().count() + request.instructions.chars().count();
        self.max_chars.fetch_max(chars, Ordering::Relaxed);
        assert!(chars <= 6000);
        assert!(!request.data.contains("never-send"));
        assert_eq!(request.output_schema["additionalProperties"], false);
        let input: Value = serde_json::from_str(request.data)?;
        let supplied = input.get("before").is_some();
        let turn = &request.output_schema["$defs"]["Turn"];
        assert_eq!(turn["properties"].get("continues").is_some(), supplied);
        assert_eq!(
            turn["required"]
                .as_array()
                .unwrap()
                .contains(&json!("continues")),
            supplied
        );
        assert_eq!(request.instructions.contains("continues"), supplied);
        let mut calls = self.calls.lock().unwrap();
        calls.push(input.clone());
        let response = (self.script)(&input, calls.len());
        anyhow::ensure!(!response.is_null(), "disconnected");
        Ok(response.to_string())
    }
}

fn turn(message: &Value, project: &str, action: &str) -> Value {
    json!({"number":message["number"],"text":message["text"],"occurrence":message["occurrence"],"action":action,
        "project":project,"workId":"","reply":"확인","answers":[],"cites":[],"appliesTo":[],"keep":""})
}

fn script(input: &Value, _: usize) -> Value {
    let turns: Vec<_> = input["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let s = m["text"].as_str().unwrap();
            if s.starts_with("둘 다") {
                let mut t = turn(m, "", "common");
                t["appliesTo"] = json!(["p1", "p2"]);
                return t;
            }
            if s.contains("잠금상점") {
                return turn(m, "p3", "plan");
            }
            if s.contains("노랑") {
                return turn(m, "p2", "plan");
            }
            if s.contains("파랑") {
                return turn(m, "p1", "plan");
            }
            turn(m, "", "ask")
        })
        .collect();
    json!({"turns":turns,"search":[]})
}

fn env<'a>(repos: &'a Repos, context: &'a FakeProjectContext) -> ManyContext<'a> {
    ManyContext {
        projects: repos,
        context,
        now: 123,
        budget: work().budget,
    }
}

fn hear(
    db: &Arc<SqliteAkraWorkStore>,
    bot: &Arc<Splitter>,
    env: &ManyContext<'_>,
) -> anyhow::Result<bool> {
    ListenService::new(db.clone(), bot.clone(), Arc::new(Bot::default())).hear_many(
        env,
        &AtomicBool::new(false),
        Duration::from_secs(1),
    )
}

fn pick(part: &SpeechPart, index: usize, previous: Option<&Work>) -> SayRequest {
    SayRequest {
        text: format!("고른 곳 {index}"),
        workspace: None,
        question_number: None,
        project_id: None,
        assignment: Some(AssignPart {
            part_id: part.id,
            version: part.version,
            project: ProjectKey {
                id: format!("p{index}"),
                generation: 4,
            },
            previous: previous.map(|w| StopRequest {
                work_id: w.id.clone(),
                revision: w.revision,
            }),
        }),
    }
}

#[test]
fn two_repositories_keep_only_their_own_clauses_and_the_shared_constraint() {
    setup(|db, _| {
        let (repos, context, bot) = (Repos::default(), catalog(), Splitter::new(script));
        let env = env(&repos, &context);
        say(
            &db,
            "파랑에 환불을 넣어 줘. 노랑은 달력을 고쳐 줘. 둘 다 합치지는 마.",
        );
        assert!(hear(&db, &bot, &env).unwrap());
        assert!(!hear(&db, &bot, &env).unwrap());
        let snapshot = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(&*repos.reads.lock().unwrap(), &["p1", "p2"]);
        assert_eq!(snapshot.works.len(), 2);
        for (i, text) in ["파랑에 환불을 넣어 줘.", "노랑은 달력을 고쳐 줘."]
            .iter()
            .enumerate()
        {
            let w = &snapshot.works[i];
            assert_eq!(w.goal, format!("{text}\n둘 다 합치지는 마."));
            assert_eq!(
                w.repository.as_ref().unwrap().id.0,
                format!("node-p{}", i + 1)
            );
            assert_eq!(w.id, snapshot.parts[i].id.work_id(1));
            assert_eq!(w.budget, env.budget);
            assert_eq!(w.stage, WorkStage::Deciding);
        }
        assert!(snapshot.attempts.is_empty());
        assert_eq!(snapshot.said.len(), 2);
        for name in ["파랑", "노랑"] {
            assert!(snapshot.said[1].text.contains(name));
        }
        assert_eq!(bot.calls.lock().unwrap().len(), 1);
    });
}

#[test]
fn unknown_or_repeated_names_and_wrong_model_choices_do_not_route_work() {
    for (text, edit) in [
        ("파랑에 버튼을 넣어 줘.", 0),
        ("파랑은 건드리지 마. 노랑에만 버튼을 넣어 줘.", 1),
        ("파랑에서 ‘지워 줘’라고 했어.", 2),
        ("파랑은 지우지 마.", 2),
        ("파랑에 버튼을 넣어 줘.", 3),
        ("파랑에 버튼을 넣어 줘.", 4),
        ("파랑에 버튼을 넣어 줘. 파랑에 버튼을 넣어 줘.", 5),
        (
            "파랑에 버튼을 넣어 줘. 노랑에 글을 써 줘. 둘 다 합치지는 마.",
            6,
        ),
    ] {
        setup(|db, _| {
            let (repos, ctx) = (Repos::default(), catalog());
            if edit == 4 {
                ctx.state
                    .lock()
                    .unwrap()
                    .listed
                    .projects
                    .push(project(4, "파랑", false));
            }
            let bot = Splitter::new(move |input, n| {
                let mut answer = script(input, n);
                match edit {
                    0 => answer["turns"][0]["text"] = json!("파랑에 다른 일을 해 줘."),
                    1 => {
                        answer["turns"].as_array_mut().unwrap().remove(0);
                    }
                    3 => answer["turns"][0]["project"] = json!("p2"),
                    5 => answer["turns"][1]["occurrence"] = json!(1),
                    6 => answer["turns"][2]["appliesTo"] = json!(["p1"]),
                    _ => {}
                }
                answer
            });
            say(&db, text);
            assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
            assert!(db.works().unwrap().is_empty(), "{text}");
            assert!(repos.reads.lock().unwrap().is_empty());
            let now = db.many().unwrap().snapshot(0).unwrap();
            assert!(now.parts.iter().any(|p| !p.state.finished()));
            if edit == 4 {
                assert_eq!(now.parts[0].candidates.len(), 2);
            }
        });
    }
}

#[test]
fn separate_locked_input_and_choose_one_unresolved_part_after_a_restart() {
    setup(|db, _| {
        let (repos, ctx, bot) = (Repos::default(), catalog(), Splitter::new(script));
        let env = env(&repos, &ctx);
        say(
            &db,
            "파랑에 환불을 넣어 줘. 버튼도 고쳐 줘. 잠금상점에 비공개 영수증을 넣어 줘.",
        );
        assert!(hear(&db, &bot, &env).unwrap());
        let calls = bot.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        for word in ["잠금상점", "비공개", "p3"] {
            assert!(!calls[0].to_string().contains(word));
        }
        for word in ["파랑", "노랑", "환불", "버튼"] {
            assert!(!calls[1].to_string().contains(word));
        }
        drop(calls);
        let before = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(
            before.parts.iter().map(|p| p.state).collect::<Vec<_>>(),
            [PartState::Assigned, PartState::Asking, PartState::Assigned]
        );
        assert!(!hear(&db, &bot, &env).unwrap());
        ctx.state
            .lock()
            .unwrap()
            .listed
            .projects
            .retain(|p| !p.project.locked);
        let button = pick(&before.parts[1], 2, None);
        let saved = assign(db.as_ref(), &env, &button).unwrap().0;
        assert_eq!(assign(db.as_ref(), &env, &button).unwrap().0, saved);
        assert!(!hear(&db, &bot, &env).unwrap());
        let after = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(after.works.len(), 3);
        assert_eq!(after.works[2].goal, "버튼도 고쳐 줘.");
        assert_eq!(after.parts[0], before.parts[0]);
        assert_eq!(after.parts[2], before.parts[2]);
        assert_eq!(after.parts[1].state, PartState::Assigned);
        assert_eq!(after.parts[1].version, 2);
        assert_eq!(bot.calls.lock().unwrap().len(), 2);
    })
}

#[test]
fn correction_checks_the_shown_revision_and_cannot_copy_a_late_result() {
    setup(|db, _| {
        let (repos, ctx, bot) = (Repos::default(), catalog(), Splitter::new(script));
        let env = env(&repos, &ctx);
        say(&db, "파랑에 배지 추가해 줘.");
        hear(&db, &bot, &env).unwrap();
        let store = db.many().unwrap();
        let before = store.snapshot(0).unwrap();
        let original = &before.works[0];
        let mut old = original.clone();
        let stale = pick(&before.parts[0], 2, Some(original));
        old.revision += 1;
        let mut chunk = work().chunks[0].clone();
        chunk.state = ChunkState::Merged;
        old.chunks.push(chunk.clone());
        db.save(&mut old, WorkChange::default()).unwrap();
        assert!(assign(db.as_ref(), &env, &stale).is_err());
        let current = pick(&before.parts[0], 2, Some(&old));
        repos.unavailable.store(true, Ordering::Release);
        assert!(assign(db.as_ref(), &env, &current).is_err());
        assert_eq!(db.works().unwrap(), [old.clone()]);
        repos.unavailable.store(false, Ordering::Release);
        let first = assign(db.as_ref(), &env, &current).unwrap().0;
        assert_eq!(first, assign(db.as_ref(), &env, &current).unwrap().0);
        assert!(assign(db.as_ref(), &env, &stale).is_err());
        let view = store.snapshot(0).unwrap();
        assert_eq!(view.works.len(), 2);
        assert_eq!(view.works[0].stage, WorkStage::Stopped);
        assert_eq!(view.works[0].chunks, [chunk]);
        assert_eq!(view.works[0].repository, original.repository);
        assert_eq!(view.works[1].id, "said-1-1-2");
        assert_eq!(view.works[1].project_id.as_ref().unwrap().id, "p2");
        assert!(view.works[1].chunks.is_empty());
        assert_ne!(view.works[1].repository, original.repository);
        assert!(db.save(&mut old, WorkChange::default()).is_err());
        assert_eq!(db.work("said-1-1-2").unwrap().unwrap(), view.works[1]);
        assert!(!hear(&db, &bot, &env).unwrap());
    });
}

#[test]
fn no_fifth_call_after_reopening_and_no_replay_when_lock_changes() {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let bot = Splitter::new(|_, _| Value::Null);
        say(&db, "파랑에 버튼을 넣어 줘.");
        let env = env(&repos, &ctx);
        for _ in 0..4 {
            assert!(hear(&db, &bot, &env).is_err());
        }
        assert!(hear(&db, &bot, &env).unwrap());
        assert!(!hear(&db, &bot, &env).unwrap());
        assert_eq!(bot.calls.lock().unwrap().len(), 4);
        assert_eq!(
            db.many().unwrap().snapshot(0).unwrap().parts[0].state,
            PartState::Unheard
        );
    });
    setup(|db, _| {
        let (repos, ctx) = (Arc::new(Repos::default()), catalog());
        let change = repos.clone();
        let bot = Splitter::new(move |input, n| {
            change.changes.fetch_add(1, Ordering::Release);
            script(input, n)
        });
        say(&db, "파랑에 버튼을 넣어 줘. 잠금상점에 메모를 넣어 줘.");
        let env = env(&repos, &ctx);
        assert!(hear(&db, &bot, &env).unwrap());
        assert!(!hear(&db, &bot, &env).unwrap());
        assert_eq!(bot.calls.lock().unwrap().len(), 1);
        assert!(db.works().unwrap().is_empty());
        assert!(db.many().unwrap().pending_pieces().unwrap().is_empty());
        assert!(repos.reads.lock().unwrap().is_empty());
    });
}

#[test]
fn a_second_search_and_two_locked_calls_share_a_ceiling_and_leave_the_rest_visible() {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        ctx.state
            .lock()
            .unwrap()
            .listed
            .projects
            .extend([project(4, "숨은서점", true), project(5, "작은문구", true)]);
        let bot = Splitter::new(|input, n| {
            let mut answer = script(input, n);
            if n == 1 {
                answer["search"] = json!(["지난 기록"]);
            }
            if n == 4 {
                assert!(!input.to_string().contains("잠금상점"));
                answer["turns"][0]["action"] = json!("plan");
                answer["turns"][0]["project"] = json!("p4");
            }
            answer
        });
        say(
            &db,
            "파랑에 버튼을 넣어 줘. 잠금상점에 환불을 넣어 줘. 숨은서점에 검색을 넣어 줘. 작은문구에 좌석을 넣어 줘.",
        );
        assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(bot.calls.lock().unwrap().len(), 4);
        assert_eq!(view.works.len(), 3);
        assert_eq!(view.parts[3].state, PartState::Unheard);
        assert!(view.said.last().unwrap().text.contains("아직 듣지 못함"));
        for call in bot.calls.lock().unwrap().iter() {
            assert!(!call.to_string().contains("작은문구"));
        }
    });
}

#[test]
fn candidate_recall_with_three_hundred_similar_project_names() {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        ctx.state.lock().unwrap().listed.projects = (1..=300)
            .map(|n| project(n, &format!("상점{n}"), false))
            .collect();
        let bot = Splitter::new(|input, _| {
            let turns: Vec<_> = input["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| turn(m, "", "talk"))
                .collect();
            json!({"turns":turns,"search":[]})
        });
        let mut samples = vec![];
        let mut seen = 0;
        let mut largest = 0;
        for group in 0..50 {
            let ids: Vec<_> = (1..=6)
                .map(|offset| (group * 6 + offset) * 113 % 300 + 1)
                .collect();
            let speech = ids
                .iter()
                .map(|n| format!("상점{n}에 소식을 넣어 줘."))
                .collect::<Vec<_>>()
                .join(" ");
            say(&db, &speech);
            let start = std::time::Instant::now();
            assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
            samples.push(start.elapsed().as_micros());
            let calls = bot.calls.lock().unwrap();
            let input = calls.last().unwrap();
            largest = largest.max(serde_json::to_string(input).unwrap().chars().count());
            let cards = input["projects"].as_array().unwrap();
            assert!(cards.len() <= 9);
            seen += ids
                .iter()
                .filter(|n| cards.iter().any(|c| c["id"] == format!("p{n}")))
                .count();
        }
        samples.sort_unstable();
        println!(
            "recall={seen}/300 groups=50 median_us={} p95_us={} max_data_chars={largest} max_chars={}",
            samples[24],
            samples[47],
            bot.max_chars.load(Ordering::Relaxed)
        );
        assert_eq!(seen, 300);
        assert!(repos.reads.lock().unwrap().is_empty());
    });
}

#[test]
fn choosing_a_question_or_an_existing_option_never_opens_a_repository() {
    setup(|db, _| {
        let (repos, ctx, bot) = (Repos::default(), catalog(), Splitter::new(script));
        let env = env(&repos, &ctx);
        say(&db, "진행 상황이 어떻게 됐어?");
        hear(&db, &bot, &env).unwrap();
        let store = db.many().unwrap();
        let part = store.snapshot(0).unwrap().parts.remove(0);
        assert_eq!(part.state, PartState::Asking);
        let button = pick(&part, 1, None);
        let mut source = FakeProjectContext::from_fixture()
            .state
            .into_inner()
            .unwrap()
            .found
            .pieces
            .remove(0);
        source.project_id = "p1".into();
        source.piece_id =
            akra_domain::domain::project_context::rules::mark_seen("date", "p1", ["p2"]);
        {
            let mut state = ctx.state.lock().unwrap();
            state.listed.projects[1].project.generation = 0;
            state.found.pieces.push(source);
        }
        let response = assign(db.as_ref(), &env, &button).unwrap();
        let snapshot = store.snapshot(0).unwrap();
        let reply = snapshot.said.last().unwrap();
        assert_eq!(reply.read_pieces.len(), 1);
        assert_eq!(
            snapshot.source_projects[&reply.number],
            [("p1", 4), ("p2", 0)]
                .into_iter()
                .map(|(id, generation)| ProjectKey {
                    id: id.to_owned(),
                    generation
                })
                .collect()
        );
        assert_eq!(assign(db.as_ref(), &env, &button).unwrap(), response);
        let mut option = db.said(0).unwrap().remove(0);
        option.work_id = Some("existing".into());
        option.text = "파랑에 기능을 추가해 줘.".into();
        db.say(&option).unwrap();
        assert!(hear(&db, &bot, &env).unwrap());
        assert!(!hear(&db, &bot, &env).unwrap());
        assert!(
            store
                .snapshot(0)
                .unwrap()
                .parts
                .iter()
                .all(|p| p.state == PartState::Answered)
        );
        assert!(db.works().unwrap().is_empty());
        assert!(repos.reads.lock().unwrap().is_empty());
        assert_eq!(bot.calls.lock().unwrap().len(), 1);
    });
}

#[test]
fn a_login_failure_does_not_consume_a_second_projects_turn() {
    setup(|db, _| {
        let (repos, ctx, bot) = (Repos::default(), catalog(), Splitter::new(script));
        let env = env(&repos, &ctx);
        repos.unavailable.store(true, Ordering::Release);
        say(&db, "파랑에 환불을 넣어 줘. 노랑에 달력을 넣어 줘.");
        assert!(hear(&db, &bot, &env).unwrap());
        let before = db.many().unwrap().snapshot(0).unwrap();
        assert!(before.works.is_empty());
        assert_eq!(before.parts.len(), 2);
        assert!(before.said[1].text.contains("로그인"));
        repos.unavailable.store(false, Ordering::Release);
        let mut stale = pick(&before.parts[0], 1, None);
        stale.assignment.as_mut().unwrap().project.generation = 5;
        assert!(assign(db.as_ref(), &env, &stale).is_err());
        assert!(assign(db.as_ref(), &env, &pick(&before.parts[0], 2, None)).is_err());
        assign(db.as_ref(), &env, &pick(&before.parts[1], 2, None)).unwrap();
        let after = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(after.parts[0], before.parts[0]);
        assert_eq!(after.works.len(), 1);
        assert_eq!(after.works[0].goal, "노랑에 달력을 넣어 줘.");
    });
}

#[test]
fn past_words_are_not_an_order_or_a_decision_in_another_project() {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let bot = Splitter::new(|input, n| {
            let mut answer = script(input, n);
            let first = &mut answer["turns"][0];
            first["action"] = json!("talk");
            first["keep"] = first["text"].clone();
            answer["turns"][1]["keep"] = json!("파랑은 하루로 정하자.");
            answer
        });
        say(&db, "파랑은 하루로 정하자. 노랑에 배지를 추가해 줘.");
        assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
        let pending = db.many().unwrap().pending_pieces().unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].request.piece.text, "파랑은 하루로 정하자.");
        assert_eq!(pending[0].request.piece.project_id, "p1");
        assert_eq!(pending[0].request.piece.source_ref, "1");
        assert_eq!(pending[0].request.piece.said_at, Some(1));
        assert_eq!(pending[0].request.piece.seen_at, 123);
        let tasks = db.works().unwrap();
        assert_eq!(tasks.len(), 1);
        assert!(!serde_json::to_string(&tasks).unwrap().contains("하루"));
        assert!(ctx.state.lock().unwrap().puts.is_empty());
    });
}

#[test]
fn a_decision_and_a_request_have_different_destinations_in_the_same_speech() {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let mut prior = work();
        prior.project_id = Some(ProjectKey {
            id: "p1".into(),
            generation: 4,
        });
        prior.stage = WorkStage::Deciding;
        prior.decisions.truncate(1);
        prior.chunks.clear();
        let d = &mut prior.decisions[0];
        d.by = akra_domain::domain::akra_work::DecidedBy::Person;
        d.answer = None;
        d.source = None;
        prior.questions = vec![akra_domain::domain::akra_work::Question {
            id: "q".into(),
            decision_id: Some(d.id.clone()),
            text: d.ask.clone(),
            options: vec![],
        }];
        db.save(&mut prior, WorkChange::default()).unwrap();
        let bot = Splitter::new(|input, n| {
            let mut answer = script(input, n);
            let first = &mut answer["turns"][0];
            first["action"] = json!("decide");
            first["workId"] = input["works"][0]["card"]["id"].clone();
            first["answers"] = json!([{"decisionId":"d-who","answer":"회원만"}]);
            answer
        });
        say(&db, "파랑은 회원만 쓰게 하자. 노랑에 달력을 추가해 줘.");
        assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(view.works.len(), 2);
        assert_eq!(
            view.works[0].decisions[0].answer.as_deref(),
            Some("파랑은 회원만 쓰게 하자.")
        );
        assert!(!view.works[1].goal.contains("회원"));
        assert!(view.works[0].questions.is_empty());
        assert_eq!(view.parts[0].state, PartState::Answered);
        assert_eq!(view.parts[1].state, PartState::Assigned);
    });
}

#[test]
fn never_assign_a_mixed_clause_or_a_skipped_request_and_do_not_drop_the_next_message() {
    for text in ["파랑과 노랑의 환불을 고쳐 줘.", "파랑의 버튼을 넣어 줘."] {
        setup(|db, _| {
            let (repos, ctx) = (Repos::default(), catalog());
            let bot = Splitter::new(|input, n| {
                let mut answer = script(input, n);
                if input["messages"][0]["number"] == 1 {
                    answer["turns"][0]["action"] = json!("skip");
                }
                answer
            });
            say(&db, text);
            say(&db, "노랑의 검색을 고쳐 줘.");
            assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
            let view = db.many().unwrap().snapshot(0).unwrap();
            assert_eq!(view.parts[0].state, PartState::Unheard);
            assert_eq!(view.works.len(), 1);
            assert_eq!(view.works[0].goal, "노랑의 검색을 고쳐 줘.");
        });
    }
}

#[test]
fn a_long_message_is_preserved_without_stealing_the_next_turn() {
    setup(|db, _| {
        let (repos, ctx, bot) = (Repos::default(), catalog(), Splitter::new(script));
        let env = env(&repos, &ctx);
        let too_long = "파랑은 고치고 ".repeat(1000);
        say(&db, "노랑의 검색을 고쳐 줘.");
        say(&db, &too_long);
        say(&db, "파랑도 검색을 고쳐 줘.");
        for _ in 0..3 {
            assert!(hear(&db, &bot, &env).unwrap());
        }
        assert!(!hear(&db, &bot, &env).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(view.parts[1].state, PartState::Unheard);
        assert_eq!(view.parts[1].text, too_long);
        assert_eq!(bot.calls.lock().unwrap().len(), 2);
        assert_eq!(view.works.len(), 2);
    });
}

#[test]
fn a_reference_to_a_locked_project_is_not_given_to_the_next_open_project() {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let bot = Splitter::new(|input, n| {
            let mut answer = script(input, n);
            if input["messages"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("거기")
            {
                assert_eq!(input["projects"].as_array().unwrap().len(), 1);
                assert_eq!(input["messages"][0]["previous"], "p3");
                answer["turns"][0]["action"] = json!("plan");
                answer["turns"][0]["project"] = json!("p3");
                answer["search"] = json!(["한 번 더"]);
            } else {
                assert!(!input.to_string().contains("영수증"));
            }
            answer
        });
        let env = env(&repos, &ctx);
        say(&db, "잠금상점에 검색을 넣어 줘.");
        assert!(hear(&db, &bot, &env).unwrap());
        say(&db, "거기에 영수증도 넣어 줘. 파랑은 검색을 고쳐 줘.");
        assert!(hear(&db, &bot, &env).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(view.works.len(), 3);
        assert_eq!(view.works[1].project, "sample/p3");
        assert_eq!(bot.calls.lock().unwrap().len(), 3);
    });
}

#[test]
fn inherited_and_forgotten_sources_are_not_evidence_even_if_search_returns_them() {
    use akra_domain::domain::project_context::{TalkExcerpt, TalkProvider, rules::mark_seen};
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let mut piece = FakeProjectContext::from_fixture()
            .state
            .into_inner()
            .unwrap()
            .found
            .pieces
            .remove(0);
        let mut state = ctx.state.lock().unwrap();
        piece.project_id = "p1".into();
        // p2는 잊은 뒤 등록한 4세대다. 옛 글의 짧은 표지만으로는 당시의 p2와 같다고 할 수 없다.
        for denied in ["p3", "forgotten", "p2"] {
            piece.piece_id = mark_seen("derived", "p1", [denied]);
            piece.text = "잠금에서 옮겨 적은 내용".into();
            state.found.pieces.push(piece.clone());
        }
        state.found.excerpts.push(TalkExcerpt {
            project_id: "p1".into(),
            provider: TalkProvider::Codex,
            source_id: "source-only".into(),
            item_id: "item".into(),
            text: "한 장만 허용".into(),
            source_version: Some("v1".into()),
            seen_at: 100,
            said_at: Some(50),
        });
        drop(state);
        let bot = Splitter::new(|input, _| {
            assert!(!input.to_string().contains("잠금에서"));
            assert!(!input.to_string().contains("source-only"));
            assert_eq!(input["records"].as_array().unwrap().len(), 1);
            let mut t = turn(&input["messages"][0], "p1", "reply");
            t["cites"] = json!([input["records"][0]["id"]]);
            t["reply"] = json!("한 장만 허용합니다.");
            json!({"turns":[t],"search":[]})
        });
        say(&db, "파랑의 제한은 뭐였지?");
        assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        assert!(view.works.is_empty());
        assert_eq!(view.said[1].read_pieces.len(), 1);
        let source = &view.said[1].read_pieces[0];
        assert_eq!(source.source_ref, "codex:source-only:item");
        assert_eq!(source.said_at, Some(50));
        assert_eq!(source.source_version.as_deref(), Some("v1"));
    });
}

#[test]
fn an_unknown_name_cannot_be_silently_replaced_with_the_open_folder() {
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        ctx.state.lock().unwrap().listed.projects[0].project.places = vec![ProjectPlace::Folder {
            path: "/work/sample-booking".into(),
        }];
        let bot = Splitter::new(|input, _| {
            let turns: Vec<_> = input["messages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    assert_eq!(m["current"], "p1");
                    turn(m, "p1", "plan")
                })
                .collect();
            json!({"turns":turns,"search":[]})
        });
        say(&db, "새로온상점에 달력을 추가해 줘.");
        say(&db, "여기 검색을 고쳐 줘.");
        assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(view.parts[0].state, PartState::Asking);
        assert_eq!(view.works.len(), 1);
        assert_eq!(view.works[0].goal, "여기 검색을 고쳐 줘.");
    });
}

#[test]
fn a_separate_restriction_must_not_disappear_behind_skip_or_ask() {
    for (text, action) in [
        ("파랑에 검색을 넣어 줘. 배포하지 마.", "skip"),
        ("파랑에 버튼을 넣어 줘. 승인을 받은 뒤에만.", "ask"),
        ("승인 후에만. 파랑의 배지를 고쳐 줘.", "talk"),
        ("파랑에 검색을 넣어 줘. 파랑은 건드리지 마.", "skip"),
        ("파랑에 버튼을 넣어 주면 안 돼.", "plan"),
    ] {
        setup(|db, _| {
            let (repos, ctx) = (Repos::default(), catalog());
            let bot = Splitter::new(move |input, n| {
                let mut answer = script(input, n);
                let index = usize::from(!text.starts_with("승인") && text.contains(". "));
                answer["turns"][index]["action"] = json!(action);
                answer
            });
            say(&db, text);
            assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
            let view = db.many().unwrap().snapshot(0).unwrap();
            assert!(
                view.parts.iter().all(|p| p.state == PartState::Unheard),
                "{text}"
            );
            assert!(view.works.is_empty(), "{text}");
            assert!(repos.reads.lock().unwrap().is_empty());
        });
    }
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let bot = Splitter::new(|input, n| {
            let mut answer = script(input, n);
            answer["turns"][0]["action"] = json!("skip");
            answer
        });
        say(&db, "파랑은 건드리지 마. 노랑에만 환불을 넣어 줘.");
        assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
        assert_eq!(&*repos.reads.lock().unwrap(), &["p2"]);
    });
}

#[test]
fn the_previous_project_belongs_to_each_clause_even_in_a_single_batch() {
    for one_speech in [false, true] {
        for chosen in ["p1", "p2"] {
            setup(|db, _| {
                let (repos, ctx) = (Repos::default(), catalog());
                let bot = Splitter::new(move |input, n| {
                    let mut answer = script(input, n);
                    if n > 1 {
                        assert_eq!(input["messages"][1]["previous"], "p2");
                        answer["turns"][1]["action"] = json!("plan");
                        answer["turns"][1]["project"] = json!(chosen);
                    }
                    answer
                });
                let env = env(&repos, &ctx);
                say(&db, "파랑에 달력을 넣어 줘.");
                assert!(hear(&db, &bot, &env).unwrap());
                if one_speech {
                    say(&db, "노랑에 달력을 추가해 줘. 거기에 검색도 추가해 줘.");
                } else {
                    say(&db, "노랑에 달력을 추가해 줘.");
                    say(&db, "거기에 검색도 추가해 줘.");
                }
                assert!(hear(&db, &bot, &env).unwrap());
                let view = db.many().unwrap().snapshot(0).unwrap();
                if chosen == "p1" {
                    assert_eq!(view.works.len(), 2);
                    assert_eq!(view.parts[2].state, PartState::Asking);
                    assert_eq!(view.parts[2].candidates.len(), 1);
                    assert_eq!(view.parts[2].candidates[0].project.id, "p2");
                } else {
                    assert_eq!(view.works.len(), 3);
                    assert_eq!(view.works[2].project, "sample/p2");
                    assert_eq!(view.works[2].goal, "거기에 검색도 추가해 줘.");
                }
            });
        }
    }
}

#[test]
fn delayed_answers_for_two_questions_update_one_work_in_one_revision() {
    use akra_domain::domain::akra_work::{DecidedBy, Question};
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let mut prior = work();
        prior.project_id = Some(ProjectKey {
            id: "p1".into(),
            generation: 4,
        });
        prior.stage = WorkStage::Deciding;
        prior.chunks.clear();
        prior.questions.clear();
        let first = prior.decisions[0].clone();
        prior.decisions = vec![first.clone(), first];
        for (i, d) in prior.decisions.iter_mut().enumerate() {
            d.id = format!("d{i}");
            d.ask = ["사용 대상", "기본 색"][i].into();
            d.by = DecidedBy::Person;
            d.answer = None;
            d.source = None;
            d.locked = false;
            prior.questions.push(Question {
                id: format!("q{i}"),
                decision_id: Some(d.id.clone()),
                text: d.ask.clone(),
                options: vec![],
            });
        }
        db.save(&mut prior, WorkChange::default()).unwrap();
        let bot = Splitter::new(|input, n| {
            let mut answer = script(input, n);
            for i in 0..2 {
                let t = &mut answer["turns"][i];
                t["action"] = json!("decide");
                t["workId"] = input["works"][0]["card"]["id"].clone();
                t["answers"] =
                    json!([{"decisionId":format!("d{i}"),"answer":(["회원만","초록색"][i])}]);
            }
            answer
        });
        say(&db, "파랑은 회원만 쓰게 하자. 파랑은 초록색으로 하자.");
        assert!(hear(&db, &bot, &env(&repos, &ctx)).unwrap());
        let view = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(view.works.len(), 1);
        assert_eq!(view.works[0].revision, prior.revision + 1);
        assert!(view.works[0].questions.is_empty());
        assert!(view.parts.iter().all(|p| p.state == PartState::Answered));
        for (d, p) in view.works[0].decisions.iter().zip(&view.parts) {
            assert_eq!(d.answer.as_ref(), Some(&p.text));
        }
    });
}

#[test]
fn reopening_the_sqlite_file_keeps_the_first_assignment_and_the_unresolved_part() {
    let home = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("reopen-listen-{:x}", rand::random::<u64>()));
    let open = || Arc::new(SqliteAkraWorkStore::open(&home).unwrap());
    let (repos, ctx, bot) = (Repos::default(), catalog(), Splitter::new(script));
    let env = env(&repos, &ctx);
    let db = open();
    say(
        &db,
        "파랑에 환불을 넣어 줘. 검색을 추가해 줘. 잠금상점에 버튼을 넣어 줘.",
    );
    assert!(hear(&db, &bot, &env).unwrap());
    let before = db.many().unwrap().snapshot(0).unwrap();
    drop(db);
    ctx.state
        .lock()
        .unwrap()
        .listed
        .projects
        .retain(|p| !p.project.locked);
    let db = open();
    let selection = pick(&before.parts[1], 2, None);
    let saved = assign(db.as_ref(), &env, &selection).unwrap().0;
    drop(db);
    let db = open();
    assert_eq!(assign(db.as_ref(), &env, &selection).unwrap().0, saved);
    assert!(!hear(&db, &bot, &env).unwrap());
    let view = db.many().unwrap().snapshot(0).unwrap();
    assert_eq!(view.works.len(), 3);
    assert_eq!(view.parts[0], before.parts[0]);
    assert_eq!(view.parts[2], before.parts[2]);
    assert_eq!(bot.calls.lock().unwrap().len(), 2);
    drop(db);
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn another_windows_answer_during_listening_rolls_back_the_whole_batch() {
    use akra_domain::domain::akra_work::{DecidedBy, Question};
    setup(|db, _| {
        let (repos, ctx) = (Repos::default(), catalog());
        let mut prior = work();
        prior.project_id = Some(ProjectKey {
            id: "p1".into(),
            generation: 4,
        });
        prior.stage = WorkStage::Deciding;
        prior.decisions.truncate(1);
        prior.chunks.clear();
        let d = &mut prior.decisions[0];
        d.by = DecidedBy::Person;
        d.answer = None;
        d.source = None;
        prior.questions = vec![Question {
            id: "q".into(),
            decision_id: Some(d.id.clone()),
            text: d.ask.clone(),
            options: vec![],
        }];
        db.save(&mut prior, WorkChange::default()).unwrap();
        let other = db.clone();
        let bot = Splitter::new(move |input, n| {
            let mut newer = prior.clone();
            newer.revision += 1;
            newer.decisions[0].answer = Some("방문객".into());
            newer.questions.clear();
            other.save(&mut newer, WorkChange::default()).unwrap();
            say(&other, "노랑에 새 메모를 추가해 줘.");
            let mut answer = script(input, n);
            let first = &mut answer["turns"][0];
            first["action"] = json!("decide");
            first["workId"] = input["works"][0]["card"]["id"].clone();
            first["answers"] = json!([{"decisionId":"d-who","answer":"회원만"}]);
            first["keep"] = first["text"].clone();
            answer
        });
        say(&db, "파랑은 회원만 쓰게 하자. 노랑에 달력을 추가해 줘.");
        assert!(hear(&db, &bot, &env(&repos, &ctx)).is_err());
        let view = db.many().unwrap().snapshot(0).unwrap();
        assert_eq!(view.works.len(), 1);
        assert_eq!(view.works[0].decisions[0].answer.as_deref(), Some("방문객"));
        assert!(view.parts.iter().all(|p| p.state == PartState::Unheard));
        assert_eq!(view.said.len(), 2);
        assert!(db.many().unwrap().pending_pieces().unwrap().is_empty());
    });
}

#[path = "many/correction.rs"]
mod correction;
#[path = "many/follow_up.rs"]
mod follow_up;
