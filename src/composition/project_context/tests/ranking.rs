//! 맞는 기록이 관계없는 기록에 밀리는지 잰다 (#4566). 이름, 물음, 대화는 모두 지어냈다. 장부와 색인은 진짜이고 모델을
//! 부르지 않는다.
use super::*;
use crate::domain::project_context::{
    IndexedTalk, Piece, TalkCheckpoint, TalkExcerpt, TalkSpeaker,
};

/// 마지막 것은 잠겨 있다.
const PROJECTS: [&str; 4] = ["키캡 가게", "체험 예약", "묶음 발송", "비밀 상점"];
const LOCKED: usize = 3;

/// 프로젝트, 정하기 전의 물음, 정한 답이다. 답에는 물음의 낱말이 없을 수 있다.
const DECIDED: [(usize, &str, &str); 14] = [
    (
        0,
        "각인 방식은 어떻게 할까?",
        "각인은 염료 승화로 합니다. 레이저는 표면이 녹아 번졌습니다.",
    ),
    (
        1,
        "환불 규정은 어떻게 할까?",
        "체험 사흘 전까지 전액 환불로 정했습니다.",
    ),
    (
        0,
        "재질은 무엇이 좋을까?",
        "재질은 PBT 로 정했습니다. ABS 는 쉽게 번들거립니다.",
    ),
    (
        0,
        "얼마부터 무료로 보낼까?",
        "오만 원부터 배송비를 받지 않기로 했습니다.",
    ),
    (
        1,
        "한 번에 몇 명까지 받을까?",
        "정원은 여덟 명입니다. 그보다 많으면 선생님이 둘 필요합니다.",
    ),
    (
        1,
        "날짜를 바꾸는 것은 언제까지 받을까?",
        "예약은 하루 전까지 바꿀 수 있게 합니다.",
    ),
    (
        0,
        "로그인은 어떤 방법으로 할까?",
        "비밀번호 없이 이메일 링크로 들어오게 합니다.",
    ),
    (
        0,
        "결제가 두 번 되는 것은 어떻게 막을까?",
        "주문 번호를 멱등 키로 써서 같은 결제를 한 번만 처리합니다.",
    ),
    (
        1,
        "알림은 무엇으로 보낼까?",
        "예약 확인은 문자로 보내고, 광고는 보내지 않습니다.",
    ),
    (
        1,
        "노쇼는 어떻게 처리할까?",
        "연락 없이 오지 않으면 보증금을 돌려주지 않습니다.",
    ),
    (
        0,
        "사진은 어떤 크기로 올릴까?",
        "상품 사진은 가로 1200 픽셀 WebP 로 올립니다.",
    ),
    (
        0,
        "재고가 떨어지면 어떻게 보일까?",
        "품절이면 단추를 끄고 다시 들어올 때 알림을 받게 합니다.",
    ),
    (
        1,
        "쿠폰은 여러 장 쓰게 할까?",
        "쿠폰은 한 번에 한 장만 쓰고 적립금과 함께 쓸 수 없습니다.",
    ),
    (
        1,
        "SlotGuard 는 왜 넣었지?",
        "SlotGuard 는 같은 시간의 예약이 겹치는 것을 막습니다.",
    ),
];

