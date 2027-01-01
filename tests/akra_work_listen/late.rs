//! 원문 대조가 느려도 같은 답만 보인다 (#4784).
use super::*;

const PHOTO: &str = "잉크병 사진은 화요일에 받는다";
const POSTER: &str = "잉크병 포스터는 목요일에 받는다";
const BOTH: &str = "사진은 화요일이고 포스터는 목요일입니다.";

fn reply_to_both(bot: &Arc<Bot>, change: Change) {
    let hearing = bot.clone();
    *bot.during.lock().unwrap() = Some(Box::new(move || {
        let inputs = hearing.inputs.lock().unwrap();
        let excerpts = inputs[0]["records"]["excerpts"].as_array().unwrap();
        let id = |text: &str| {
            let it = excerpts
                .iter()
                .find(|it| it["text"].as_str().unwrap().contains(text));
            it.unwrap()["id"].as_str().unwrap()
        };
        let quotes = if matches!(change, Change::OnlyPoster) {
            &[POSTER][..]
        } else {
            &[PHOTO, POSTER][..]
        };
        let mut cites: Vec<_> = quotes.iter().map(|text| id(text)).collect();
        if matches!(change, Change::WithCard) {
            cites.push("w-1");
        }
        let keep = quotes
            .iter()
            .map(|text| kept("fact", "", text, id(text), "")[0].clone());
        let mut answer = told(&[1], "reply", &cites, "", Value::Array(keep.collect()));
        answer["subject"] = json!("잉크병");
        answer["reply"] = json!(BOTH);
        *hearing.outputs.lock().unwrap() = vec![json!([answer])];
    }));
}

#[test]
fn a_mixed_answer_includes_the_linked_pr_immediately_or_after_verification() {
    for slow in [false, true] {
        check_pair(slow, Change::WithCard);
    }
}

#[test]
fn a_single_late_citation_never_supplies_the_other_date_even_in_the_follow_up() {
    check_pair(true, Change::OnlyPoster);
}

/// 색인에는 두 말이 있다. 원문에서 어느 쪽이 사라져도 둘 다 맞다는 답은 남지 않는다.
#[test]
fn a_late_quote_must_pass_the_same_original_check() {
    for slow in [false, true] {
        for original in [None, Some(HERE), Some(KEYCAP)] {
            check_pair(slow, Change::Original(original));
        }
    }
}

/// 사진은 이미 저장됐고 포스터의 원문만 기다린다. 한 쪽만 잠그거나 잊으면 독립된 다른 쪽만 남는다.
#[test]
fn early_and_late_sources_are_each_checked_after_a_lock_or_forget() {
    for first in [false, true] {
        for forget in [false, true] {
            check_pair(true, Change::Hide { first, forget });
        }
    }
    check_pair(true, Change::Off);
}

#[derive(Clone, Copy, Debug)]
enum Change {
    WithCard,
    OnlyPoster,
    Original(Option<&'static str>),
    Hide { first: bool, forget: bool },
    Off,
}

impl Change {
    fn projects(
        self,
        home: &std::path::Path,
        slow: bool,
    ) -> (Arc<ProjectContextService>, Sender<()>) {
        let (photo, poster) = if matches!(self, Change::Hide { first: true, .. }) {
            (KEYCAP, HERE)
        } else {
            (HERE, KEYCAP)
        };
        let index = [
            (photo, "photo", PHOTO.to_owned()),
            (poster, "poster", POSTER.to_owned()),
        ];
        let mut originals = index.clone();
        for (id, _, text) in &mut originals {
            if matches!(self, Change::Original(Some(other)) if *id == other) {
                *text = "날짜는 정하지 않았다".into();
            }
        }
        let (release, gate) = channel::<()>();
        let gate = Mutex::new(gate);
        let past = real_originals(home, projects, index, originals, move |id| {
            if slow && id == poster {
                let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(15));
            }
        });
        (past, release)
    }

