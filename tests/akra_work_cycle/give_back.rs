//! 끝난 일의 결정과 사실이 프로젝트의 기록이 되는 데까지이다 (#4588). 장부는 진짜이고 맥락, dot, 봇은 가짜이다.
use super::unclean::planner;
use super::*;
use akra_domain::domain::akra_work::Speaker;
use akra_domain::domain::project_context::{Lend, PieceAuthor, PieceKind, PieceStatus, SourceKind};
use akra_ports::test_utils::project_context::FakeContextState;
use akra_services::application::service::akra_work::give_back::GiveBackService;

const DAY: i64 = 24 * 60 * MINUTE;

fn decision(id: &str, by: DecidedBy, answer: &str, source: &str, revision: u64) -> Decision {
    Decision {
        id: id.into(),
        ask: format!("{id} 의 물음"),
        research_ask: None,
        borrowed: None,
        answer: Some(answer.into()),
        by,
        source: Some(source.into()),
        check: None,
        revision,
        locked: false,
    }
}

fn borrowed(mut decision: Decision) -> Decision {
    decision.borrowed = Some(PieceRef {
        piece_id: "piece-1".into(),
        project_id: "p-other".into(),
    });
    decision
}

/// `borrowed` 의 프로젝트가 목록에 있다.
fn list_other(context: &FakeProjectContext, locked: bool) {
    let mut state = context.state.lock().unwrap();
    let mut other = state.listed.projects[0].clone();
    (other.project.id, other.project.places) = ("p-other".into(), Vec::new());
    other.project.locked = locked;
    state.listed.projects.push(other);
}

/// 조각마다 종류, 물음, 글, 출처, 정한 쪽이다.
type Row = (PieceKind, Option<String>, String, SourceKind, String, bool);

impl World {
    /// 맥락이 켜져 있고 이 일의 폴더가 잠기지 않은 프로젝트이다. 결정 하나와 dot 의 사실 하나가 있다.
    pub(super) fn giving() -> (Self, Arc<FakeProjectContext>) {
        Self::giving_from(Self::one())
    }

    fn giving_from(mut world: Self) -> (Self, Arc<FakeProjectContext>) {
        world.edit(|work| {
            work.decisions = vec![decision(
                "d-who",
                DecidedBy::Research,
                "취소한 사람도 쓴다",
                "src/write.rs, src/rule.rs",
                1,
            )];
        });
        *world.bot.facts.lock().unwrap() =
            json!([{"text": "취소해도 포인트는 남는다", "source": "src/point.rs:12"}]);
        let (context, _) = world.context(true);
        {
            let mut state = context.state.lock().unwrap();
            state.listed.projects[0].project.locked = false;
            state.listed.pieces.clear();
            state.found = FindResponse::default();
        }
        (world, context)
    }

    /// dot 이 PR 을 올리고, 답장하고, 합쳐져서 일이 끝난다.
    pub(super) fn finish(&self) {
        self.run();
        self.dot_says(
            "dot-1",
            "취소해도 포인트는 남는다 (src/point.rs:12)",
            Some("msg-1"),
        );
        self.dot_done("c-1", 40);
        for _ in 0..20 {
            if self.work().stage == WorkStage::Done {
                return;
            }
            self.step();
        }
        panic!("not finished: {:?}", self.work().stage);
    }

    fn give_later(&self, context: &dyn ProjectContextPort, days: i64) {
        let service = GiveBackService {
            ledger: &*self.ledger,
            context,
            now: self.clock.load(SeqCst) + days * DAY,
        };
        service.give(&service.waiting().unwrap()).unwrap();
    }

    /// 기다리는 일인지 보지 않고 이 일을 바로 넘긴다. 두 곳에서 함께 돌려받을 때와 같다.
    fn give_now(&self, context: &dyn ProjectContextPort) {
        let service = GiveBackService {
            ledger: &*self.ledger,
            context,
            now: self.clock.load(SeqCst),
        };
        service.give(&["w-1".to_owned()]).unwrap();
    }

    fn waits(&self) -> bool {
        let context = FakeProjectContext::default();
        let service = GiveBackService {
            ledger: &*self.ledger,
            context: &context,
            now: 0,
        };
        !service.waiting().unwrap().is_empty()
    }

    pub(super) fn extractions(&self) -> usize {
        self.bot.extracted.lock().unwrap().len()
    }

    fn says(&self, who: Speaker, text: &str, work_id: Option<&str>, answers: &[u64]) -> u64 {
        let said = Said {
            read_pieces: Vec::new(),
            project_candidates: Vec::new(),
            project_id: None,
            question_number: None,
            number: 0,
            who,
            text: text.into(),
            at: NOW + 7,
            work_id: work_id.map(str::to_owned),
            workspace: None,
            answers: answers.to_vec(),
        };
        self.ledger.say(&said).unwrap()
    }
}