/// 물음과 그 답의 자리이다. 조사가 붙은 것, 다르게 말한 것, 프로젝트 이름이 있는 것과 없는 것이 있다. 자리가 없으면 답이
/// 없는 물음이다.
const QUESTIONS: [(&str, Option<usize>); 21] = [
    ("각인 방식은 어떻게 하기로 했지?", Some(0)),
    ("키캡 가게 각인은 뭘로 하기로 했어?", Some(0)),
    ("글자 새기는 거, 각인을 어떤 걸로 정했더라?", Some(0)),
    ("체험 환불은 언제까지 되지?", Some(1)),
    ("환불을 어떻게 해 주기로 했는지 알려 줘", Some(1)),
    ("재질이 뭐였지?", Some(2)),
    ("배송비를 안 받는 금액이 얼마였지?", Some(3)),
    ("정원은 몇 명으로 하기로 했지?", Some(4)),
    ("체험 예약에서 정원이 몇 명이었는지 알려 줘", Some(4)),
    ("예약을 언제까지 바꿀 수 있게 하기로 했지?", Some(5)),
    ("로그인할 때 비밀번호는 어떻게 하기로 했지?", Some(6)),
    ("중복 결제는 어떻게 막기로 했지?", Some(7)),
    ("예약 확인을 어떻게 보내기로 했지?", Some(8)),
    ("안 오는 사람 보증금은 어떻게 하기로 했지?", Some(9)),
    ("상품 사진 크기는 어떻게 하기로 했어?", Some(10)),
    ("품절된 상품은 화면에 어떻게 보이기로 했지?", Some(11)),
    (
        "쿠폰이랑 적립금을 같이 쓰는 건 어떻게 하기로 했지?",
        Some(12),
    ),
    ("SlotGuard가 뭐 하는 거였지?", Some(13)),
    ("구독 요금은 어떻게 하기로 했지?", None),
    ("해외 지점은 언제 열기로 했지?", None),
    ("키캡 가게 임대료는 얼마로 정했지?", None),
];
/// 답이 있는 물음의 수이다.
const ANSWERED: usize = 18;

const THINGS: [&str; 30] = [
    "상자",
    "테이프",
    "송장",
    "지게차",
    "선반",
    "라벨",
    "완충재",
    "저울",
    "카트",
    "창고문",
    "조명",
    "바닥",
    "사다리",
    "장갑",
    "바코드",
    "스캐너",
    "프린터",
    "토너",
    "의자",
    "책상",
    "달력",
    "화이트보드",
    "정수기",
    "냉장고",
    "커튼",
    "열쇠",
    "게시판",
    "우산",
    "화분",
    "시계",
];
const PARTS: [&str; 10] = [
    "위치", "색", "순서", "개수", "이름", "두께", "높이", "담당", "점검", "교체",
];

/// 관계없는 대화 하나이다. 물음의 말투는 찾는 물음과 같다. 다섯 가운데 셋은 다른 프로젝트의 것이다.
fn unrelated(talk: usize) -> (usize, Vec<String>) {
    let lines = (0..4).flat_map(|turn| {
        let line = talk * 4 + turn;
        let about = format!(
            "{} {}",
            THINGS[(talk * 7 + turn * 3) % 30],
            PARTS[(talk * 3 + turn) % 10]
        );
        let question = match (line * 5 + talk) % 6 {
            0 => format!("{about}은 어떻게 하기로 했지?"),
            1 => format!("{about}은 어떻게 할까?"),
            2 => format!("{about}은 언제까지 정하기로 했지?"),
            3 => format!("{about}을 어떤 방식으로 하기로 했는지 알려 줘"),
            4 => format!("{about}은 뭘로 정했지?"),
            _ => format!("{about}이 뭐였지?"),
        };
        let answer = match (line * 3 + talk) % 5 {
            0 => format!("{about}은 지난번처럼 두기로 했습니다."),
            1 => format!("{about}은 {line}번으로 정했습니다. 바꿀 때는 표에 먼저 적습니다."),
            2 => format!("{about}은 다음 주까지 정합니다. 그때까지는 지금 것을 씁니다."),
            3 => format!("{line}번 {about}은 그대로 둡니다. 다른 것은 정하지 않았습니다."),
            _ => format!("어떻게 할지 확인하고 {about}을 다시 적겠습니다."),
        };
        [question, answer]
    });
    ([2, 2, 2, 0, 1][talk % 5], lines.collect())
}

/// 답이 든 긴 대화 하나와, 말투가 다른 대화들이다. 흔한 말이 답과 같은 대화에만 있다.
fn one_long_talk(others: usize) -> Vec<(usize, Vec<String>)> {
    let (project, question, answer) = DECIDED[0];
    let mut long = vec![question.to_owned(), answer.to_owned()];
    long.extend((1..=30).flat_map(|at| {
        [
            format!("포장 상자 {at}번은 어떻게 할까?"),
            format!("포장 상자 {at}번은 그대로 둡니다."),
        ]
    }));
    let others = (1..=others).map(|talk| {
        let lines = (1..=10).flat_map(|at| {
            [
                format!("{talk}호 상자의 {at}째 물건은 어디에 둘까?"),
                format!("{talk}호 상자의 {at}째 물건은 창고 왼쪽 칸에 둡니다. ").repeat(8),
            ]
        });
        (2, lines.collect())
    });
    std::iter::once((project, long)).chain(others).collect()
}

