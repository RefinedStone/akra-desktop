//! 적힌 말이 답을 받을 때까지이다. 장부와 설정은 진짜이고 봇은 가짜이다: 모델을 부르지 않는다.
use super::*;
use crate::application::port::inbound::akra_work_host_port::{
    Listening, ReadResponse, SayResponse, WORK_LISTEN_METHOD, WORK_READ_METHOD, WORK_SAY_METHOD,
};
use crate::application::port::outbound::akra_work_bot_port::AkraWorkBotRequest;
use crate::domain::akra_work::Speaker;
use crate::domain::akra_work::engine::EngineSettings;
use crate::test_utils::project_context::FakeProjectContext;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const FOLDER: &str = "/work/sample-booking";

/// 부를 때마다 받은 자료를 적고, 시험이 답을 줄 때까지 기다린다.
struct Bot {
    asked: Mutex<Vec<(String, Value)>>,
    raw: Mutex<Vec<String>>,
    answers: Mutex<Receiver<Answer>>,
    calling: AtomicBool,
    /// 답할 때 이미 멈추라고 했는지이다. 부른 순서대로이다.
    cancelled: Mutex<Vec<bool>>,
    old_codex: Mutex<Option<String>>,
    track_dispatch: AtomicBool,
}

enum Answer {
    /// 받은 말 모두에 이 글과 동작으로 답한다.
    Turn(&'static str, &'static str),
    Offline,
    Malformed,
    ModelFailure(crate::domain::akra_work::attempt::ModelFailure),
    Crash,
}

impl AkraWorkBotPort for Bot {
    fn tracks_dispatch(&self) -> bool {
        self.track_dispatch.load(Ordering::SeqCst)
    }

    fn old_codex(&self) -> Option<String> {
        self.old_codex.lock().unwrap().clone()
    }

    fn read(
        &self,
        request: AkraWorkBotRequest<'_>,
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<String> {
        assert!(timeout <= Duration::from_secs(120));
        assert!(!self.calling.swap(true, Ordering::SeqCst), "one at a time");
        self.raw.lock().unwrap().push(
            serde_json::to_string(&(
                request.instructions,
                request.data,
                &request.output_schema,
                request.model,
            ))
            .unwrap(),
        );
        let data: Value = serde_json::from_str(request.data).unwrap();
        self.asked
            .lock()
            .unwrap()
            .push((request.instructions.to_owned(), data.clone()));
        let answer = {
            let answers = self
                .answers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            answers.recv_timeout(Duration::from_secs(10)).unwrap()
        };
        self.cancelled
            .lock()
            .unwrap()
            .push(cancel.load(Ordering::SeqCst));
        self.calling.store(false, Ordering::SeqCst);
        let messages = data["messages"].as_array().unwrap();
        let heard: Vec<_> = messages.iter().map(|m| m["number"].clone()).collect();
        match answer {
            Answer::Turn(action, reply) => {
                let work = messages.iter().find_map(|m| {
                    let id = m["text"].as_str().unwrap().strip_prefix("일 ")?;
                    Some(id.to_owned())
                });
                let mut turn = json!({"reply":reply,"heard":heard,"cites":[],"action":action,
                    "workId":work.unwrap_or_default(),"answers":[]});
                if data.get("records").is_some() {
                    turn["project"] = json!("");
                    turn["keep"] = json!([]);
                }
                Ok(json!({ "turns": [turn] }).to_string())
            }
            Answer::Offline => bail!("offline"),
            Answer::Malformed => Ok("not json".into()),
            Answer::ModelFailure(failure) => Err(failure.into()),
            Answer::Crash => panic!("the bot adapter stops"),
        }
    }
}

struct Talk {
    world: World,
    bot: Arc<Bot>,
    answers: Sender<Answer>,
}

impl Talk {
    /// Codex 만 켰다.
    fn new() -> Self {
        let world = World::new();
        world.settings.save(&EngineSettings::default()).unwrap();
        let (answers, received) = channel();
        let bot = Arc::new(Bot {
            asked: Mutex::default(),
            raw: Mutex::default(),
            answers: Mutex::new(received),
            calling: AtomicBool::new(false),
            cancelled: Mutex::default(),
            old_codex: Mutex::default(),
            track_dispatch: AtomicBool::new(false),
        });
        let talk = Self {
            world,
            bot,
            answers,
        };
        talk.start();
        talk
    }