    fn after_first(self, past: &ProjectContextService) {
        if matches!(self, Self::Original(_) | Self::OnlyPoster | Self::WithCard) {
            return;
        }
        let kept = past.list().unwrap().pieces;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].piece.text, PHOTO);
        match self {
            Self::Hide { forget, .. } => hide_keycap(past, forget),
            Self::Off => {
                past.configure(ConfigureRequest {
                    enabled: false,
                    locked_projects: vec![],
                })
                .unwrap();
            }
            Self::Original(_) | Self::OnlyPoster | Self::WithCard => unreachable!(),
        }
    }

    fn check_sources(self, past: &ProjectContextService, last: &Said, slow: bool) {
        let sources: Vec<_> = last.read_pieces.iter().map(|it| it.text.as_str()).collect();
        match self {
            Self::OnlyPoster => {
                assert_eq!(sources, [POSTER]);
                assert_eq!(last.text, format!("키캡 · {POSTER}"));
                assert_eq!(past.list().unwrap().pieces.len(), 1);
            }
            Self::Original(None) | Self::WithCard => {
                assert_eq!(sources, [PHOTO, POSTER]);
                assert_eq!(past.list().unwrap().pieces.len(), 2);
            }
            Self::Original(Some(id)) => {
                assert_eq!(past.list().unwrap().pieces.len(), 1);
                if slow {
                    assert_eq!(sources, [if id == HERE { POSTER } else { PHOTO }]);
                } else {
                    assert!(sources.is_empty());
                }
            }
            Self::Hide { first, .. } => {
                assert_eq!(sources, [if first { POSTER } else { PHOTO }], "{self:?}")
            }
            Self::Off => assert!(sources.is_empty()),
        }
    }
}

fn check_pair(slow: bool, change: Change) {
    setup(|db, bot| {
        let home = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("listen-original-{:x}", rand::random::<u64>()));
        std::fs::create_dir(&home).unwrap();
        let (past, release) = change.projects(&home, slow);
        if matches!(change, Change::WithCard) {
            let mut task = work();
            task.goal = "잉크병 신청 화면을 만든다".into();
            db.save(&mut task, WorkChange::default()).unwrap();
            say(&db, "PR #42와 잉크병 사진과 포스터 수령일은?");
        } else {
            say(&db, "잉크병 사진과 잉크병 포스터는 언제 받지?");
        }
        reply_to_both(&bot, change);
        let service = ListenService::new(db.clone(), bot.clone(), bot.clone());
        let (done, later) = channel();
        let done = Mutex::new(done);
        let mut context = context(Some(past.clone()));
        context.later = Arc::new(move || done.lock().unwrap().send(()).unwrap());
        let drain = || {
            service
                .drain(
                    &context,
                    &AtomicBool::new(false),
                    Duration::from_secs(1),
                    || 2,
                    || (),
                )
                .unwrap()
        };
        drain();
        let first = akra(&db).0.remove(0);
        change.after_first(&past);
        drop(release);
        if slow {
            later.recv_timeout(Duration::from_secs(15)).unwrap();
            assert!(!first.text.contains(BOTH), "{first:?}");
            assert!(first.read_pieces.is_empty());
        }
        let rows = db.said(0).unwrap();
        let complete = matches!(change, Change::Original(None) | Change::WithCard);
        let verified = format!("{PHOTO}\n키캡 · {POSTER}");
        assert!(rows.iter().all(|it| !it.text.contains(BOTH)));
        let shown = rows.iter().filter(|it| it.text.contains(&verified)).count();
        assert_eq!(shown, usize::from(complete), "{change:?} {rows:?}");
        let last = rows.last().unwrap();
        if matches!(change, Change::WithCard) {
            assert!(
                last.text.contains("PR #42") && last.text.contains("수정 중"),
                "{last:?}"
            );
            assert!(!slow || !first.text.contains("PR #42"));
        }
        if slow {
            assert_eq!(last.question_number, Some(first.number));
            assert!(last.answers.is_empty());
        }
        if !complete && !matches!(change, Change::OnlyPoster) {
            assert!(last.text.contains(LOCKED_NOTICE) || first.text.contains(LOCKED_NOTICE));
        }
        change.check_sources(&past, last, slow);
        // 다음 물음은 확인이 끝난 답만 이어받는다. 앞의 질문은 다시 맡기지 않는다.
        let next = last.number + 1;
        say(&db, "그렇게 정한 이유도 알려 줘");
        let again = if matches!(change, Change::Off) {
            turn(&[next], "talk")
        } else {
            told(&[next], "talk", &[], "", json!([]))
        };
        *bot.outputs.lock().unwrap() = vec![json!([again])];
        drain();
        let inputs = bot.inputs.lock().unwrap();
        assert_eq!(inputs.len(), 2);
        let before = inputs[1]["before"]["akra"].as_str().unwrap_or_default();
        if matches!(change, Change::WithCard) {
            assert!(
                before.contains("PR #42") && before.contains("수정 중"),
                "{before}"
            );
        }
        assert!(!before.contains(BOTH));
        if matches!(change, Change::OnlyPoster) {
            assert!(
                !before.contains("화요일") && before.contains(POSTER),
                "{before}"
            );
        }
        assert_eq!(before.contains(&verified), complete, "{before}");
        drop((context, service, past));
        let _ = std::fs::remove_dir_all(home);
    });
}