fn decided() -> Vec<(usize, Vec<String>)> {
    let talks = DECIDED.iter();
    talks
        .map(|(project, ask, answer)| (*project, vec![ask.to_string(), answer.to_string()]))
        .collect()
}

struct Records {
    service: ProjectContextService,
    _home: Home,
}

impl Records {
    fn new(talks: &[(usize, Vec<String>)], pieces: &[(usize, String, String)]) -> Self {
        let name = format!("akra-ranking-{:032x}", rand::random::<u128>());
        let home = Home(crate::test_utils::platform_safe_temp_dir().join(name));
        let store = SqliteProjectContextStore::new(&home.0);
        let projects = PROJECTS.map(|name| Project {
            id: name.into(),
            name: name.into(),
            aliases: vec![],
            places: vec![],
            locked: false,
            generation: 0,
        });
        store.add_projects(&projects).unwrap();
        let locked = [PROJECTS[LOCKED].to_owned()];
        let status = store.configure(true, &locked, false).unwrap();
        for (at, (project, ask, text)) in pieces.iter().enumerate() {
            let source = talk_item(&format!("kept-{at}"), 0);
            let project = &projects[*project];
            let kept = piece(project, SourceKind::Talk, &source, text).piece;
            let kept = Piece {
                ask: Some(ask.clone()),
                ..kept
            };
            store.save_piece(&kept, None, 0).unwrap();
        }
        let index = SqliteTalkIndex::open(&home.0).unwrap();
        for (at, (project, lines)) in talks.iter().enumerate() {
            let source_id = format!("talk-{at}");
            let lines: Vec<_> = lines
                .iter()
                .enumerate()
                .map(|(line, text)| IndexedTalk {
                    project_id: PROJECTS[*project].into(),
                    generation: 0,
                    provider: TalkProvider::Codex,
                    source_id: source_id.clone(),
                    item_id: item(line),
                    speaker: [TalkSpeaker::User, TalkSpeaker::Agent][line % 2],
                    text: text.clone(),
                    source_version: None,
                    seen_at: 0,
                    said_at: None,
                })
                .collect();
            let read = TalkCheckpoint {
                project_id: PROJECTS[*project].into(),
                generation: 0,
                provider: TalkProvider::Codex,
                source_id,
                cursor: None,
                complete: true,
            };
            index.put(&lines, &read).unwrap();
        }
        let inputs = ContextInputs {
            now_ms: Box::new(|| 0),
            source: Box::new(|_, _, _| Ok(None)),
            source_ids: Box::new(|_| Ok(vec![])),
            reading: Box::new(|_| Ok(ReadProgress::default())),
            meaning: Box::new(|_| Ok(None)),
            list_projects: Box::new(|_| Ok(vec![])),
        };
        Self {
            service: ProjectContextService::new(Arc::new(store), Arc::new(index), status, inputs),
            _home: home,
        }
    }

    /// 답이 준 기록의 조각과 토막 스무 개 안에 없는 물음이다.
    fn missed(&self) -> Vec<&'static str> {
        let questions = QUESTIONS.iter();
        let missed = questions.filter(|(question, at)| {
            let Some(at) = at else { return false };
            let found = self.service.find(find(question)).unwrap();
            let answer = DECIDED[*at].2;
            !found.excerpts.iter().any(|it| it.text == answer)
                && !found.pieces.iter().any(|it| it.text == answer)
        });
        missed.map(|(question, _)| *question).collect()
    }
}