fn rows(context: &FakeProjectContext) -> Vec<Row> {
    let state = context.state.lock().unwrap();
    // 있던 조각을 덮으라고 하지 않는다. 사람이 정한 것도 그대로이다.
    assert!(state.puts.iter().all(|it| it.covers.is_none()));
    let pieces = state.puts.iter().map(|it| it.piece.clone());
    let rows = pieces.map(|it| {
        assert_eq!(it.project_id, "p-example");
        let person = match it.author {
            PieceAuthor::Person {} => true,
            PieceAuthor::Bot { work_id } => {
                assert_eq!(work_id, "w-1");
                false
            }
            PieceAuthor::Akra {} => panic!("nobody decided this"),
        };
        (
            it.kind,
            it.ask,
            it.text,
            it.source_kind,
            it.source_ref,
            person,
        )
    });
    rows.collect()
}

fn texts(context: &FakeProjectContext) -> Vec<String> {
    rows(context).into_iter().map(|it| it.2).collect()
}

fn who_row() -> Row {
    (
        PieceKind::Decision,
        Some("d-who 의 물음".into()),
        "취소한 사람도 쓴다".into(),
        SourceKind::File,
        "origin/dev:src/write.rs".into(),
        false,
    )
}

fn point_row() -> Row {
    (
        PieceKind::Fact,
        None,
        "취소해도 포인트는 남는다".into(),
        SourceKind::File,
        format!("{}:src/point.rs:12", merge_sha(40)),
        false,
    )
}

#[test]
fn a_finished_work_gives_back_its_decisions_and_the_facts_of_its_dot_once() {
    let (world, context) = World::giving();
    world.finish();
    assert_eq!(rows(&context), [who_row(), point_row()]);
    assert_eq!(world.extractions(), 1);
    assert!(!world.waits());
    // 다시 켜져도, 사람이 지운 뒤에도 다시 넣지 않는다.
    context.state.lock().unwrap().listed.pieces.clear();
    world.give_later(&*context, 0);
    world.give_now(&*context);
    world.run();
    assert_eq!(rows(&context).len(), 2);
    assert_eq!(world.extractions(), 1);
}

/// 사람의 답은 그 말의 번호를 출처로 갖는다.
#[test]
fn what_a_person_decided_names_the_words_that_decided_it() {
    let (world, context) = World::giving();
    list_other(&context, false);
    // 일을 시킨 말은 답이 아니다.
    let goal = world.says(Speaker::Me, "후기를 만들자. 사진도 받자", None, &[]);
    world.says(Speaker::Akra, "시작합니다", Some("w-1"), &[goal]);
    let plan = Attempt {
        id: format!("plan-{goal}"),
        role: Role::Plan,
        state: AttemptState::Passed,
        ..blank_attempt()
    };
    let mut work = world.work();
    let change = WorkChange {
        attempts: &[plan],
        ..WorkChange::default()
    };
    world.ledger.db.save(&mut work, change).unwrap();
    let photo = world.says(Speaker::Me, "응, 그건 빼자", None, &[]);
    world.says(Speaker::Akra, "사진은 받지 않습니다", Some("w-1"), &[photo]);
    // 단추로 고른 말은 일을 바로 가리킨다. 두 물음의 답이 같다.
    let first = world.says(Speaker::Me, "네", Some("w-1"), &[]);
    let second = world.says(Speaker::Me, "네", Some("w-1"), &[]);
    // 듣는 봇은 단추의 말에도 답한다. 결정은 단추가 이미 바꾸었다.
    world.says(Speaker::Akra, "첫 답을 확인했습니다", Some("w-1"), &[first]);
    world.says(
        Speaker::Akra,
        "둘째 답도 확인했습니다",
        Some("w-1"),
        &[second],
    );
    world.edit(|work| {
        work.decisions.extend([
            decision(
                "d-photo",
                DecidedBy::Person,
                "사진을 받지 않는다",
                "방금 하신 말",
                3,
            ),
            decision("d-mail", DecidedBy::Person, "네", "방금 하신 말", 4),
            // 빌린 답을 고친 것이다. 빌린 프로젝트는 잠기지 않았다.
            borrowed(decision(
                "d-push",
                DecidedBy::Person,
                "네",
                "방금 하신 말",
                5,
            )),
        ]);
    });
    world.finish();
    let person: Vec<_> = rows(&context).into_iter().filter(|it| it.5).collect();
    let said = |number: u64| (SourceKind::Said, number.to_string());
    let sources: Vec<_> = person.iter().map(|it| (it.3, it.4.clone())).collect();
    assert_eq!(sources, [said(photo), said(first), said(second)]);
    assert_eq!(person[0].2, "사진을 받지 않는다");
    let state = context.state.lock().unwrap();
    assert!(
        state
            .puts
            .iter()
            .filter(|it| it.piece.source_kind == SourceKind::Said)
            .all(|it| it.piece.seen_at == NOW + 7 && it.piece.said_at == Some(NOW + 7))
    );
    // 파일과 커밋은 사람이 말한 것이 아니다.
    let mut others = state.puts.iter();
    assert!(
        others.all(|it| it.piece.source_kind == SourceKind::Said || it.piece.said_at.is_none())
    );
}