    fn start(&self) {
        let settings = self.world.settings.clone();
        self.world
            .host()
            .start_listening(self.bot.clone(), settings);
    }

    async fn say(&self, text: &str, workspace: Option<&str>) -> u64 {
        let params = json!({"text": text, "workspace": workspace});
        let said: SayResponse = ask(self.world.host(), WORK_SAY_METHOD, params)
            .await
            .unwrap();
        said.number
    }

    async fn read(&self) -> ReadResponse {
        ask(self.world.host(), WORK_READ_METHOD, json!({"after": 0}))
            .await
            .unwrap()
    }

    async fn until(&self, ready: impl Fn(&ReadResponse) -> bool) -> ReadResponse {
        for _ in 0..1000 {
            let read = self.read().await;
            if ready(&read) {
                return read;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("not reached: {:?}", self.read().await);
    }

    async fn asked(&self, calls: usize) -> (String, Value) {
        for _ in 0..1000 {
            if let Some(last) = self.bot.asked.lock().unwrap().get(calls - 1) {
                return last.clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the bot is not asked {calls} times");
    }

    fn calls(&self) -> usize {
        self.bot.asked.lock().unwrap().len()
    }

    /// production 과 같은 길이다: 설정을 저장하면 호스트가 안다.
    fn turn_codex(&self, on: bool) {
        let host = self.world.host();
        EngineSettingsService::new(self.world.settings.clone(), Arc::new(AnyModel), None)
            .on_change(Box::new(move || host.clone().engines_changed()))
            .update(UpdateEnginesRequest {
                on: if on { vec![Engine::Codex] } else { Vec::new() },
                dot_id: None,
                plan: None,
                stages: Default::default(),
                expected: None,
            })
            .unwrap();
    }

    fn answer(&self, answer: Answer) {
        self.answers.send(answer).unwrap();
    }
}

fn replies(read: &ReadResponse) -> Vec<(&str, &[u64])> {
    read.said
        .iter()
        .filter(|said| said.who == Speaker::Akra)
        .map(|said| (said.text.as_str(), said.answers.as_slice()))
        .collect()
}

#[tokio::test]
async fn speech_returns_at_once_and_later_speech_goes_together_in_the_next_call() {
    let talk = Talk::new();
    assert_eq!(talk.read().await.listening, None);
    assert!(!talk.world.host().has_pending_work());
    // `say` 는 봇이 답하기 전에 돌아왔다: 아직 답을 주지 않았다.
    assert_eq!(talk.say("하나", Some(FOLDER)).await, 1);
    talk.asked(1).await;
    let hearing = talk.read().await;
    assert!(hearing.answering);
    assert_eq!(hearing.listening, Some(Listening::Now));
    assert!(talk.world.host().has_pending_work());

    talk.say("둘", Some(FOLDER)).await;
    talk.say("셋", Some(FOLDER)).await;
    assert_eq!(talk.calls(), 1);
    talk.answer(Answer::Turn("talk", "첫 답"));
    let (_, second) = talk.asked(2).await;
    let numbers: Vec<_> = second["messages"].as_array().unwrap().iter().collect();
    assert_eq!(numbers.len(), 2);
    // 뒤의 말을 듣는 동안 앞의 답이 보인다.
    assert_eq!(replies(&talk.read().await), [("첫 답", &[1][..])]);
    talk.answer(Answer::Turn("talk", "둘째 답"));
    let quiet = talk.until(|read| read.listening.is_none()).await;
    assert_eq!(
        replies(&quiet),
        [("첫 답", &[1][..]), ("둘째 답", &[2, 3][..])]
    );
    assert!(!talk.world.host().has_pending_work());
    let _: Value = ask(talk.world.host(), WORK_LISTEN_METHOD, json!({}))
        .await
        .unwrap();
    assert_eq!(talk.calls(), 2, "nothing is owed");
}

#[tokio::test]
async fn the_connected_past_is_shown_before_the_model_answers_and_off_changes_nothing() {
    let talk = Talk::new();
    let past = Arc::new(FakeProjectContext::from_fixture());
    let host = talk.world.host();
    assert!(host.connect_project_context(past.clone()).is_ok());
    talk.say("결제를 왜 그렇게 정했지?", Some(FOLDER)).await;
    let (instructions, off) = talk.asked(1).await;
    assert!(off.get("records").is_none() && instructions.contains("아는 것은 cards뿐이다"));
    talk.answer(Answer::Turn("talk", "모릅니다"));
    talk.until(|read| read.listening.is_none()).await;

    past.state.lock().unwrap().status.enabled = true;
    talk.say("결제를 왜 그렇게 정했지?", Some(FOLDER)).await;
    let (_, on) = talk.asked(2).await;
    assert_eq!(on["records"]["pieces"][0]["id"], "k1");
    // 모델은 아직 답하지 않았고, 말은 답을 기다린다.
    let early = talk.read().await;
    assert_eq!(early.listening, Some(Listening::Now));
    let found = early.said.last().unwrap();
    assert!(found.answers.is_empty() && found.text.ends_with("아직 답이 아닙니다."));
    assert!(!found.read_pieces.is_empty());
    talk.answer(Answer::Turn("talk", "들었습니다"));
    let heard = talk.until(|read| read.listening.is_none()).await;
    assert_eq!(*replies(&heard).last().unwrap(), ("들었습니다", &[3][..]));
}

#[tokio::test]
async fn a_failure_is_shown_and_the_same_speech_is_heard_on_retry_or_restart() {
    let mut talk = Talk::new();
    for (broken, again) in [(Answer::Offline, false), (Answer::Crash, true)] {
        let number = talk.say("들어 주세요", Some(FOLDER)).await;
        talk.answer(broken);
        let failed = talk
            .until(|read| read.listening == Some(Listening::Failed))
            .await;
        assert_eq!(failed.said.last().unwrap().number, number);
        assert!(
            !talk.world.host().has_pending_work(),
            "it does not retry alone"
        );
        talk.bot.calling.store(false, Ordering::SeqCst);
        if again {
            talk.world.restart();
            talk.start();
        } else {
            let _: Value = ask(talk.world.host(), WORK_LISTEN_METHOD, json!({}))
                .await
                .unwrap();
        }
        talk.answer(Answer::Turn("talk", "들었습니다"));
        let heard = talk
            .until(|read| read.listening.is_none() && read.said.last().unwrap().number > number)
            .await;
        assert_eq!(
            *replies(&heard).last().unwrap(),
            ("들었습니다", &[number][..])
        );
    }
    assert_eq!(talk.calls(), 4);
}

/// 부르지 않고 지금 판을 알린다. 올린 뒤에 다시 시도하면 같은 말을 듣는다.
#[tokio::test]
async fn an_old_codex_is_named_and_the_speech_waits_for_the_upgrade() {
    let talk = Talk::new();
    *talk.bot.old_codex.lock().unwrap() = Some("0.144.0".into());
    let failed = |read: &ReadResponse| read.listening == Some(Listening::Failed);
    talk.say("들어 주세요", Some(FOLDER)).await;
    let old = talk.until(failed).await;
    assert_eq!(old.old_codex.as_deref(), Some("0.144.0"));
    assert!(old.said.len() == 1 && !talk.world.host().has_pending_work());
    talk.turn_codex(false);
    assert_eq!(talk.read().await.old_codex, None, "off calls nobody");
    talk.turn_codex(true);
    talk.until(failed).await;
    assert_eq!(talk.calls(), 0);

    *talk.bot.old_codex.lock().unwrap() = None;
    let _: Value = ask(talk.world.host(), WORK_LISTEN_METHOD, json!({}))
        .await
        .unwrap();
    talk.answer(Answer::Turn("talk", "들었습니다"));
    let heard = talk.until(|read| read.listening.is_none()).await;
    assert_eq!(replies(&heard), [("들었습니다", &[1][..])]);
    assert_eq!(heard.old_codex, None);
}

#[tokio::test]
async fn engine_settings_recovery_preserves_conversation_across_reopen() {
    use crate::domain::akra_work::attempt::Role;
    struct Catalog;
    impl EngineModelCatalogPort for Catalog {
        fn supports(&self, choice: &ModelChoice) -> Result<bool> {
            Ok(choice.model == "available" && choice.effort == "medium")
        }
    }
    let talk = Talk::new();
    let choice = ModelChoice {
        model: "available".into(),
        effort: "medium".into(),
    };
    let settings = EngineSettings {
        on: vec![],
        plan: Some(choice.clone()),
        stages: [(Role::Build, choice.clone())].into(),
        ..Default::default()
    };
    talk.world.settings.save(&settings).unwrap();
    talk.say("saved conversation", Some(FOLDER)).await;
    let history = json!(talk.read().await);
    assert!(history.to_string().contains("saved conversation"));
    let reopen = || {
        EngineSettingsService::new(
            Arc::new(SqliteEngineSettingsStore::new(work_directory(
                &talk.world.home.0,
            ))),
            Arc::new(Catalog),
            None,
        )
    };
    for (model, effort) in [("removed", "medium"), ("available", "removed")] {
        let mut manual = settings.clone();
        manual.stages.insert(
            Role::Review,
            ModelChoice {
                model: model.into(),
                effort: effort.into(),
            },
        );
        talk.world.settings.save(&manual).unwrap();
        assert_eq!(reopen().read().unwrap().settings, settings);
        assert_eq!(talk.world.settings.try_load().unwrap(), settings);
        assert_eq!(reopen().read().unwrap().settings, settings);
        assert_eq!(json!(talk.read().await), history);
    }
}

#[tokio::test]
async fn codex_off_only_records_and_turning_it_on_hears_what_was_said() {
    let talk = Talk::new();
    let off = EngineSettings {
        on: Vec::new(),
        ..Default::default()
    };
    talk.world.settings.save(&off).unwrap();
    talk.say("꺼져 있을 때", Some(FOLDER)).await;
    let _: Value = ask(talk.world.host(), WORK_LISTEN_METHOD, json!({}))
        .await
        .unwrap();
    let silent = talk.read().await;
    assert!(!silent.answering && silent.listening.is_none());
    assert_eq!(talk.calls(), 0);

    talk.turn_codex(true);
    talk.answer(Answer::Turn("talk", "들었습니다"));
    let heard = talk.until(|read| read.said.len() == 2).await;
    assert!(heard.answering);
}

#[tokio::test]
async fn turning_codex_off_cancels_the_call_and_its_late_answer_is_not_written() {
    let talk = Talk::new();
    talk.say("들어 주세요", Some(FOLDER)).await;
    talk.asked(1).await;
    talk.turn_codex(false);
    talk.answer(Answer::Turn("plan", "늦은 답"));
    let off = talk.until(|read| read.listening.is_none()).await;
    assert!(!off.answering && off.works.is_empty());
    assert_eq!(off.said.len(), 1);

    // 껐다가 바로 켜도 앞의 부름은 멈춘 채이고, 같은 말을 새로 듣는다.
    talk.turn_codex(true);
    talk.asked(2).await;
    talk.turn_codex(false);
    talk.turn_codex(true);
    talk.answer(Answer::Turn("plan", "늦은 답"));
    talk.asked(3).await;
    assert_eq!(talk.read().await.said.len(), 1);
    talk.answer(Answer::Turn("talk", "들었습니다"));
    let heard = talk.until(|read| read.listening.is_none()).await;
    assert_eq!(replies(&heard), [("들었습니다", &[1][..])]);
    assert!(heard.works.is_empty());
    assert_eq!(*talk.bot.cancelled.lock().unwrap(), [true, true, false]);
    assert_eq!(talk.calls(), 3);
}

/// 읽지 못한 설정은 처음 값 (켜짐) 이 아니다.
#[tokio::test]
async fn unreadable_settings_call_nobody_and_are_shown_as_not_answered() {
    let mut talk = Talk::new();
    talk.turn_codex(false);
    let file = work_directory(&talk.world.home.0).join("engine-settings.db");
    let saved = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"corrupt").unwrap();
    talk.say("들어 주세요", Some(FOLDER)).await;
    let failed = |read: &ReadResponse| read.listening == Some(Listening::Failed);
    assert!(talk.until(failed).await.answering);
    talk.world.restart();
    talk.start();
    talk.until(failed).await;
    assert_eq!(talk.calls(), 0);

    std::fs::write(&file, saved).unwrap();
    assert!(!talk.read().await.answering);
    talk.turn_codex(true);
    talk.answer(Answer::Turn("talk", "들었습니다"));
    talk.until(|read| read.said.len() == 2).await;
}

#[tokio::test]
async fn speech_that_was_heard_and_failed_waits_for_a_retry_or_new_speech() {
    let talk = Talk::new();
    talk.say("하나", Some(FOLDER)).await;
    talk.asked(1).await;
    talk.say("둘", Some(FOLDER)).await;
    talk.answer(Answer::Turn("talk", "첫 답"));
    talk.asked(2).await;
    talk.answer(Answer::Offline);
    let failed = |read: &ReadResponse| read.listening == Some(Listening::Failed);
    talk.until(failed).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let still = talk.read().await;
    assert!(failed(&still));
    assert_eq!(replies(&still), [("첫 답", &[1][..])]);
    assert_eq!(talk.calls(), 2);

    // 3 은 Akra 의 첫 답이다.
    talk.say("셋", Some(FOLDER)).await;
    talk.answer(Answer::Turn("talk", "함께 답합니다"));
    let heard = talk.until(|read| read.listening.is_none()).await;
    assert_eq!(replies(&heard)[1], ("함께 답합니다", &[2, 4][..]));
    assert_eq!(talk.calls(), 3);
}

#[tokio::test]
async fn an_unknown_repository_state_is_not_in_the_cards_and_is_answered_as_unknown() {
    let talk = Talk::new();
    talk.say("epic 몇 퍼센트 완료됐어?", Some(FOLDER)).await;
    let (instructions, data) = talk.asked(1).await;
    assert_eq!(data["cards"], json!([]));
    assert_eq!(data["project"], "sample/booking");
    for rule in [
        "아는 것은 cards뿐이다",
        "진행률은 볼 수 없다",
        "숫자를 지어내지 말고",
        "모른다고 답한다",
        "시작했다거나 하겠다고 말하지 않는다",
    ] {
        assert!(instructions.contains(rule), "{rule}");
    }
    talk.answer(Answer::Turn("talk", "지금은 볼 수 없어 모릅니다."));
    let unknown = talk.until(|read| read.said.len() == 2).await;
    assert_eq!(replies(&unknown)[0].0, "지금은 볼 수 없어 모릅니다.");
    // 카드에 없는 것을 사실로 말하면 출처가 없다고 보인다.
    talk.say("정말?", Some(FOLDER)).await;
    talk.answer(Answer::Turn("reply", "72% 입니다"));
    let claimed = talk.until(|read| read.said.len() == 4).await;
    assert_eq!(replies(&claimed)[1].0, "72% 입니다 (출처 없음)");
}

#[tokio::test]
async fn speech_without_a_readable_repository_is_answered_but_no_work_is_noted() {
    let talk = Talk::new();
    talk.say("안녕", None).await;
    talk.answer(Answer::Turn("talk", "안녕하세요"));
    talk.until(|read| read.said.len() == 2).await;
    talk.world.repository_down.store(true, Ordering::SeqCst);
    talk.say("이것을 만들어 줘", Some("/work/notes")).await;
    talk.answer(Answer::Turn("plan", "시작합니다"));
    let refused = talk.until(|read| read.said.len() == 4).await;
    assert!(
        refused.said[3]
            .text
            .contains("저장소를 확인하지 못했습니다")
    );
    assert!(refused.works.is_empty());
    let (_, data) = talk.asked(2).await;
    assert_eq!(data["project"], "notes");
}

#[tokio::test]
async fn no_folder_no_login_missing_cli_and_an_unreachable_repository_give_distinct_next_steps() {
    let talk = Talk::new();
    let reads = talk.world.repository_reads.load(Ordering::SeqCst);
    for (i, (folder, guidance)) in [
        (None, "프로젝트 폴더를 선택"),
        (Some("/work/login-needed"), "gh auth status"),
        (Some("/work/cli-missing"), "GitHub CLI(gh)"),
        (Some("/work/unreachable"), "네트워크 연결"),
        (Some("/work/not-git"), "Git 저장소를 찾지"),
        (Some("/work/no-remote"), "원격 저장소 주소"),
        (Some("/work/no-base"), "브랜치를 확인"),
    ]
    .into_iter()
    .enumerate()
    {
        talk.world.repository_down.store(true, Ordering::SeqCst);
        talk.say("만들어 주세요", folder).await;
        talk.answer(Answer::Turn("plan", "시작합니다"));
        let state = talk.until(|read| read.said.len() == 2 * (i + 1)).await;
        assert!(state.works.is_empty());
        let reply = &state.said.last().unwrap().text;
        assert!(reply.contains(guidance), "{reply}");
        assert_eq!(reply.contains("AKRA_GITHUB_TOKEN"), i == 1);
        assert!(!reply.contains("private-provider-detail"));
        let (_, input) = talk.asked(i + 1).await;
        assert!(!input.to_string().contains("private-provider-detail"));
        assert_eq!(input["cards"], json!([]));
        if i == 0 {
            assert_eq!(talk.world.repository_reads.load(Ordering::SeqCst), reads);
        }
    }
    assert_eq!(talk.world.dots.sends(), 0);
}

#[cfg(unix)]
pub(super) fn read_fixture_repository(
    workspace: &str,
    down: bool,
) -> Result<(String, WorkRepository)> {
    let mut command = std::process::Command::new("/bin/sh");
    command.args([
        "-c",
        if down {
            r#"echo 'private-provider-detail' >&2; exit 4"#
        } else {
            r#"[ "$1" = repos/sample/booking ] || exit 1
        echo '{"node_id":"R_sample","full_name":"sample/booking","default_branch":"develop"}'"#
        },
        "gh",
    ]);
    let repo = repository::read_repository_with_fixture("sample/booking", command)
        .map_err(repository_issue)?;
    Ok((
        repo.full_name,
        WorkRepository {
            id: repo.id.into(),
            workspace: workspace.into(),
            base_branch: repo.default_branch.into(),
        },
    ))
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_login_reaches_the_listener_and_the_same_folder_can_recover() {
    let talk = Talk::new();
    let folder = Some("/work/gh-process");
    talk.world.repository_down.store(true, Ordering::SeqCst);
    talk.say("만들어 주세요", folder).await;
    talk.answer(Answer::Turn("plan", "시작합니다"));
    let state = talk.until(|read| read.said.len() == 2).await;
    assert!(state.works.is_empty());
    assert!(state.said[1].text.contains("gh auth status"));
    assert!(!state.said[1].text.contains("private-provider-detail"));
    assert!(
        !talk
            .asked(1)
            .await
            .1
            .to_string()
            .contains("private-provider-detail")
    );
    assert_eq!(talk.world.dots.sends(), 0);

    talk.world.repository_down.store(false, Ordering::SeqCst);
    talk.say("만들어 주세요", folder).await;
    talk.answer(Answer::Turn("plan", "시작합니다"));
    let state = talk.until(|read| read.said.len() == 4).await;
    assert_eq!(state.works.len(), 1);
    assert_eq!(talk.asked(2).await.1["project"], "sample/booking");
    assert_eq!(talk.world.dots.sends(), 0);
}

#[tokio::test]
async fn delegation_without_a_readable_login_never_sends_or_creates_work() {
    let talk = Talk::new();
    talk.say("만드는 봇이 정한다", Some("/work/login-needed"))
        .await;
    let state = talk.until(|read| read.said.len() == 2).await;
    assert!(state.works.is_empty());
    assert!(state.said[1].text.contains("gh auth status"));
    assert!(!state.said[1].text.contains("private-provider-detail"));
    assert_eq!(talk.calls(), 0);
    assert_eq!(talk.world.dots.sends(), 0);
}

#[tokio::test]
async fn with_context_off_the_marker_changes_neither_a_prompt_nor_a_read_byte() {
    async fn run(marker: bool) -> (String, String) {
        let context = crate::composition::project_context::tests::World::new();
        let mut talk = Talk::new();
        talk.world.context = Some(context.context());
        if marker {
            std::fs::write(
                work_directory(&talk.world.home.0).join("many-projects-enabled"),
                [],
            )
            .unwrap();
        }
        talk.world.restart();
        talk.start();
        talk.say("첫 물음", Some(FOLDER)).await;
        talk.asked(1).await;
        talk.answer(Answer::Turn("talk", "답"));
        let read = talk
            .until(|read| read.listening.is_none() && read.said.len() == 2)
            .await;
        assert!(read.projects.is_none() && read.parts.is_none());
        let prompt = talk.bot.raw.lock().unwrap()[0].clone();
        (prompt, serde_json::to_string(&read).unwrap())
    }
    assert_eq!(run(true).await, run(false).await);
}

#[tokio::test]
async fn model_failure_reselect_is_not_a_retry_and_uncertainty_blocks_repeated_retry() {
    use crate::domain::akra_work::attempt::{ModelFailure, ModelFailureKind, Role};
    use crate::domain::akra_work::engine::ModelChoice;
    use crate::domain::delegation::EndReason;

    for (kind, reason) in [
        (ModelFailureKind::NotSent, EndReason::Unavailable),
        (ModelFailureKind::Failed, EndReason::Quota),
        (ModelFailureKind::Failed, EndReason::Interrupted),
        (ModelFailureKind::Unknown, EndReason::Interrupted),
    ] {
        let talk = Talk::new();
        talk.bot.track_dispatch.store(true, Ordering::SeqCst);
        talk.say("fixture", Some(FOLDER)).await;
        talk.asked(1).await;
        let failure = ModelFailure {
            stage: Role::Read,
            kind,
            reason,
        };
        talk.answer(Answer::ModelFailure(failure));
        let snapshot = talk
            .until(|read| read.listening == Some(Listening::Failed))
            .await;
        assert_eq!(snapshot.listen_failure, Some(failure));
        if reason == EndReason::Interrupted {
            talk.turn_codex(false);
            talk.turn_codex(true);
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(talk.calls(), 1);
            assert_eq!(talk.read().await.listen_failure, Some(failure));
        }
        let host = talk.world.host();
        let service =
            EngineSettingsService::new(talk.world.settings.clone(), Arc::new(AnyModel), None)
                .on_change(Box::new(move || host.clone().engines_changed()));
        let before = talk.world.settings.load();
        let mut stages = before.stages.clone();
        stages.insert(
            Role::Read,
            ModelChoice {
                model: "fixture-reselected".into(),
                effort: "high".into(),
            },
        );
        service
            .update(UpdateEnginesRequest {
                on: before.on.clone(),
                dot_id: before.dot_id.clone(),
                plan: before.plan.clone(),
                stages: Some(stages),
                expected: Some(before),
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(talk.calls(), 1);
        assert_eq!(talk.read().await.listen_failure, Some(failure));
        for _ in 0..2 {
            let _: Value = ask(
                talk.world.host(),
                WORK_LISTEN_METHOD,
                json!({"failureVersion": snapshot.listen_failure_version}),
            )
            .await
            .unwrap();
        }
        if kind == ModelFailureKind::Unknown {
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(talk.calls(), 1);
            assert_eq!(talk.read().await.listen_failure, Some(failure));
        } else {
            talk.asked(2).await;
            assert!(talk.bot.raw.lock().unwrap()[1].contains("fixture-reselected"));
            talk.answer(Answer::Turn("talk", "recovered"));
            let result = talk.until(|read| read.listening.is_none()).await;
            assert_eq!(result.listen_failure, None);
            assert_eq!(talk.calls(), 2);
            assert_eq!(replies(&result), [("recovered", &[1][..])]);
        }
    }
}

#[tokio::test]
async fn an_unknown_reader_failure_is_not_replayed_across_gateway_restart() {
    use crate::domain::akra_work::attempt::{ModelFailure, ModelFailureKind, Role};
    use crate::domain::delegation::EndReason;
    let mut talk = Talk::new();
    talk.bot.track_dispatch.store(true, Ordering::SeqCst);
    talk.say("fixture", Some(FOLDER)).await;
    talk.asked(1).await;
    let failure = ModelFailure {
        stage: Role::Read,
        kind: ModelFailureKind::Unknown,
        reason: EndReason::Interrupted,
    };
    talk.answer(Answer::ModelFailure(failure));
    let initial = talk
        .until(|read| read.listen_failure == Some(failure))
        .await;
    let token = initial.listen_failure_version;
    talk.world.restart();
    talk.start();
    let after = talk.read().await;
    assert_eq!(after.listen_failure, Some(failure));
    assert_eq!(after.listen_failure_version, token);
    let _: Value = ask(
        talk.world.host(),
        WORK_LISTEN_METHOD,
        json!({"failureVersion": token}),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(talk.calls(), 1);
}

#[tokio::test]
async fn malformed_read_is_a_durable_known_failure_and_requires_explicit_retry() {
    use crate::domain::akra_work::attempt::{ModelFailureKind, Role};
    use crate::domain::delegation::EndReason;
    let mut talk = Talk::new();
    talk.bot.track_dispatch.store(true, Ordering::SeqCst);
    talk.say("fixture", Some(FOLDER)).await;
    talk.asked(1).await;
    talk.answer(Answer::Malformed);
    let failed = talk
        .until(|read| read.listening == Some(Listening::Failed))
        .await;
    let failure = failed.listen_failure.unwrap();
    assert_eq!(failure.stage, Role::Read);
    assert_eq!(failure.kind, ModelFailureKind::Failed);
    assert_eq!(failure.reason, EndReason::ResultInvalid);
    talk.say("another input", Some(FOLDER)).await;
    talk.world.restart();
    talk.start();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(talk.calls(), 1);
    assert_eq!(talk.read().await.listen_failure, Some(failure));
    let _: Value = ask(
        talk.world.host(),
        WORK_LISTEN_METHOD,
        json!({"failureVersion": failed.listen_failure_version}),
    )
    .await
    .unwrap();
    talk.asked(2).await;
    talk.answer(Answer::Turn("talk", "recovered"));
    let final_read = talk.until(|read| read.listening.is_none()).await;
    assert_eq!(final_read.listen_failure, None);
    assert_eq!(talk.calls(), 2);
    assert_eq!(replies(&final_read), [("recovered", &[1, 2][..])]);
}

#[tokio::test]
async fn a_confirmed_raw_reply_without_durable_application_is_not_replayed_on_restart() {
    use crate::domain::akra_work::attempt::ModelFailureKind;
    let mut talk = Talk::new();
    talk.turn_codex(false);
    talk.say("fixture", Some(FOLDER)).await;
    let db = SqliteAkraWorkStore::open(&work_directory(&talk.world.home.0)).unwrap();
    let claim = db.claim_reader(db.reader_state().unwrap(), 1).unwrap();
    db.record_reader_reply(claim).unwrap();
    let pending = db.reader_state().unwrap();
    assert!(pending.pending_application);
    talk.world.restart();
    talk.bot.track_dispatch.store(true, Ordering::SeqCst);
    talk.start();
    talk.turn_codex(true);
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(talk.calls(), 0);
    let failed = talk.read().await;
    assert_eq!(
        failed.listen_failure.unwrap().kind,
        ModelFailureKind::Failed
    );
    let _: Value = ask(
        talk.world.host(),
        WORK_LISTEN_METHOD,
        json!({"failureVersion": failed.listen_failure_version}),
    )
    .await
    .unwrap();
    talk.asked(1).await;
    talk.answer(Answer::Turn("talk", "committed"));
    talk.until(|read| read.listening.is_none()).await;
    assert!(!db.reader_state().unwrap().pending_application);
    assert_eq!(db.reader_state().unwrap().failure, None);
}