#[test]
fn the_answer_stays_in_the_records_whatever_else_was_talked_about() {
    let mut lost = Vec::new();
    for others in [0, 10, 30, 100, 500] {
        let mut talks = decided();
        talks.extend((0..others).map(unrelated));
        let missed = Records::new(&talks, &[]).missed();
        println!(
            "{others} unrelated talks: {}/{ANSWERED}",
            ANSWERED - missed.len()
        );
        lost.extend(missed.into_iter().map(|question| (others, question)));
    }
    for others in [0, 30, 100] {
        let records = Records::new(&one_long_talk(others), &[]);
        let question = QUESTIONS[0].0;
        let found = records.service.find(find(question)).unwrap().excerpts;
        let place = found.iter().position(|it| it.text == DECIDED[0].2);
        println!("one long talk and {others} others: place {place:?}");
        if place.is_none() {
            lost.push((others, question));
        }
    }
    assert_eq!(lost, []);
}

/// 정한 것의 물음에는 "어떻게" 가 흔하다. 그 말만 같은 조각이 대화의 답을 막지 않는다.
#[test]
fn a_kept_piece_about_something_else_does_not_hide_the_answer() {
    let kept: Vec<_> = (0..12)
        .map(|at| {
            let about = format!("{} {}", THINGS[at], PARTS[at % 10]);
            let ask = format!("{about}은 어떻게 하나");
            ([0, 1, 2][at % 3], ask, format!("{about}은 지난번처럼 둔다"))
        })
        .collect();
    // 다른 대화가 없어도, 많아도 같다.
    for others in [0, 30] {
        let mut talks = decided();
        talks.extend((0..others).map(unrelated));
        let missed = Records::new(&talks, &kept).missed();
        let found = ANSWERED - missed.len();
        println!("12 unrelated pieces and {others} unrelated talks: {found}/{ANSWERED}");
        assert_eq!(missed, [""; 0]);
    }
}

/// 낱말의 조사가 달라도 맞는 조각이 말투만 같은 조각보다 먼저이다.
#[test]
fn the_kept_piece_that_answers_comes_first() {
    let mut kept: Vec<_> = (0..12)
        .map(|at| {
            let about = format!("{} {}", THINGS[at], PARTS[at % 10]);
            (
                0,
                format!("{about}은 어떻게 하나"),
                format!("{about}은 그대로 둔다"),
            )
        })
        .collect();
    let answers = ["각인은 염료 승화로 한다", "사흘 전까지 전액 환불한다"];
    kept.push((0, "각인은 어떻게 하나".into(), answers[0].into()));
    kept.push((1, "환불은 어떻게 하나".into(), answers[1].into()));
    let mut talks = decided();
    talks.extend((0..30).map(unrelated));
    let records = Records::new(&talks, &kept);
    for (question, answer) in [
        ("각인을 어떻게 하기로 했지?", answers[0]),
        ("환불을 어떻게 해 주기로 했는지 알려 줘", answers[1]),
    ] {
        let found = records.service.find(find(question)).unwrap();
        assert_eq!(found.pieces[0].text, answer, "{question}");
        // 조각이 답하면 대화를 찾지 않는다. "알려 줘" 처럼 대화에 없는 말은 모자란 것이 아니다.
        assert_eq!(found.excerpts, [], "{question}");
    }
}

/// 두 가지를 물었는데 조각이 하나에만 답하면, 나머지는 대화에서 찾는다.
#[test]
fn a_piece_that_answers_half_of_the_question_does_not_end_the_search() {
    let mut talks = decided();
    talks.extend((0..30).map(unrelated));
    let kept = |project, ask: &str, text: &str| (project, ask.to_owned(), text.to_owned());
    let refund = kept(1, "환불 규정은 어떻게 하나", "사흘 전까지 전액 환불한다");
    let records = Records::new(&talks, std::slice::from_ref(&refund));
    for question in [
        "환불 규정과 쿠폰은?",
        "환불 쿠폰",
        "쿠폰은? 환불 규정은 어떻게 하기로 했지?",
    ] {
        let found = records.service.find(find(question)).unwrap();
        assert_eq!(found.pieces[0].text, refund.2, "{question}");
        let coupon = DECIDED[12].2;
        assert!(
            found.excerpts.iter().any(|it| it.text == coupon),
            "{question}"
        );
    }
    // 둘 다 적어 두었으면 더 찾지 않는다.
    let coupon = kept(1, "쿠폰은 몇 장 쓰나", "쿠폰은 한 번에 한 장만 쓴다");
    let records = Records::new(&talks, &[refund, coupon]);
    let found = records.service.find(find("환불 규정과 쿠폰은?")).unwrap();
    assert_eq!((found.pieces.len(), found.excerpts.len()), (2, 0));
}