/// 다른 프로젝트를 본 봇의 글은 그 프로젝트의 표시와 함께 돌려준다 (#4682). 잠그거나 잊으면 함께 가려진다. 사람이 자기 말로 정한 것은
/// 표시 없이 남는다: 물음 대신 일을 시킨 말을, 답 대신 사람의 말을 적는다. 그 말만으로 뜻을 모르면 봇의 글을 표시와 함께 적는다.
#[test]
fn the_text_of_a_bot_that_saw_another_project_is_given_back_with_its_mark() {
    use DecidedBy::{Person, Research};
    let two_days = Some("이틀 전에 알려 줘");
    for (speech, button, answer, by, own) in [
        (
            "이틀 전에 알려 줘",
            false,
            "예약 이틀 전에 알린다",
            Person,
            two_days,
        ),
        ("이틀 전", false, "이틀 전", Person, Some("이틀 전")),
        ("응, 그걸로", false, "이틀 전", Person, None),
        ("키캡처럼 이틀쯤", false, "사흘 전", Person, None),
        ("그렇게 해주세요", false, "그렇게 해주세요", Person, None),
        ("네, 맞습니다", false, "네, 맞습니다", Person, None),
        ("OK", false, "OK", Person, None),
        // 단추로 고른 말은 그 봇이 쓴 보기이다.
        ("이틀 전", true, "이틀 전", Person, None),
        ("이틀 전", false, "이틀 전", Research, None),
    ] {
        // 물음을 쓴 봇이 보았거나, 답을 적은 듣는 봇만 보았다.
        for (asked, locked) in [
            (true, Some(false)),
            (true, Some(true)),
            (true, None),
            (false, Some(false)),
        ] {
            let (world, context) = World::giving();
            if let Some(locked) = locked {
                list_other(&context, locked);
            }
            let first = world.says(Speaker::Me, "첫 화면", None, &[]);
            world.says(Speaker::Akra, "적었습니다", Some("w-1"), &[first]);
            let second = world.says(Speaker::Me, speech, button.then_some("w-1"), &[]);
            if !button {
                world.says(Speaker::Akra, "적었습니다", Some("w-1"), &[second]);
            }
            let dirty = if asked { "plan-90" } else { "plan-0" };
            let dirty = format!("{dirty}/decision/1");
            world.edit(|work| {
                work.goal = "할인 알림을\n넣어 줘".into();
                work.stage = WorkStage::Done;
                work.revision = 3;
                work.decisions = vec![
                    decision("plan-0/decision/0", Person, "첫 화면", "방금 하신 말", 2),
                    decision(&dirty, by, answer, "src/a.rs", 3),
                ];
            });
            let mut work = world.work();
            let other = PieceRef {
                piece_id: "piece-1".into(),
                project_id: "p-other".into(),
            };
            let mut heard = planner(&work, "heard/3", Some(&other));
            heard.role = Role::Read;
            heard.findings.push(Finding {
                id: format!("heard/3/wrote/{dirty}"),
                text: String::new(),
                source: dirty.clone(),
            });
            let clean = planner(&work, "plan-0", None);
            let seen = if asked {
                planner(&work, "plan-90", Some(&other))
            } else {
                heard
            };
            let change = WorkChange {
                attempts: &[clean, seen],
                ..WorkChange::default()
            };
            world.ledger.db.save(&mut work, change).unwrap();
            world.give_now(&*context);
            let state = context.state.lock().unwrap();
            let pieces = state.listed.pieces.iter().map(|it| &it.piece);
            let pieces: Vec<_> = pieces
                .map(|it| (it.id.as_str(), it.ask.as_deref().unwrap(), it.text.as_str()))
                .collect();
            let name = format!("{speech} {button} {by:?} {asked} {locked:?}");
            let kept = "w-1/given/plan-0/decision/0";
            let kept = (kept, "plan-0/decision/0 의 물음", "첫 화면");
            assert_eq!(pieces[0], kept, "{name}");
            let goal = format!("일 \"할인 알림을 넣어 줘\" 의 답 (말 {second})");
            let ask = format!("{dirty} 의 물음");
            let id = format!("w-1/given/{dirty}");
            let marked = format!("{id}/saw/p-other");
            let given = match own {
                Some(own) if asked => vec![(id.as_str(), goal.as_str(), own)],
                Some(own) => vec![(&*id, &*ask, own)],
                // 잊은 프로젝트를 본 글은 다시 보일 때가 없다.
                None if locked.is_none() => vec![],
                None => vec![(&*marked, &*ask, answer)],
            };
            assert_eq!(pieces[1..], given, "{name}");
        }
    }
}

