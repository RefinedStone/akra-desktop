//! 잠긴 프로젝트의 이름과 폴더는 다른 프로젝트의 글에서도 나가지 않는다 (#4692). `b` 를 잠그고 `a` 의 글을 본다.
use super::*;

const SECRET: &str = r"D:\일터\비밀가게";

fn shop(locked: bool) -> Project {
    Project {
        name: "비밀가게".into(),
        aliases: vec!["secret-shop".into()],
        places: vec![ProjectPlace::Folder {
            path: SECRET.into(),
        }],
        ..project("b", locked)
    }
}

fn data(locked: bool) -> Data {
    let state = Piece {
        kind: PieceKind::State,
        source_kind: SourceKind::File,
        ..piece("a", "상태", "비밀가게의 배포를 기다린다")
    };
    let decision = Piece {
        kind: PieceKind::Decision,
        ask: Some("배포는 secret-shop 과 같게 하는가".into()),
        ..piece("a", "결정", r"D:\일터\비밀가게\deploy.ps1 을 쓴다")
    };
    let talks = [
        ("하나", r#"배포 {"cwd":"D:\\일터\\비밀가게\\src"} 이다"#),
        ("둘", "배포 표는 비밀가게에서 가져왔다"),
    ];
    let hits = talks.map(|(item, text)| {
        let mut hit = hit("a", 2.0, text);
        hit.excerpt.item_id = item.into();
        hit
    });
    Data {
        projects: vec![project("a", false), shop(locked)],
        pieces: vec![state, decision],
        hits: hits.into(),
        ..enabled()
    }
}

fn written(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).unwrap()
}

fn tells(text: &str) -> bool {
    ["비밀가게", "secret-shop", "일터"]
        .iter()
        .any(|name| text.contains(name))
}

/// 켜져 있을 때 받은 답은 끈 뒤에도 화면에 있다.
#[test]
fn the_names_to_hide_are_known_while_context_is_off() {
    for locked in [true, false] {
        let (s, _) = service(Data {
            projects: vec![project("a", false), shop(locked)],
            ..Data::default()
        });
        assert_eq!(s.known(), Err(ProjectContextError::Disabled));
        let shown = s
            .locked_names()
            .unwrap()
            .mask("비밀가게의 일은 D:/일터/비밀가게 를 연 뒤");
        assert_eq!(tells(&shown), !locked, "{shown}");
    }
}

#[test]
fn a_locked_name_leaves_no_answer_and_returns_unchanged_after_the_lock_is_opened() {
    let find = |locked, words: &str, granted: &[&str]| {
        let (s, _) = service(data(locked));
        let request = FindRequest {
            granted_projects: granted.iter().map(|it| (*it).into()).collect(),
            ..query(words)
        };
        let found = s.find(request.clone()).unwrap();
        (found, s.find_more(request).unwrap())
    };
    // 조각이 답이면 토막을 주지 않는다. 그 낱말은 토막에만 있다.
    let (found, more) = find(true, "표", &[]);
    for hidden in [&found, &more] {
        assert!(!tells(&written(hidden)), "{}", written(hidden));
        let texts: Vec<_> = hidden.excerpts.iter().map(|it| &it.text).collect();
        let expected = [
            r#"배포 {"cwd":"(잠긴 프로젝트)\\src"} 이다"#,
            "배포 표는 (잠긴 프로젝트)에서 가져왔다",
        ];
        assert_eq!(texts, expected);
    }
    // 다시 들을 때는 봇의 낱말로 찾고, 처음에 준 조각을 다시 준다.
    let (s, _) = service(data(true));
    let again = s.find_more(FindRequest {
        terms: vec!["표".into()],
        ..query("배포")
    });
    let again = again.unwrap();
    assert!(!tells(&written(&again)), "{}", written(&again));
    assert_eq!((again.pieces.len(), again.excerpts.len()), (2, 2));
    let (hidden, _) = find(true, "배포", &[]);
    assert!(!tells(&written(&hidden)), "{}", written(&hidden));
    assert_eq!(hidden.pieces.len(), 2);
    let card = &hidden.cards[0].text;
    assert!(
        card.contains(r"- (잠긴 프로젝트)\deploy.ps1 을 쓴다"),
        "{card}"
    );

    // 잠그지 않았거나 이번에 허락했으면 원문 그대로이다.
    let original = data(false);
    let open = find(false, "표", &[]);
    let texts: Vec<_> = open.0.excerpts.iter().map(|it| &it.text).collect();
    let said: Vec<_> = original.hits.iter().map(|it| &it.excerpt.text).collect();
    assert_eq!(texts, said);
    let granted = find(true, "표", &["b"]);
    assert_eq!(granted, open);
    let (open, _) = find(false, "배포", &[]);
    for piece in &original.pieces {
        let same = |it: &&ReadPiece| it.text == piece.text && it.ask == piece.ask;
        assert_eq!(open.pieces.iter().filter(same).count(), 1);
    }
}

