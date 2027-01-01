//! 원문 대조가 느려도 같은 답만 보인다 (#4784).
use super::*;

const PHOTO: &str = "잉크병 사진은 화요일에 받는다";
const POSTER: &str = "잉크병 포스터는 목요일에 받는다";
const BOTH: &str = "사진은 화요일이고 포스터는 목요일입니다.";

fn reply_to_both(bot: &Arc<Bot>) {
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
        let cites = [id(PHOTO), id(POSTER)];
        let keep = [PHOTO, POSTER]
            .into_iter()
            .zip(cites)
            .map(|(text, source)| kept("fact", "", text, source, "")[0].clone());
        let mut answer = told(&[1], "reply", &cites, "", Value::Array(keep.collect()));
        answer["subject"] = json!("잉크병");
        answer["reply"] = json!(BOTH);
        *hearing.outputs.lock().unwrap() = vec![json!([answer])];
    }));
}

/// 색인에는 두 말이 있다. 원문에서 어느 쪽이 사라져도 둘 다 맞다는 답은 남지 않는다.
#[test]
fn a_late_quote_must_pass_the_same_original_check() {
    for slow in [false, true] {
        for changed in [None, Some(HERE), Some(KEYCAP)] {
            setup(|db, bot| {
                let home = std::env::temp_dir()
                    .canonicalize()
                    .unwrap()
                    .join(format!("listen-original-{:x}", rand::random::<u64>()));
                std::fs::create_dir(&home).unwrap();
                let index = [
                    (HERE, "photo", PHOTO.to_owned()),
                    (KEYCAP, "poster", POSTER.to_owned()),
                ];
                let mut originals = index.clone();
                for (id, _, text) in &mut originals {
                    if Some(*id) == changed {
                        *text = "날짜는 정하지 않았다".into();
                    }
                }
                let (release, gate) = channel::<()>();
                let gate = Mutex::new(gate);
                let past = real_originals(&home, projects, index, originals, move |id| {
                    if slow && id == KEYCAP {
                        let _ = gate.lock().unwrap().recv_timeout(Duration::from_secs(15));
                    }
                });
                say(&db, "잉크병 사진과 잉크병 포스터는 언제 받지?");
                reply_to_both(&bot);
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
                drop(release);
                if slow {
                    later.recv_timeout(Duration::from_secs(15)).unwrap();
                    assert!(!first.text.contains(BOTH), "{first:?}");
                    assert!(first.read_pieces.is_empty());
                }
                let rows = db.said(0).unwrap();
                let shown = rows.iter().filter(|it| it.text.contains(BOTH)).count();
                assert_eq!(shown, usize::from(changed.is_none()), "{rows:?}");
                let last = rows.last().unwrap();
                if slow {
                    assert_eq!(last.question_number, Some(first.number));
                    assert!(last.answers.is_empty());
                }
                if changed.is_none() {
                    let shown: Vec<_> =
                        last.read_pieces.iter().map(|it| it.text.as_str()).collect();
                    assert_eq!(shown, [PHOTO, POSTER]);
                } else {
                    assert!(
                        last.text.contains(LOCKED_NOTICE) || first.text.contains(LOCKED_NOTICE)
                    );
                }
                assert_eq!(
                    past.list().unwrap().pieces.len(),
                    if changed.is_some() { 1 } else { 2 }
                );
                // 다음 물음은 확인이 끝난 답만 이어받는다. 앞의 질문은 다시 맡기지 않는다.
                let next = last.number + 1;
                say(&db, "그렇게 정한 이유도 알려 줘");
                *bot.outputs.lock().unwrap() =
                    vec![json!([told(&[next], "talk", &[], "", json!([]))])];
                drain();
                let inputs = bot.inputs.lock().unwrap();
                assert_eq!(inputs.len(), 2);
                let before = inputs[1]["before"]["akra"].as_str().unwrap_or_default();
                assert_eq!(before.contains(BOTH), changed.is_none(), "{before}");
                drop((context, service, past));
                let _ = std::fs::remove_dir_all(home);
            });
        }
    }
}