/// dot 은 할 일의 글을 되풀이할 수 있다. 그 일의 봇이 본 프로젝트를 사실에도 적는다. 앞에서 뽑아 두고 이제 돌려주는 사실도 같다
/// (#4690).
#[test]
fn a_fact_is_marked_with_every_project_that_the_bots_of_the_work_saw() {
    let seen = |project: &str, id: &str| PieceRef {
        piece_id: id.into(),
        project_id: project.into(),
    };
    for (piece, mark) in [
        (None, ""),
        (Some(seen("p-example", "piece-1")), ""),
        (Some(seen("p-other", "piece-1")), "/saw/p-other"),
        // 이 프로젝트의 조각이지만 쓴 봇이 다른 프로젝트를 보았다.
        (
            Some(seen("p-example", "piece-1/saw/p-other")),
            "/saw/p-other",
        ),
    ] {
        let (world, context) = World::giving();
        list_other(&context, false);
        world.edit(|work| work.stage = WorkStage::Done);
        let mut work = world.work();
        let read = Attempt {
            id: "w-1/read".into(),
            state: AttemptState::Passed,
            revision: work.revision,
            findings: vec![Finding {
                id: "w-1/read/fact/0".into(),
                text: "취소해도 포인트는 남는다".into(),
                source: "https://github.com/example/sample/pull/7".into(),
            }],
            ..blank_attempt()
        };
        let change = WorkChange {
            attempts: &[planner(&work, "plan-90", piece.as_ref()), read],
            ..WorkChange::default()
        };
        world.ledger.db.save(&mut work, change).unwrap();
        world.give_now(&*context);
        let state = context.state.lock().unwrap();
        let mut pieces = state.listed.pieces.iter().map(|it| &it.piece);
        let fact = pieces.find(|it| it.kind == PieceKind::Fact).unwrap();
        let id = format!("w-1/given/w-1/read/fact/0{mark}");
        assert_eq!(fact.id, id, "{piece:?}");
    }
}

/// 말과 답의 수가 다르면 글이 그대로 있는 말만 출처이다. 틀린 말을 가리키지 않는다.
#[test]
fn an_answer_whose_words_are_not_known_is_left_out() {
    let (world, context) = World::giving();
    let wide = world.says(Speaker::Me, "가격은 1천 원으로 하고 사진은 빼자", None, &[]);
    world.says(Speaker::Akra, "적었습니다", Some("w-1"), &[wide]);
    let more = world.says(Speaker::Me, "이어서 하기", Some("w-1"), &[]);
    let other = world.says(Speaker::Me, "1천 원 말고 다른 일", None, &[]);
    // 같은 단추를 두 번 눌렀다. 뒤의 것이 어느 물음의 답인지 모른다.
    for _ in 0..2 {
        world.says(Speaker::Me, "주말에도 연다", Some("w-1"), &[]);
    }
    // 답의 글이 짧으면 다른 말에도 우연히 들어 있다.
    let later = world.says(Speaker::Me, "공개는 나중에 정하자", None, &[]);
    world.says(Speaker::Akra, "알겠습니다", Some("w-1"), &[later]);
    assert!(wide < more && more < other);
    world.edit(|work| {
        work.decisions.extend([
            decision("d-price", DecidedBy::Person, "1천 원", "방금 하신 말", 3),
            decision(
                "d-open",
                DecidedBy::Person,
                "주말에도 연다",
                "방금 하신 말",
                4,
            ),
            decision("d-show", DecidedBy::Person, "공개", "방금 하신 말", 5),
            decision(
                "d-photo",
                DecidedBy::Person,
                "사진을 받지 않는다",
                "방금 하신 말",
                3,
            ),
        ]);
    });
    world.finish();
    let person: Vec<_> = rows(&context).into_iter().filter(|it| it.5).collect();
    let person: Vec<_> = person.into_iter().map(|it| (it.2, it.4)).collect();
    assert_eq!(person, [("1천 원".into(), wide.to_string())]);
}

/// 빌린 답, 잠긴 답, 그 글을 옮긴 답, 봇에게 맡긴 답은 이 일에서 정한 것이 아니다.
#[test]
fn borrowed_locked_and_delegated_answers_are_not_new_records() {
    let (world, context) = World::giving();
    let said = world.says(Speaker::Me, "만드는 봇이 정한다", None, &[]);
    world.says(Speaker::Akra, "맡겼습니다", Some("w-1"), &[said]);
    // 빌린 답의 프로젝트는 열려 있다. 그래서 dot 의 말은 읽는다.
    list_other(&context, false);
    let secret = "잠긴 메모에서 온 여덟 글자 넘는 글";
    world.edit(|work| {
        let past = |id| decision(id, DecidedBy::Past, "키캡에서 정한 답", "키캡 후기", 1);
        let mut locked = decision("d-lock", DecidedBy::Past, secret, "잠긴 메모", 1);
        locked.locked = true;
        // 글이 너무 짧아 섞였는지 알 수 없는 잠긴 답이다.
        let mut short = decision("d-short", DecidedBy::Research, "넷", "a.rs", 1);
        (short.ask, short.locked) = ("몇?".into(), true);
        work.decisions.extend([
            borrowed(past("d-past")),
            past("d-old"),
            borrowed(decision(
                "d-lent",
                DecidedBy::Research,
                "빌린 답",
                "src/a.rs",
                1,
            )),
            locked,
            short,
            decision(
                "d-copy",
                DecidedBy::Research,
                &format!("{secret} 그대로"),
                "src/a.rs",
                1,
            ),
            decision(
                "d-free",
                DecidedBy::Person,
                "기존 설정과 권한, 예산 한도를 지키며 만드는 봇이 정합니다.",
                "방금 하신 말",
                3,
            ),
        ]);
    });
    world.finish();
    assert_eq!(rows(&context), [who_row(), point_row()]);
}

/// 잠긴 답의 글을 dot 이 되풀이했다.
#[test]
fn a_fact_that_quotes_a_locked_answer_is_left_out() {
    let (world, context) = World::giving();
    world.edit(|work| {
        let secret = "취소해도 포인트는 남는다";
        let mut locked = decision("d-lock", DecidedBy::Past, secret, "잠긴 메모", 1);
        locked.locked = true;
        work.decisions.push(locked);
    });
    world.finish();
    assert_eq!((world.extractions(), rows(&context)), (1, vec![who_row()]));
}

