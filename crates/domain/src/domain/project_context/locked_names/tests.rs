use super::*;

fn locked(name: &str, path: &str) -> Project {
    Project {
        id: name.into(),
        name: name.into(),
        aliases: vec![],
        places: vec![ProjectPlace::Folder { path: path.into() }],
        locked: true,
        generation: 0,
    }
}

fn shop() -> LockedNames {
    LockedNames::new(&[locked("secret-shop", r"C:\work\secret-shop")], None, &[])
}

#[test]
fn a_folder_is_the_same_in_every_way_of_writing_it() {
    for (text, masked) in [
        (r"C:\work\secret-shop 를 연다", "(잠긴 프로젝트) 를 연다"),
        (
            r"c:/Work/Secret-Shop/src/pay.rs",
            "(잠긴 프로젝트)/src/pay.rs",
        ),
        (
            r#"{"cwd":"C:\\work\\secret-shop\\src"}"#,
            r#"{"cwd":"(잠긴 프로젝트)\\src"}"#,
        ),
        (
            "[글](file:///C:/work/secret-shop/a.md)",
            "[글](file:///(잠긴 프로젝트)/a.md)",
        ),
        (
            "cd /mnt/c/work/secret-shop && ls",
            "cd (잠긴 프로젝트) && ls",
        ),
        ("cd /c/work/secret-shop && ls", "cd (잠긴 프로젝트) && ls"),
        (
            r"C:\work\secret-shop에서 돌린다",
            "(잠긴 프로젝트)에서 돌린다",
        ),
        // 위의 폴더와 옆의 폴더는 잠긴 것이 아니다.
        (r"C:\work\open-shop\src", r"C:\work\open-shop\src"),
    ] {
        assert_eq!(shop().mask(text), masked);
    }
    let from_wsl = LockedNames::new(&[locked("x9", "/mnt/c/work/x9")], None, &[]);
    assert_eq!(from_wsl.mask(r"C:\work\x9\a"), r"(잠긴 프로젝트)\a");
    let on_linux = LockedNames::new(&[locked("x9", "/home/me/x9/")], None, &[]);
    assert_eq!(on_linux.mask("ls /home/me/x9"), "ls (잠긴 프로젝트)");
}

#[test]
fn an_english_name_is_hidden_as_a_word_and_a_korean_name_anywhere() {
    let names = LockedNames::new(
        &[
            locked("app", "/w/app"),
            Project {
                aliases: vec!["온도계".into(), "날씨".into()],
                ..locked("thermo", "/w/thermo")
            },
        ],
        None,
        &[],
    );
    for (text, masked) in [
        (
            "App은 app, app-web, my_app, app.rs",
            "(잠긴 프로젝트)은 (잠긴 프로젝트), (잠긴 프로젝트)-web, my_(잠긴 프로젝트), (잠긴 프로젝트).rs",
        ),
        ("application, webapp, app2", "application, webapp, app2"),
        ("새app용 화면", "새(잠긴 프로젝트)용 화면"),
        (
            "온도계를 고친다. 온도계입니다. 새 온도계",
            "(잠긴 프로젝트)를 고친다. (잠긴 프로젝트)입니다. 새 (잠긴 프로젝트)",
        ),
        (
            "온도계용 상자, 새온도계팀, 온도계2",
            "(잠긴 프로젝트)용 상자, 새(잠긴 프로젝트)팀, (잠긴 프로젝트)2",
        ),
        // 다른 낱말의 안도 가린다. 이름이 새는 것보다 낫다.
        ("온도계산, 봄날씨", "(잠긴 프로젝트)산, 봄(잠긴 프로젝트)"),
        // JSON 안의 줄바꿈은 두 글자이다.
        (r"첫 줄\napp 을 본다", r"첫 줄\n(잠긴 프로젝트) 을 본다"),
    ] {
        assert_eq!(names.mask(text), masked);
    }
}

#[test]
fn only_projects_that_may_not_be_shown_are_hidden_and_the_rest_is_unchanged() {
    let text = "alpha 와 beta 는 C:\\a\\b//c 이고 İ 와 이모지 🙂 도 그대로이다.\r\n";
    let mut projects = [locked("alpha", "/w/alpha"), locked("beta", "/w/beta")];
    let masked = |projects: &[Project], current, granted: &[String]| {
        LockedNames::new(projects, current, granted).mask(text)
    };
    assert!(!masked(&projects, None, &[]).contains("alpha"));
    assert!(!masked(&projects, None, &[]).contains("beta"));
    assert!(masked(&projects, Some("alpha"), &[]).starts_with("alpha 와 (잠긴 프로젝트) 는 "));
    assert_eq!(masked(&projects, Some("alpha"), &["beta".into()]), text);
    for project in &mut projects {
        project.locked = false;
    }
    assert_eq!(masked(&projects, None, &[]), text);
}