/// 색인은 한 글자 낱말을 담지 않는다. 다른 낱말이 색인에 있어도 그 낱말만 맞는 조각을 잃지 않는다.
#[test]
fn a_word_that_the_index_does_not_hold_still_finds_its_piece() {
    let kept = [
        (
            0,
            "앱은 무엇으로 만드나".into(),
            "앱은 웹으로 만든다".into(),
        ),
        (
            0,
            "펌웨어는 무엇으로 쓰나".into(),
            "펌웨어는 C 로 쓴다".into(),
        ),
    ];
    let records = Records::new(&decided(), &kept);
    for (question, piece) in [("앱 결제", 0), ("c 결제", 1)] {
        let found = records.service.find(find(question)).unwrap();
        let texts: Vec<_> = found.pieces.iter().map(|it| &it.text).collect();
        assert_eq!(texts, [&kept[piece].2], "{question}");
        // 결제는 조각에 없으므로 대화에서 찾는다.
        assert!(!found.excerpts.is_empty(), "{question}");
    }
}

/// 잠긴 프로젝트의 글은 순위와 무게에도 들어가지 않는다. 있어도 없어도 같은 답이다.
#[test]
fn a_locked_project_does_not_change_what_is_found() {
    let mut talks = decided();
    talks.extend((0..30).map(unrelated));
    let without = Records::new(&talks, &[]);
    let locked = decided().into_iter().chain((30..60).map(unrelated));
    talks.extend(locked.map(|(_, lines)| (LOCKED, lines)));
    let with = Records::new(&talks, &[]);
    for (question, _) in QUESTIONS {
        let answers = [&without, &with].map(|it| it.service.find(find(question)).unwrap());
        assert_eq!(answers[0], answers[1], "{question}");
    }
}

#[test]
#[ignore = "synthetic measurement of 500 talks; run explicitly with --ignored --nocapture"]
fn finding_in_five_hundred_talks_cost() {
    let mut talks = decided();
    talks.extend((0..500).map(unrelated));
    let records = Records::new(&talks, &[]);
    let started = Instant::now();
    records.service.find(find(QUESTIONS[0].0)).unwrap();
    let cold = started.elapsed();
    let mut warm: Vec<_> = QUESTIONS
        .iter()
        .cycle()
        .take(105)
        .map(|(question, _)| {
            let started = Instant::now();
            records.service.find(find(question)).unwrap();
            started.elapsed()
        })
        .collect();
    warm.sort_unstable();
    println!(
        "first {cold:?}, then median {:?}, slowest {:?}",
        warm[52], warm[104]
    );
}

/// 다시 들을 때의 찾기이다 (#4664). 말에 이름이 나와 한 프로젝트로 줄인 것을 풀지만 잠금은 풀지 않는다.
#[test]
fn the_wider_search_reaches_other_projects_but_not_a_locked_one() {
    let talks: Vec<_> = (0..12)
        .map(|at| (at % 4, vec![format!("영수증 {at}번은 종이로 준다")]))
        .collect();
    let records = Records::new(&talks, &[]);
    let request = find("키캡 가게 영수증");
    let first = records.service.find(request.clone()).unwrap();
    let more = records.service.find_more(request.clone()).unwrap();
    let names = |found: &FindResponse| -> Vec<_> {
        let names = found.candidates.iter().map(|it| it.name.clone());
        names.collect()
    };
    assert_eq!(names(&first), [PROJECTS[0]]);
    assert_eq!(first.excerpts.len(), 3);
    assert_eq!(more.excerpts[..3], first.excerpts);
    assert_eq!(more.excerpts.len(), 9);
    // 더한 프로젝트는 처음의 후보 뒤에 붙고, 카드는 늘지 않는다.
    assert_eq!(names(&more)[0], PROJECTS[0]);
    assert_eq!(names(&more).len(), 3);
    assert_eq!(more.cards, first.cards);
    assert!(more.has_locked);
    let secret = |found: &FindResponse| {
        let mut projects = found.excerpts.iter().map(|it| it.project_id.as_str());
        projects.any(|it| it == PROJECTS[LOCKED])
    };
    assert!(!secret(&more) && !names(&more).contains(&PROJECTS[LOCKED].to_owned()));

    let granted = FindRequest {
        granted_projects: vec![PROJECTS[LOCKED].into()],
        ..request
    };
    assert!(secret(&records.service.find_more(granted).unwrap()));
}