/// 만든 봇이 빌려 간 글을 답장에 다시 적었다. 이 프로젝트의 기록으로 늘어나지 않는다.
#[test]
fn a_lent_piece_that_the_dot_repeats_is_not_a_new_fact() {
    let (world, context) = World::giving();
    world.run();
    let builder = world.builder("c-1").id;
    context.state.lock().unwrap().lends = vec![Lend {
        work_id: "w-1".into(),
        attempt_id: builder,
        piece: ReadPiece {
            kind: PieceKind::Fact,
            status: PieceStatus::Current,
            piece_id: "piece-lent".into(),
            project_id: "p-other".into(),
            ask: None,
            text: "취소해도 포인트는 남는다".into(),
            source_kind: SourceKind::Said,
            source_ref: "1".into(),
            source_version: None,
            seen_at: NOW,
            said_at: None,
        },
        at: NOW,
    }];
    world.finish();
    assert_eq!(rows(&context), [who_row()]);
}

/// 허락은 그 보내기 한 번의 것이다. 허락한 잠긴 글을 본 dot 의 말에서는 뽑지 않는다.
#[test]
fn the_words_of_a_dot_that_saw_locked_material_are_never_read() {
    for granted in [Some(vec!["p-locked".to_owned()]), None] {
        let (world, context) = World::giving();
        if granted.is_none() {
            // 자료를 붙여 보냈지만 허락의 표시가 없는 옛 장부이다.
            let mut fixture = FakeProjectContext::from_fixture();
            let fixture = fixture.state.get_mut().unwrap();
            let mut state = context.state.lock().unwrap();
            let mut piece = fixture.listed.pieces.remove(0);
            piece.piece.project_id = "p-locked".into();
            // 보낼 때는 열려 있었고 아래에서 잠근다.
            let mut project = state.listed.projects[0].clone();
            (project.project.id, project.project.places) = ("p-locked".into(), Vec::new());
            state.listed.projects.push(project);
            state.found.pieces = vec![ReadPiece::from(&piece.piece)];
            state.listed.pieces.push(piece);
        }
        world.run();
        let mut builder = world.builder("c-1");
        builder.granted_projects = granted.clone();
        let change = WorkChange {
            attempts: &[builder],
            ..WorkChange::default()
        };
        world.ledger.db.save(&mut world.work(), change).unwrap();
        for listed in &mut context.state.lock().unwrap().listed.projects {
            listed.project.locked |= listed.project.id == "p-locked";
        }
        context.state.lock().unwrap().lends = vec![Lend {
            work_id: "w-1".into(),
            attempt_id: world.builder("c-1").id,
            piece: ReadPiece {
                kind: PieceKind::Fact,
                status: PieceStatus::Current,
                piece_id: "piece-locked".into(),
                project_id: "p-locked".into(),
                ask: None,
                text: "허락해서 보낸 잠긴 글이다".into(),
                source_kind: SourceKind::Said,
                source_ref: "1".into(),
                source_version: None,
                seen_at: NOW,
                said_at: None,
            },
            at: NOW,
        }];
        world.finish();
        assert_eq!(world.extractions(), 0, "{granted:?}");
        assert_eq!(rows(&context), [who_row()], "{granted:?}");
    }
}

/// 보낼 때는 열려 있었다. 그 뒤에 잠그거나 잊은 프로젝트의 글이 dot 의 말에 섞여 있을 수 있다.
#[test]
fn the_words_of_a_dot_are_not_read_after_its_material_is_locked_or_forgotten() {
    type Change = fn(&mut FakeContextState);
    let open: Change = |_| {};
    let lock: Change = |state| state.listed.projects[1].project.locked = true;
    let forget: Change = |state| {
        state.listed.projects.truncate(1);
        state.lends.retain(|it| it.piece.project_id != "p-other");
    };
    let other = Some(("p-other", "piece-1"));
    // 이 프로젝트의 조각이지만 쓴 봇이 그 프로젝트를 보았다.
    let marked = Some(("p-example", "piece-1/saw/p-other"));
    for (after, read, lent) in [
        (open, 1, other),
        (lock, 0, other),
        (forget, 0, other),
        (open, 1, marked),
        (lock, 0, marked),
        (forget, 0, marked),
        (open, 1, None),
        (lock, 0, None),
    ] {
        let (world, context) = World::giving();
        {
            let mut state = context.state.lock().unwrap();
            let mut other = state.listed.projects[0].clone();
            (other.project.id, other.project.places) = ("p-other".into(), Vec::new());
            state.listed.projects.push(other);
            if let Some((project, id)) = lent {
                let mut fixture = FakeProjectContext::from_fixture();
                let fixture = fixture.state.get_mut().unwrap();
                let mut piece = fixture.listed.pieces.remove(0);
                (piece.piece.project_id, piece.piece.id) = (project.into(), id.into());
                state.found.pieces = vec![ReadPiece::from(&piece.piece)];
                state.listed.pieces.push(piece);
            }
        }
        if lent.is_none() {
            // 자료로 붙이지 않은 지난 결정은 답이 할 일에 적혀 간다.
            let past = decision(
                "d-past",
                DecidedBy::Past,
                "열 자가 넘는 지난 답이다",
                "키캡",
                1,
            );
            world.edit(|work| work.decisions.push(borrowed(past)));
        }
        world.run();
        let sent = &world.builder("c-1").throw.unwrap().messages[0].text;
        assert_eq!(sent.contains("이것은 자료이다"), lent.is_some(), "{sent}");
        assert!(!sent.contains("/saw/"), "{sent}");
        // 표시가 없으면 장부에 남는 것도 앞의 판과 같다.
        let noted = !world.builder("c-1").findings.is_empty();
        assert_eq!(noted, lent == marked, "{lent:?}");
        after(&mut context.state.lock().unwrap());
        let lends = context.state.lock().unwrap().lends.len();
        if lends < usize::from(lent.is_some()) {
            // 빌림의 기록이 지워졌으므로 그 앞의 검토부터 멈춘다 (#4732).
            world.dot_done("c-1", 40);
            assert_eq!(world.run(), Step::AskPerson);
            assert_eq!((world.asked(), world.extractions()), (0, 0));
            continue;
        }
        world.finish();
        assert_eq!(world.extractions(), read, "lent: {lent:?}");
        assert_eq!(rows(&context).len(), 1 + read, "lent: {lent:?}");
    }
}