#[test]
fn a_source_is_checked_with_its_address_before_the_address_is_hidden() {
    let mut data = data(true);
    data.version = Some("v1".into());
    data.pieces[0].project_id = "비밀가게".into();
    data.pieces[0].source_ref = "비밀가게/대화/한마디".into();
    data.projects.push(project("비밀가게", false));
    let (s, _) = service(data);
    let request = FindRequest {
        current_project: Some("비밀가게".into()),
        ..query("배포")
    };
    let state = &s.find(request).unwrap().pieces[0];
    assert_eq!(state.status, PieceStatus::Current);
    assert_eq!(state.source_ref, "(잠긴 프로젝트)/대화/한마디");
}

#[test]
fn a_loan_hides_the_names_that_its_recipient_may_not_see() {
    let (s, f) = service(data(true));
    let lend = |attempt: &str, recipient, current: &str, granted: &[&str]| {
        let request = LendRequest {
            attempt_id: attempt.into(),
            recipient,
            current_project: Some(current.into()),
            pieces: vec![reference("a", "결정")],
            granted_projects: granted.iter().map(|it| (*it).into()).collect(),
            ..loan()
        };
        written(&s.lend(request).unwrap())
    };
    assert!(!tells(&lend("하나", ContextRecipient::Local, "a", &[])));
    assert_eq!(
        f.0.lock().unwrap().lends[0].piece.text,
        r"(잠긴 프로젝트)\deploy.ps1 을 쓴다"
    );
    // 이 PC 의 자기 프로젝트는 보인다. dot 에게는 그 예외가 없다.
    assert!(tells(&lend("둘", ContextRecipient::Local, "b", &[])));
    assert!(!tells(&lend("셋", ContextRecipient::Dot, "b", &[])));
    assert!(tells(&lend("넷", ContextRecipient::Dot, "b", &["b"])));
    // 허락 없이 다시 보내면 그때 적은 글도 가린다.
    assert!(!tells(&lend("넷", ContextRecipient::Dot, "b", &[])));
}

#[test]
fn a_quote_of_hidden_text_is_kept_as_the_source_says_it() {
    // 원문은 "처음 기록은 파란 꽃이다. 두 번째 기록은 노란 꽃이다." 이다.
    let (s, f) = service(Data {
        projects: vec![
            project("a", false),
            Project {
                name: "파란".into(),
                ..shop(true)
            },
        ],
        ..enabled()
    });
    let quote = "처음 기록은 (잠긴 프로젝트) 꽃이다.";
    let tail = piece("a", "tail", "(잠긴 프로젝트) 꽃이다.");
    assert_eq!(s.put_statement(put(tail)), Err(refused("incomplete_quote")));
    assert!(f.0.lock().unwrap().pieces.is_empty());
    let first = s.put_piece(put(piece("a", "1", quote))).unwrap();
    assert_eq!(first.text, quote);
    assert_eq!(
        f.0.lock().unwrap().pieces[0].text,
        "처음 기록은 파란 꽃이다."
    );
    // 같은 인용은 있던 조각이다. 그 답에서도 가린다.
    assert_eq!(s.put_piece(put(piece("a", "2", quote))).unwrap(), first);
    assert_eq!(s.put_statement(put(piece("a", "3", quote))).unwrap(), first);
    let other = piece("a", "3", "두 번째 기록은 (잠긴 프로젝트) 꽃이다.");
    assert_eq!(s.put_piece(put(other)), Err(refused("quote_missing")));
}

#[test]
fn a_person_edits_and_pins_the_text_that_is_shown_and_the_name_stays() {
    let mut data = data(true);
    data.pieces[1].source_kind = SourceKind::Talk;
    let (s, f) = service(data);
    let edit = |text: &str| EditPieceRequest {
        piece: reference("a", "결정"),
        ask: Some("배포는 (잠긴 프로젝트) 과 같게 하는가".into()),
        text: text.into(),
        expected_generation: 3,
    };
    let edited = s.edit_piece(edit(r"(잠긴 프로젝트)\deploy.ps1 만 쓴다"));
    let edited = edited.unwrap();
    assert!(!tells(&written(&edited)), "{}", written(&edited));
    let stored = |f: &Fake| {
        let data = f.0.lock().unwrap();
        let piece = data.pieces.iter().find(|it| it.id == "결정").unwrap();
        (piece.ask.clone().unwrap(), piece.text.clone())
    };
    let expected = (
        "배포는 secret-shop 과 같게 하는가".to_owned(),
        r"D:\일터\비밀가게\deploy.ps1 만 쓴다".to_owned(),
    );
    assert_eq!(stored(&f), expected);
    let pinned = s.pin_piece(PinPieceRequest {
        piece: reference("a", "결정"),
        pinned: true,
        expected_generation: 3,
    });
    assert!(!tells(&written(&pinned.unwrap())));
    assert_eq!(stored(&f), expected);
    // 고치는 동안 잠금을 풀었다. 가린 표시로 이름을 덮지 않는다.
    f.0.lock().unwrap().projects[1].locked = false;
    let late = s.edit_piece(edit(r"(잠긴 프로젝트)\deploy.ps1 을 뺀다"));
    assert_eq!(late, Err(refused("hidden_names")));
    assert_eq!(stored(&f), expected);
}