#[test]
fn hiding_again_does_not_change_the_text() {
    let names = LockedNames::new(&[locked("프로젝트", "/w/프로젝트")], None, &[]);
    let once = names.mask("프로젝트를 연다");
    assert_eq!(once, "(잠긴 프로젝트)를 연다");
    assert_eq!(names.mask(&once), once);
    // 이름이 없는 자리가 모든 글을 가리지 않는다.
    let root = LockedNames::new(&[locked(r"C:\", r"C:\")], None, &[]);
    assert_eq!(root.mask(r"C:\work\open"), r"C:\work\open");
}

#[test]
fn a_name_cut_at_the_edge_of_an_excerpt_is_hidden_when_half_of_it_is_left() {
    for (text, masked) in [
        ("연다: secret-s", "연다: (잠긴 프로젝트)"),
        ("ret-shop 을 연다", "(잠긴 프로젝트) 을 연다"),
        (r"rk\secret-shop\src", r"(잠긴 프로젝트)\src"),
        ("연다: sec", "연다: sec"),
        (
            "가운데의 secret-s 는 다른 낱말이다",
            "가운데의 secret-s 는 다른 낱말이다",
        ),
    ] {
        assert_eq!(shop().mask_cut(text), masked);
    }
    assert_eq!(shop().mask("연다: secret-s"), "연다: secret-s");
}

#[test]
fn a_quote_of_hidden_text_finds_its_place_in_the_source() {
    let source = r"앞의 말. 결제는 secret-shop 과 C:\work\secret-shop\pay 의 것을 쓴다. 뒤의 말.";
    let quote = r"결제는 (잠긴 프로젝트) 과 (잠긴 프로젝트)\pay 의 것을 쓴다.";
    let original = r"결제는 secret-shop 과 C:\work\secret-shop\pay 의 것을 쓴다.";
    assert_eq!(shop().quoted(source, quote), Some(original));
    assert_eq!(shop().quoted(source, original), Some(original));
    assert_eq!(
        shop().quoted(source, "(잠긴 프로젝트) 과"),
        Some("secret-shop 과")
    );
    // 원문의 그 자리가 잠긴 이름이 아니면 인용이 아니다.
    assert_eq!(shop().quoted(source, "(잠긴 프로젝트) secret-shop"), None);
    assert_eq!(
        shop().quoted("결제는 다른 것을 쓴다", "결제는 (잠긴 프로젝트) 쓴다"),
        None
    );
    assert_eq!(LockedNames::default().quoted(source, quote), None);
    // 가린 화면을 붙여 넣은 말에는 표시가 그대로 적혀 있다.
    let pasted = "화면에는 (잠긴 프로젝트) 라고, 폴더에는 secret-shop 이라고 있다";
    assert_eq!(LockedNames::default().quoted(pasted, pasted), Some(pasted));
    assert_eq!(shop().quoted(pasted, &shop().mask(pasted)), Some(pasted));
}

#[test]
fn an_edit_of_hidden_text_keeps_the_names_that_the_person_did_not_see() {
    let before = "secret-shop 의 표를 secret-shop 에서 옮긴다";
    let restored = |edited: &str| shop().restored(before, edited);
    assert_eq!(restored(&shop().mask(before)).unwrap(), before);
    assert_eq!(
        restored("(잠긴 프로젝트) 의 표를 (잠긴 프로젝트) 에서 가져온다").unwrap(),
        "secret-shop 의 표를 secret-shop 에서 가져온다"
    );
    assert_eq!(restored("표를 옮긴다").unwrap(), "표를 옮긴다");
    // 하나만 지웠거나 그 사이에 잠금을 풀었다. 어느 이름인지 모른다.
    assert_eq!(restored("표를 (잠긴 프로젝트) 에서 옮긴다"), None);
    let shown = shop().mask(before);
    assert_eq!(LockedNames::default().restored(before, &shown), None);
    // 원문에 이미 적힌 표시는 이름의 자리가 아니다.
    assert_eq!(
        shop().restored(
            "(잠긴 프로젝트) 표시와 secret-shop",
            "(잠긴 프로젝트) 표시, (잠긴 프로젝트)"
        ),
        Some("(잠긴 프로젝트) 표시, secret-shop".to_owned())
    );
}