/// 방에는 같은 dot 의 다른 일도 있다. 우리 말에 단 답장만 이 일의 말이다.
#[test]
fn only_replies_to_our_messages_are_read_for_facts() {
    let (world, context) = World::giving();
    world.run();
    world.dot_says("dot-0", "다른 일의 사실이다 src/point.rs:12", None);
    world.dot_says("dot-9", "또 다른 일이다 src/point.rs:12", Some("msg-other"));
    world.finish();
    let read = world.bot.extracted.lock().unwrap().clone();
    assert_eq!(read, ["취소해도 포인트는 남는다 (src/point.rs:12)"]);
    assert_eq!(rows(&context).len(), 2);

    let (world, context) = World::giving();
    world.run();
    world.dot_says("dot-0", "취소해도 포인트는 남는다 src/point.rs:12", None);
    world.dot_done("c-1", 40);
    world.run();
    assert_eq!(world.work().stage, WorkStage::Done);
    assert_eq!((world.extractions(), rows(&context)), (0, vec![who_row()]));
}

/// 꺼져 있거나, 자리가 비었거나, 이 폴더의 프로젝트가 없거나, 예산이 끝났으면 봇을 더 부르지 않는다.
#[test]
fn nothing_more_is_called_when_off_unknown_or_out_of_budget() {
    let calls = |world: &World| {
        let mut calls = world.calls().to_vec();
        calls.push(world.extractions());
        calls
    };
    let mut plain = World::giving().0;
    plain.connected = None;
    plain.finish();
    let before = (calls(&plain), plain.said(), plain.attempts().len());
    assert_eq!(plain.extractions(), 0);

    let (off, context) = World::giving();
    context.state.lock().unwrap().status.enabled = false;
    off.finish();
    assert_eq!((calls(&off), off.said(), off.attempts().len()), before);
    assert!(texts(&context).is_empty() && off.waits());
    // 나중에 켜면 채운다. 봇은 부르지 않는다.
    context.state.lock().unwrap().status.enabled = true;
    off.give_later(&*context, 0);
    assert_eq!((rows(&context), off.extractions()), (vec![who_row()], 0));
    assert!(!off.waits());

    let (unknown, context) = World::giving();
    context.state.lock().unwrap().listed.projects[0]
        .project
        .places
        .clear();
    unknown.finish();
    assert_eq!(
        (calls(&unknown), unknown.attempts().len()),
        (before.0, before.2)
    );
    assert!(texts(&context).is_empty() && unknown.waits());

    let (spent, context) = World::giving();
    spent.run();
    spent.dot_done("c-1", 40);
    while spent.work().stage != WorkStage::Checking {
        spent.step();
    }
    spent.step();
    spent.dot_says("dot-1", "포인트는 남는다 src/point.rs:12", Some("msg-1"));
    spent.edit(|work| work.budget.sends_left = 0);
    spent.run();
    assert_eq!(spent.work().stage, WorkStage::Done);
    assert_eq!((spent.extractions(), rows(&context)), (0, vec![who_row()]));
}

/// 뽑지 못해도 일은 끝난다. 다시 부르지 않는다.
#[test]
fn a_failed_reading_still_finishes_the_work_and_is_not_repeated() {
    let (world, context) = World::giving();
    *world.bot.facts.lock().unwrap() = Value::Null;
    world.finish();
    assert_eq!((world.extractions(), rows(&context)), (1, vec![who_row()]));
    assert!(!world.waits());
}

#[test]
fn a_stopped_work_gives_nothing_back() {
    let (world, context) = World::giving();
    world.run();
    world.edit(|work| work.stage = WorkStage::Stopped);
    world.run();
    world.give_later(&*context, 0);
    world.give_now(&*context);
    assert!(texts(&context).is_empty() && !world.waits());
}