/// 처음에 준 조각은 검색어와 낱말이 하나도 겹치지 않아도 다시 준다. 그 조각으로 답할 수 없었던 경우에만
/// 원래 물음으로 찾은 대화도 다시 준다. 양쪽 모두 새 검색어로 찾은 토막은 같다.
#[test]
fn the_wider_search_gives_the_first_pieces_again() {
    let kept = |project, ask: &str, text: &str| (project, ask.to_owned(), text.to_owned());
    let pieces = [
        kept(2, "배송비는 누가 내나", "묶음이면 배송비를 가게가 낸다"),
        kept(1, "환불은 언제까지 하나", "환불은 사흘 전까지 한다"),
        kept(1, "정원은 몇 명인가", "정원은 여덟 명이다"),
    ];
    let mut talks = vec![(2, vec!["배송비는 손님이 내게 하자".to_owned()])];
    talks.extend((0..12).map(|at| (at % 2, vec![format!("환불 {at}번은 이레 안에 하자")])));
    let request = FindRequest {
        terms: vec!["환불".into()],
        ..find("배송비가 뭐였지?")
    };
    let first = Records::new(&talks, &pieces);
    let first = first.service.find(find(&request.query)).unwrap();
    let more = |pieces: &[_]| {
        let records = Records::new(&talks, pieces);
        records.service.find_more(request.clone()).unwrap()
    };
    let (with, without) = (more(&pieces), more(&pieces[1..]));
    let texts = |found: &FindResponse| -> Vec<_> {
        let pieces = found.pieces.iter().map(|it| it.text.clone());
        pieces.collect()
    };
    assert_eq!(texts(&first), [pieces[0].2.clone()]);
    assert_eq!(texts(&with), [pieces[0].2.clone(), pieces[1].2.clone()]);
    let named = |found: &FindResponse, project: usize| {
        let mut names = found.candidates.iter().map(|it| it.name.as_str());
        names.any(|it| it == PROJECTS[project])
    };
    assert!(named(&with, 2) && named(&without, 2));
    let (shipping, refunds): (Vec<_>, Vec<_>) = without
        .excerpts
        .iter()
        .cloned()
        .partition(|e| e.project_id == PROJECTS[2]);
    assert_eq!(shipping.len(), 1);
    assert_eq!(shipping[0].text, talks[0].1[0]);
    assert_eq!(with.excerpts, refunds);
    assert_eq!((with.omitted, without.omitted), (0, 0));
}

/// 한 말의 두 끝에 서로 다른 근거가 있고, 그 사이가 토막 하나보다 길다.
#[test]
fn two_windows_of_one_message_can_answer_different_parts_of_a_question() {
    let line = format!("신청은 화요일까지. {} 위약금은 15%다.", "배경 ".repeat(400));
    let records = Records::new(&[(0, vec![line])], &[]);
    let request = FindRequest {
        terms: vec!["위약금".into()],
        ..find("신청")
    };
    let first = records.service.find(find(&request.query)).unwrap();
    let more = records.service.find_more(request).unwrap();
    assert_eq!(first.excerpts.len(), 1);
    assert!(first.excerpts[0].text.contains("화요일"));
    assert_eq!((more.excerpts.len(), more.omitted), (2, 0));
    assert!(more.excerpts[0].text.contains("15%"));
    assert!(!more.excerpts[0].text.contains("화요일"));
    assert_eq!(more.excerpts[1], first.excerpts[0]);
}