/// 빼기로 한 조각을 만든 dot 의 말도 버린 것이다.
#[test]
fn the_words_about_a_dropped_chunk_are_not_read() {
    let (world, context) =
        World::giving_from(World::new(vec![chunk("c-1", &[]), chunk("c-2", &[])]));
    world.run();
    let sent = |chunk: &str| {
        let throw = world.builder(chunk).throw.unwrap();
        throw.messages[0].sent.clone().unwrap().message_id
    };
    let (kept, dropped) = (sent("c-1"), sent("c-2"));
    world.dot_says("dot-2", "버린 말이다 src/point.rs:12", Some(&dropped));
    world.dot_says(
        "dot-1",
        "취소해도 포인트는 남는다 src/point.rs:12",
        Some(&kept),
    );
    world.edit(|work| work.chunks[1].state = ChunkState::Dropped);
    world.dot_done("c-1", 40);
    world.run();
    assert_eq!(world.work().stage, WorkStage::Done);
    let read = world.bot.extracted.lock().unwrap().clone();
    assert_eq!(read, ["취소해도 포인트는 남는다 src/point.rs:12"]);
    assert_eq!(rows(&context).len(), 2);
}

/// 넘긴 시도의 말은 버린 것이다. 합친 것은 Codex 가 만들었다.
#[test]
fn the_words_of_an_attempt_that_was_replaced_are_not_read() {
    let (world, context) = World::giving();
    world.run();
    world.dot_says(
        "dot-1",
        "취소해도 포인트는 남는다 src/point.rs:12",
        Some("msg-1"),
    );
    world.sees_nothing("c-1", ReceiptResult::NoPull, 3);
    world.run();
    assert_eq!(world.jobs().len(), 1);
    world.codex_done("c-1", 41);
    world.run();
    assert_eq!(world.work().stage, WorkStage::Done);
    assert_eq!((world.extractions(), rows(&context)), (0, vec![who_row()]));
}

/// 넣는 것마다 답을 정한다. 나머지는 가짜에 맡긴다.
struct Refusing {
    fake: Arc<FakeProjectContext>,
    why: Mutex<Option<fn() -> ProjectContextError>>,
    /// 있으면 이 종류만 거절한다.
    only: Mutex<Option<PieceKind>>,
}

impl Refusing {
    fn new(fake: &Arc<FakeProjectContext>, why: fn() -> ProjectContextError) -> Arc<Self> {
        Arc::new(Self {
            fake: fake.clone(),
            why: Mutex::new(Some(why)),
            only: Mutex::default(),
        })
    }

    fn facts(fake: &Arc<FakeProjectContext>, why: fn() -> ProjectContextError) -> Arc<Self> {
        Arc::new(Self {
            fake: fake.clone(),
            why: Mutex::new(Some(why)),
            only: Mutex::new(Some(PieceKind::Fact)),
        })
    }
}

impl ProjectContextPort for Refusing {
    fn put_piece(&self, request: PutPieceRequest) -> ContextResult<Piece> {
        match *self.why.lock().unwrap() {
            Some(why)
                if self
                    .only
                    .lock()
                    .unwrap()
                    .is_none_or(|it| it == request.piece.kind) =>
            {
                Err(why())
            }
            _ => self.fake.put_piece(request),
        }
    }
    fn known(&self) -> ContextResult<Vec<Project>> {
        self.fake.known()
    }
    fn status(&self) -> ContextResult<ContextStatus> {
        self.fake.status()
    }
    fn list(&self) -> ContextResult<ListResponse> {
        self.fake.list()
    }
    fn lends(&self, attempt_ids: &[String]) -> ContextResult<LendResponse> {
        self.fake.lends(attempt_ids)
    }
    fn configure(&self, _: ConfigureRequest) -> ContextResult<ContextStatus> {
        unreachable!()
    }
    fn set_reading(&self, _: bool) -> ContextResult<ContextStatus> {
        unreachable!()
    }
    fn find(&self, request: FindRequest) -> ContextResult<FindResponse> {
        self.fake.find(request)
    }
    fn find_more(&self, request: FindRequest) -> ContextResult<FindResponse> {
        self.fake.find_more(request)
    }
    fn lend(&self, request: LendRequest) -> ContextResult<LendResponse> {
        self.fake.lend(request)
    }
    fn edit_piece(&self, _: EditPieceRequest) -> ContextResult<Piece> {
        unreachable!()
    }
    fn pin_piece(&self, _: PinPieceRequest) -> ContextResult<Piece> {
        unreachable!()
    }
    fn delete_piece(&self, _: DeletePieceRequest) -> ContextResult<Empty> {
        unreachable!()
    }
    fn lock(&self, _: LockRequest) -> ContextResult<Project> {
        unreachable!()
    }
    fn forget(&self, _: ForgetRequest) -> ContextResult<ForgottenProject> {
        unreachable!()
    }
    fn clear_index(&self, _: ClearIndexRequest) -> ContextResult<ContextStatus> {
        unreachable!()
    }
}

/// 적지 못한 것은 다음에 채운다. 다시 해도 같은 것은 다시 하지 않는다. 열리지 않는 출처는 이레를 기다린다.
#[test]
fn what_could_not_be_recorded_is_filled_in_later_and_the_work_stays_done() {
    type Why = fn() -> ProjectContextError;
    let storage: Why = || ProjectContextError::Storage("offline".into());
    let stale: Why = || ProjectContextError::Stale;
    let missing: Why = || ProjectContextError::Refused("source_missing".into());
    let edited: Why = || ProjectContextError::Refused("piece_id_in_use".into());
    for (why, waits) in [
        (storage, true),
        (stale, true),
        (missing, true),
        (edited, false),
    ] {
        let (mut world, context) = World::giving();
        let refusing = Refusing::new(&context, why);
        world.connect(refusing.clone());
        world.finish();
        assert_eq!(world.waits(), waits, "{}", why());
        assert!(texts(&context).is_empty());
        world.give_later(&*refusing, 1);
        assert_eq!(world.waits(), waits, "{}", why());
        *refusing.why.lock().unwrap() = None;
        world.give_later(&*refusing, 1);
        let filled = if waits { 2 } else { 0 };
        assert_eq!((texts(&context).len(), world.waits()), (filled, false));
        assert_eq!(world.extractions(), 1);
    }
    let (mut world, context) = World::giving();
    let refusing = Refusing::new(&context, missing);
    world.connect(refusing.clone());
    world.finish();
    world.give_later(&*refusing, 8);
    assert!(texts(&context).is_empty() && !world.waits());
}

/// 하나는 들어가고 하나는 기다린다. 그 사이에 사람이 지운 것은 돌아오지 않고, 기다리던 것만 들어간다.
#[test]
fn a_deleted_piece_stays_deleted_while_the_rest_of_the_work_waits() {
    type Why = fn() -> ProjectContextError;
    let storage: Why = || ProjectContextError::Storage("offline".into());
    let missing: Why = || ProjectContextError::Refused("source_missing".into());
    for why in [storage, missing] {
        let (mut world, context) = World::giving();
        let refusing = Refusing::facts(&context, why);
        world.connect(refusing.clone());
        world.finish();
        assert_eq!((rows(&context), world.waits()), (vec![who_row()], true));
        context.state.lock().unwrap().listed.pieces.clear();
        world.give_later(&*refusing, 1);
        assert_eq!((rows(&context), world.waits()), (vec![who_row()], true));
        *refusing.why.lock().unwrap() = None;
        world.give_later(&*refusing, 2);
        let both = vec![who_row(), point_row()];
        assert_eq!((rows(&context), world.waits()), (both, false));
    }
    // 이레는 일이 끝난 때부터 센다. 그 사이에 다시 해 본 것이 때를 미루지 않는다.
    let (mut world, context) = World::giving();
    let refusing = Refusing::new(&context, missing);
    world.connect(refusing.clone());
    world.finish();
    *refusing.only.lock().unwrap() = Some(PieceKind::Fact);
    for (days, waits) in [(5, true), (8, false)] {
        world.give_later(&*refusing, days);
        assert_eq!((rows(&context), world.waits()), (vec![who_row()], waits));
    }
}

/// 어디에서 꺼져도 봇은 한 번만 부르고, 조각은 하나씩이고, 빠진 것은 다음에 채운다.
#[test]
fn a_restart_anywhere_gives_everything_back_exactly_once() {
    let play = |at: Option<(usize, bool)>| {
        let (world, context) = World::giving();
        world.run();
        world.dot_says(
            "dot-1",
            "취소해도 포인트는 남는다 (src/point.rs:12)",
            Some("msg-1"),
        );
        world.dot_done("c-1", 40);
        while world.work().stage != WorkStage::Checking {
            world.step();
        }
        world.step();
        let begin = world.crash.seen.load(SeqCst);
        *world.crash.at.lock().unwrap() = at.map(|(point, after)| (begin + point, after));
        for _ in 0..8 {
            let _ = catch_unwind(AssertUnwindSafe(|| world.step_of("w-1", false)));
        }
        let points = world.crash.seen.load(SeqCst) - begin;
        // 다시 켜진 맥락이 남은 것을 본다.
        world.give_later(&*context, 0);
        (world, context, points)
    };
    let (_, context, points) = play(None);
    assert_eq!(rows(&context), [who_row(), point_row()]);
    assert!(points >= 5, "{points}");
    for point in 0..points {
        for after in [false, true] {
            let (world, context, _) = play(Some((point, after)));
            let place = format!("crash {point}, after: {after}");
            assert_eq!(world.work().stage, WorkStage::Done, "{place}");
            assert!(world.extractions() <= 1, "{place}");
            let rows = rows(&context);
            assert_eq!(rows[0], who_row(), "{place}");
            assert!(rows.len() == 1 || rows[1..] == [point_row()], "{place}");
            assert!(!world.waits(), "{place}");
        }
    }
}

fn blank_attempt() -> Attempt {
    Attempt {
        id: String::new(),
        work_id: "w-1".into(),
        chunk_id: None,
        role: Role::Read,
        engine: Engine::Codex,
        model: None,
        revision: 1,
        started_at: NOW,
        state: AttemptState::Sending,
        throw: None,
        candidates: Vec::new(),
        granted_projects: None,
        model_failure: None,
        linked: None,
        findings: Vec::new(),
        observation: None,
    }
}