/// 다시 찾은 말이 상한을 다 채워도 처음 찾은 날짜가 남는다.
#[test]
fn a_full_wider_search_leaves_room_for_the_original_date() {
    let mut lines = vec!["신청은 화요일까지".to_owned()];
    lines.extend((1..=40).map(|at| format!("위약금은 {at}원")));
    let records = Records::new(&[(0, lines)], &[]);
    let request = FindRequest {
        terms: vec!["위약금".into()],
        ..find("신청")
    };
    let first = records.service.find(request.clone()).unwrap();
    let mut more = records.service.find_more(request).unwrap();
    assert_eq!((more.excerpts.len(), more.omitted), (30, 1));
    assert_eq!(more.excerpts.remove(1).text, "신청은 화요일까지");
    assert_eq!(&more.excerpts[..10], first.excerpts);
}

/// 첫 물음의 날짜와 같은 말에 든 금액을 전체의 순위에서 뒤늦게 찾았다.
#[test]
fn wider_hits_can_still_add_a_different_window_of_the_restored_item() {
    let mut lines: Vec<_> = (1..=12).map(|at| format!("위약금은 {at}원")).collect();
    lines.push(format!(
        "신청은 화요일까지. {} 위약금은 면제.",
        "배경 ".repeat(360)
    ));
    let records = Records::new(&[(0, lines)], &[]);
    let request = FindRequest {
        terms: vec!["위약금".into()],
        ..find("신청")
    };
    let main = records.service.find(request.clone()).unwrap();
    assert!(!main.excerpts.iter().any(|e| e.text.contains("면제")));
    let more = records.service.find_more(request).unwrap();
    for term in ["화요일", "면제"] {
        assert_eq!(
            more.excerpts
                .iter()
                .filter(|e| e.text.contains(term))
                .count(),
            1
        );
    }
    assert_eq!(more.omitted, 0);
}

/// 검색어로는 상한 밖에 있던 조각이 처음의 조각으로 들어오면, 뺀 수에서도 빠진다.
#[test]
fn a_piece_that_comes_back_is_no_longer_counted_as_left_out() {
    let kept = |at: usize| {
        let about = if at < 10 { "이레" } else { "배송비" };
        let line = format!("환불 {at}번 {about}");
        (1, line.clone(), line)
    };
    let said = ["배송비는 손님이 내게 하자", "환불은 이레 안에 하자"];
    let talks = [(1, said.map(str::to_owned).to_vec())];
    let records = Records::new(&talks, &(0..12).map(kept).collect::<Vec<_>>());
    let request = FindRequest {
        terms: ["환불", "이레"].map(str::to_owned).to_vec(),
        ..find("배송비가 뭐였지?")
    };
    let first = records.service.find(find(&request.query)).unwrap();
    let by_terms = records.service.find(request.clone()).unwrap();
    let more = records.service.find_more(request).unwrap();
    assert_eq!((first.pieces.len(), by_terms.pieces.len()), (2, 10));
    assert_eq!(by_terms.omitted, 2);
    assert_eq!((more.pieces.len(), more.omitted), (12, 0));
    assert_eq!(more.pieces[..2], first.pieces);
}

/// 뜻 없이 긴 말이다. 토막은 400자이다.
fn long_line(talk: usize, at: usize) -> String {
    format!("{talk}호 {at}째 영수증을 {}", "본다 ".repeat(150))
}

/// 처음에 찾은 대화 안의 말은 다른 대화의 말에 밀려도 온다. 같은 말을 두 번 주지 않는다.
#[test]
fn the_wider_search_looks_inside_the_found_talks() {
    let mut long = vec!["영수증".to_owned()];
    // 같은 낱말이 하나이고 두 배로 길어서 다른 대화의 말보다 뒤이다.
    long.extend((0..12).map(|at| long_line(0, at) + &"본다 ".repeat(150)));
    let mut talks = vec![(0, long)];
    talks.extend((1..=30).map(|talk| (2, vec![long_line(talk, 0)])));
    let records = Records::new(&talks, &[]);
    let first = records.service.find(find("영수증")).unwrap().excerpts;
    let more = records.service.find_more(find("영수증")).unwrap().excerpts;
    assert_eq!((first.len(), more.len()), (10, 30));
    assert_eq!(first[0].text, "영수증");
    assert_eq!(more[..10], first);
    assert!(more[20..].iter().all(|it| it.source_id == "talk-0"));
    let ids = more.iter().map(|it| (&it.source_id, &it.item_id));
    assert_eq!(ids.collect::<std::collections::BTreeSet<_>>().len(), 30);
}

/// 400자 토막 서른 개는 12,030자이다. 하나를 빼고 뺀 수를 알린다.
#[test]
fn the_wider_search_stops_at_twelve_thousand_characters() {
    let talk = (0..40).map(|at| long_line(0, at)).collect();
    let records = Records::new(&[(0, talk)], &[]);
    let first = records.service.find(find("영수증")).unwrap();
    let more = records.service.find_more(find("영수증")).unwrap();
    assert_eq!((first.excerpts.len(), more.excerpts.len()), (10, 29));
    assert_eq!(more.omitted, first.omitted + 1);
    // 열린 프로젝트의 다섯은 따로 센다. 방금 뺀 하나가 그 다섯에 들어오면 뺀 것이 아니다.
    let open = FindRequest {
        current_project: Some(PROJECTS[0].into()),
        ..find("영수증")
    };
    let open = records.service.find_more(open).unwrap();
    assert_eq!(open.excerpts, more.excerpts);
    let ids = open.excerpts.iter().chain(&open.from_current);
    let ids: std::collections::BTreeSet<_> = ids.map(|it| &it.item_id).collect();
    assert_eq!((ids.len(), open.omitted), (34, first.omitted));
}

/// 열린 프로젝트의 말이 다른 두 프로젝트에 밀려도, 다시 찾을 때는 그 안의 순위에서 다섯을 더 준다 (#4567).
#[test]
fn the_wider_search_adds_five_excerpts_of_the_open_project() {
    let mut talks: Vec<_> = (0..40)
        .map(|at| (at % 2 * 2, vec![format!("영수증 {at}번")]))
        .collect();
    // 더 길어서 다른 말보다 뒤이다.
    let own = |at| format!("영수증 {at}째는 {}처럼 종이로 준다", PROJECTS[LOCKED]);
    talks.push((1, (0..8).map(own).collect()));
    talks.push((LOCKED, vec!["영수증".into()]));
    let records = Records::new(&talks, &[]);
    let more = |current: Option<&str>| {
        let request = FindRequest {
            current_project: current.map(str::to_owned),
            ..find("영수증")
        };
        records.service.find_more(request).unwrap()
    };
    let (closed, open) = (more(None), more(Some(PROJECTS[1])));
    let of_open = |it: &TalkExcerpt| it.project_id == PROJECTS[1];
    assert!(!closed.excerpts.iter().any(of_open));
    let added = &open.from_current;
    assert_eq!((&open.excerpts, added.len()), (&closed.excerpts, 5));
    assert!(added.iter().all(of_open));
    // 잠긴 프로젝트의 말은 오지 않고, 더한 토막에서도 그 이름을 가린다.
    assert!(!added.iter().any(|it| it.text.contains(PROJECTS[LOCKED])));
    // 맥락에 없는 폴더는 폴더가 없는 것과 같다.
    assert_eq!(more(Some("모르는 프로젝트")), closed);
}

/// 조각이 자리를 차지해 처음에 뺀 토막은, 다시 들을 때 들어오면 뺀 수에서도 빠진다.
#[test]
fn an_excerpt_that_comes_back_is_no_longer_counted_as_left_out() {
    let kept: Vec<_> = (0..10)
        .map(|at| {
            let text = format!("영수증 {at}번은 {}", "그대로 둔다 ".repeat(25));
            (0, format!("영수증 {at}번은 어떻게 하나"), text)
        })
        .collect();
    let line = |at| format!("배송비 {at}번을 {}", "본다 ".repeat(150));
    let records = Records::new(&[(0, (0..40).map(line).collect())], &kept);
    let first = records.service.find(find("영수증 배송비")).unwrap();
    let more = records.service.find_more(find("영수증 배송비")).unwrap();
    let left = 10 - first.excerpts.len() as u64;
    assert!((1..10).contains(&left), "{left}");
    assert_eq!(more.excerpts.len(), first.excerpts.len() + 20);
    assert_eq!(more.omitted, first.omitted - left);
}
